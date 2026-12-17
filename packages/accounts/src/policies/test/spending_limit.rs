extern crate std;

use soroban_sdk::{
    auth::{Context, ContractContext, ContractExecutable, CreateContractHostFnContext},
    contract, contracttype, symbol_short,
    testutils::{Address as _, Events, Ledger},
    xdr::ToXdr,
    Address, Bytes, BytesN, Env, Event, IntoVal, Vec,
};
use stellar_test_utils::{assert_events_and_return_within, LIBRARY_HEADROOM_PERCENT};

use crate::{
    policies::{spending_limit::*, EnforcedContext},
    smart_account::{ContextRule, ContextRuleType, Signer},
};

#[contract]
struct MockContract;

fn create_signers(e: &Env) -> (Address, Address, Address) {
    let addr1 = Address::generate(e);
    let addr2 = Address::generate(e);
    let addr3 = Address::generate(e);

    (addr1, addr2, addr3)
}

fn create_context_rule(e: &Env) -> ContextRule {
    let (addr1, addr2, addr3) = create_signers(e);
    let mut signers = Vec::new(e);
    signers.push_back(Signer::Delegated(addr1));
    signers.push_back(Signer::Delegated(addr2));
    signers.push_back(Signer::Delegated(addr3));
    let policies = Vec::new(e);
    ContextRule {
        id: 1,
        context_type: ContextRuleType::CallContract(Address::generate(e)),
        name: soroban_sdk::String::from_str(e, "rule"),
        signers,
        signer_ids: Vec::new(e),
        policies,
        policy_ids: Vec::new(e),
        valid_until: None,
    }
}

fn create_transfer_context(e: &Env, amount: i128) -> Context {
    let contract_address = Address::generate(e);
    let from = Address::generate(e);
    let to = Address::generate(e);

    let mut args = Vec::new(e);
    args.push_back(from.into_val(e));
    args.push_back(to.into_val(e));
    args.push_back(amount.into_val(e));

    Context::Contract(ContractContext {
        contract: contract_address,
        fn_name: symbol_short!("transfer"),
        args,
    })
}

#[test]
fn install_success() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let context_rule = create_context_rule(&e);
        let params = SpendingLimitAccountParams { spending_limit: 1_000_000, period_ledgers: 100 };

        install(&e, &params, &context_rule, &smart_account);

        let data = get_spending_limit_data(&e, context_rule.id, &smart_account);
        assert_eq!(data.spending_limit, 1_000_000);
        assert_eq!(data.period_ledgers, 100);
        assert_eq!(data.bucket_width, 5);
        assert_eq!(data.buckets, Vec::from_array(&e, [0; 21]));
        assert_eq!(data.latest_bucket, 0);

        // Verify install event was emitted
        assert_eq!(e.events().all().events().len(), 1);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3225)")]
fn install_already_installed_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);

    e.mock_all_auths();

    let context_rule = create_context_rule(&e);
    let params = SpendingLimitAccountParams { spending_limit: 1_000_000, period_ledgers: 100 };

    e.as_contract(&address, || {
        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        install(&e, &params, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3227)")]
fn install_default_rule_not_allowed() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let mut context_rule = create_context_rule(&e);
        context_rule.context_type = ContextRuleType::Default;
        let params = SpendingLimitAccountParams { spending_limit: 1_000_000, period_ledgers: 100 };

        install(&e, &params, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3227)")]
fn install_create_contract_rule_not_allowed() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let mut context_rule = create_context_rule(&e);
        context_rule.context_type =
            ContextRuleType::CreateContract(BytesN::from_array(&e, &[0u8; 32]));
        let params = SpendingLimitAccountParams { spending_limit: 1_000_000, period_ledgers: 100 };

        install(&e, &params, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3222)")]
fn install_invalid_spending_limit() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let context_rule = create_context_rule(&e);
        let params = SpendingLimitAccountParams {
            spending_limit: 0, // Invalid: must be positive
            period_ledgers: 100,
        };

        install(&e, &params, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3222)")]
fn install_invalid_period() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let context_rule = create_context_rule(&e);
        let params = SpendingLimitAccountParams {
            spending_limit: 1_000_000,
            period_ledgers: 0, // Invalid: must be positive
        };

        install(&e, &params, &context_rule, &smart_account);
    });
}

#[test]
fn enforce_within_limit() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = SpendingLimitAccountParams { spending_limit: 1_000_000, period_ledgers: 100 };

        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        let context = create_transfer_context(&e, 500_000);

        assert_eq!(get_spent_in_period(&e, context_rule.id, &smart_account), 0);

        enforce(&e, &context, &context_rule.signers, &context_rule, &smart_account);

        let data = get_spending_limit_data(&e, context_rule.id, &smart_account);
        assert_eq!(data.buckets.get(0), Some(500_000));
        assert_eq!(get_spent_in_period(&e, context_rule.id, &smart_account), 500_000);

        // Check event was emitted
        assert!(!e.events().all().events().is_empty());
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3221)")]
fn enforce_exceeds_limit() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);
    let context = create_transfer_context(&e, 1_500_000);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = SpendingLimitAccountParams { spending_limit: 1_000_000, period_ledgers: 100 };

        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        enforce(&e, &context, &context_rule.signers, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3228)")]
fn enforce_total_overflow_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = SpendingLimitAccountParams { spending_limit: 10, period_ledgers: 100 };

        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        let context = create_transfer_context(&e, 1);
        enforce(&e, &context, &context_rule.signers, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        let context = create_transfer_context(&e, i128::MAX);
        enforce(&e, &context, &context_rule.signers, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3228)")]
fn enforce_bucket_overflow_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = SpendingLimitAccountParams { spending_limit: 10, period_ledgers: 100 };

        install(&e, &params, &context_rule, &smart_account);
    });

    // A window wrapped by a build without overflow checks: the total stays
    // within the limit while the current bucket holds `i128::MAX`.
    e.as_contract(&address, || {
        let mut data = get_spending_limit_data(&e, context_rule.id, &smart_account);
        e.ledger().set_sequence_number(data.bucket_width);
        data.latest_bucket = 1;
        data.buckets.set(0, -i128::MAX);
        data.buckets.set(1, i128::MAX);
        let key = SpendingLimitStorageKey::AccountContext(smart_account.clone(), context_rule.id);
        e.storage().persistent().set(&key, &data);
    });

    e.as_contract(&address, || {
        let context = create_transfer_context(&e, 1);
        enforce(&e, &context, &context_rule.signers, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3223)")]
fn enforce_no_singers() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);
    let context = create_transfer_context(&e, 1_500_000);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = SpendingLimitAccountParams { spending_limit: 1_000_000, period_ledgers: 100 };

        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        enforce(&e, &context, &Vec::new(&e), &context_rule, &smart_account);
    });
}

#[test]
fn rolling_window_functionality() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);

    // Install policy
    e.mock_all_auths();
    e.as_contract(&address, || {
        let params = SpendingLimitAccountParams { spending_limit: 1_000_000, period_ledgers: 100 };
        install(&e, &params, &context_rule, &smart_account);
    });
    e.ledger().with_mut(|li| {
        li.sequence_number = 1000;
    });

    // First transaction: 600,000
    e.as_contract(&address, || {
        let context1 = create_transfer_context(&e, 600_000);
        enforce(&e, &context1, &context_rule.signers, &context_rule, &smart_account);
    });

    e.ledger().with_mut(|li| {
        li.sequence_number = 1010;
    });

    // Second transaction: 300,000 (should succeed, total = 900,000)
    e.as_contract(&address, || {
        let context2 = create_transfer_context(&e, 300_000);
        enforce(&e, &context2, &context_rule.signers, &context_rule, &smart_account);
    });

    // Move forward in time but within the rolling window
    e.ledger().with_mut(|li| {
        li.sequence_number = 1051; // 51 ledgers later, still within 100 ledger
                                   // window
    });

    e.as_contract(&address, || {
        // 100,000 is fine (total becomes 1,000,000)
        let context4 = create_transfer_context(&e, 100_000);
        enforce(&e, &context4, &context_rule.signers, &context_rule, &smart_account);
    });

    // Move forward beyond the rolling window
    e.ledger().with_mut(|li| {
        li.sequence_number = 1150; // 150 ledgers later, first 2 transactions
                                   // should be outside window
    });

    // Now the 900,000 transaction should succeed
    e.as_contract(&address, || {
        let context5 = create_transfer_context(&e, 900_000);
        enforce(&e, &context5, &context_rule.signers, &context_rule, &smart_account);

        // The 100,000 transfer from ledger 1051 is still in the window
        assert_eq!(get_spent_in_period(&e, context_rule.id, &smart_account), 1_000_000);
    });

    // A gap longer than the whole ring clears every bucket
    e.ledger().with_mut(|li| {
        li.sequence_number = 5000;
    });

    e.as_contract(&address, || {
        assert_eq!(get_spent_in_period(&e, context_rule.id, &smart_account), 0);

        let context6 = create_transfer_context(&e, 1_000_000);
        enforce(&e, &context6, &context_rule.signers, &context_rule, &smart_account);

        let data = get_spending_limit_data(&e, context_rule.id, &smart_account);
        assert_eq!(data.latest_bucket, 1000);
        assert_eq!(data.buckets.iter().filter(|amount| *amount != 0).count(), 1);
    });
}

#[test]
fn rolling_window_cutoff() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);

    let start_ledger = 1000;
    let period_ledgers = 100;

    // Install policy
    e.mock_all_auths();
    e.ledger().with_mut(|li| {
        li.sequence_number = start_ledger;
    });

    e.as_contract(&address, || {
        let params = SpendingLimitAccountParams { spending_limit: 1_000_000, period_ledgers };
        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        let context1 = create_transfer_context(&e, 1_000_000);
        enforce(&e, &context1, &context_rule.signers, &context_rule, &smart_account);
    });

    // The transfer sits at the start of bucket 200 (ledgers 1000-1004), which
    // stays in the 21-bucket ring until bucket 221 starts at ledger 1105.
    e.ledger().with_mut(|li| {
        li.sequence_number = start_ledger + period_ledgers + 4;
    });

    e.as_contract(&address, || {
        assert_eq!(get_spent_in_period(&e, context_rule.id, &smart_account), 1_000_000);
    });

    e.ledger().with_mut(|li| {
        li.sequence_number = start_ledger + period_ledgers + 5;
    });

    e.as_contract(&address, || {
        assert_eq!(get_spent_in_period(&e, context_rule.id, &smart_account), 0);

        let context3 = create_transfer_context(&e, 200_000);
        enforce(&e, &context3, &context_rule.signers, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3221)")]
fn rolling_window_cutoff_exceeds_limit_before_bucket_expires() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);

    e.mock_all_auths();
    e.ledger().with_mut(|li| {
        li.sequence_number = 1000;
    });

    e.as_contract(&address, || {
        let params = SpendingLimitAccountParams { spending_limit: 1_000_000, period_ledgers: 100 };
        install(&e, &params, &context_rule, &smart_account);
    });
    e.as_contract(&address, || {
        let context = create_transfer_context(&e, 1_000_000);
        enforce(&e, &context, &context_rule.signers, &context_rule, &smart_account);
    });

    e.ledger().with_mut(|li| {
        li.sequence_number = 1104;
    });

    e.as_contract(&address, || {
        let context = create_transfer_context(&e, 1);
        enforce(&e, &context, &context_rule.signers, &context_rule, &smart_account);
    });
}

#[test]
fn transfer_counts_for_at_least_one_period() {
    for period_ledgers in [1u32, 10, 24, 25, 26, 100, 1000] {
        let width = period_ledgers.div_ceil(MAX_PERIOD_BUCKETS);
        for offset in 0..width {
            let e = Env::default();
            let address = e.register(MockContract, ());
            let smart_account = Address::generate(&e);
            let context_rule = create_context_rule(&e);
            let ledger = 10_000 + offset;

            e.mock_all_auths();
            e.ledger().with_mut(|li| {
                li.sequence_number = ledger;
            });

            e.as_contract(&address, || {
                let params = SpendingLimitAccountParams { spending_limit: 100, period_ledgers };
                install(&e, &params, &context_rule, &smart_account);
            });
            e.as_contract(&address, || {
                let context = create_transfer_context(&e, 100);
                enforce(&e, &context, &context_rule.signers, &context_rule, &smart_account);
            });

            e.ledger().with_mut(|li| {
                li.sequence_number = ledger + period_ledgers - 1;
            });
            e.as_contract(&address, || {
                assert_eq!(get_spent_in_period(&e, context_rule.id, &smart_account), 100);
            });

            e.ledger().with_mut(|li| {
                li.sequence_number = ledger + period_ledgers + 2 * width - 1;
            });
            e.as_contract(&address, || {
                assert_eq!(get_spent_in_period(&e, context_rule.id, &smart_account), 0);
            });
        }
    }
}

#[test]
fn short_period_releases_transfer_after_exactly_one_period() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);

    e.mock_all_auths();
    e.ledger().with_mut(|li| {
        li.sequence_number = 1000;
    });

    e.as_contract(&address, || {
        let params = SpendingLimitAccountParams { spending_limit: 100, period_ledgers: 10 };
        install(&e, &params, &context_rule, &smart_account);
    });
    e.as_contract(&address, || {
        let context = create_transfer_context(&e, 100);
        enforce(&e, &context, &context_rule.signers, &context_rule, &smart_account);
    });

    e.ledger().with_mut(|li| {
        li.sequence_number = 1009;
    });
    e.as_contract(&address, || {
        assert_eq!(get_spent_in_period(&e, context_rule.id, &smart_account), 100);
    });

    e.ledger().with_mut(|li| {
        li.sequence_number = 1010;
    });
    e.as_contract(&address, || {
        assert_eq!(get_spent_in_period(&e, context_rule.id, &smart_account), 0);
    });
}

#[test]
fn multiple_transactions_within_period() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);

    // Install policy
    e.mock_all_auths();
    e.as_contract(&address, || {
        let params = SpendingLimitAccountParams { spending_limit: 1_000_000, period_ledgers: 100 };
        install(&e, &params, &context_rule, &smart_account);
    });

    // Make several small transactions
    for i in 1..=5 {
        e.mock_all_auths();
        e.as_contract(&address, || {
            e.ledger().with_mut(|li| {
                li.sequence_number = 1000 + i;
            });
            let context = create_transfer_context(&e, 150_000);
            enforce(&e, &context, &context_rule.signers, &context_rule, &smart_account);
        });
    }

    // Ledgers 1001-1004 fall in bucket 200 and ledger 1005 in bucket 201
    e.as_contract(&address, || {
        let data = get_spending_limit_data(&e, context_rule.id, &smart_account);
        assert_eq!(data.buckets.get(200 % 21), Some(600_000));
        assert_eq!(data.buckets.get(201 % 21), Some(150_000));
        assert_eq!(get_spent_in_period(&e, context_rule.id, &smart_account), 750_000);
    });
}

#[test]
fn set_spending_limit_success() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = SpendingLimitAccountParams { spending_limit: 1_000_000, period_ledgers: 100 };

        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        // Update the spending limit
        set_spending_limit(&e, 2_000_000, context_rule.id, &smart_account);

        let data = get_spending_limit_data(&e, context_rule.id, &smart_account);
        assert_eq!(data.spending_limit, 2_000_000);
        assert_eq!(data.period_ledgers, 100); // Should remain unchanged
        assert_eq!(get_spent_in_period(&e, context_rule.id, &smart_account), 0);
        assert_eq!(e.events().all().events().len(), 1);
    });
}

#[test]
fn enforce_zero_amount_allowed_after_limit_reduction() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = SpendingLimitAccountParams { spending_limit: 1_000_000, period_ledgers: 100 };
        install(&e, &params, &context_rule, &smart_account);
    });

    // Spend 900,000, within the original limit.
    e.as_contract(&address, || {
        let context = create_transfer_context(&e, 900_000);
        enforce(&e, &context, &context_rule.signers, &context_rule, &smart_account);
    });

    // Lower the limit below the amount already spent in the window.
    e.as_contract(&address, || {
        set_spending_limit(&e, 500_000, context_rule.id, &smart_account);
        let data = get_spending_limit_data(&e, context_rule.id, &smart_account);
        assert!(get_spent_in_period(&e, context_rule.id, &smart_account) > data.spending_limit);
    });

    // A zero-amount transfer moves no funds and must be permitted even though
    // the amount spent in the window now exceeds `spending_limit`. It also
    // must not mutate the stored buckets.
    e.as_contract(&address, || {
        let before = get_spending_limit_data(&e, context_rule.id, &smart_account);

        let context = create_transfer_context(&e, 0);
        enforce(&e, &context, &context_rule.signers, &context_rule, &smart_account);

        assert_eq!(get_spending_limit_data(&e, context_rule.id, &smart_account), before);
        assert_eq!(get_spent_in_period(&e, context_rule.id, &smart_account), 900_000);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3222)")]
fn set_invalid_spending_limit() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = SpendingLimitAccountParams { spending_limit: 1_000_000, period_ledgers: 100 };

        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        // Try to set invalid spending limit
        set_spending_limit(&e, 0, context_rule.id, &smart_account);
    });
}

#[test]
fn uninstall_success() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = SpendingLimitAccountParams { spending_limit: 1_000_000, period_ledgers: 100 };

        install(&e, &params, &context_rule, &smart_account);

        // Verify installation
        let data = get_spending_limit_data(&e, context_rule.id, &smart_account);
        assert_eq!(data.spending_limit, 1_000_000);
    });

    e.as_contract(&address, || {
        // Uninstall
        uninstall(&e, &context_rule, &smart_account);

        // Verify uninstall event
        assert_eq!(e.events().all().events().len(), 1);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3220)")]
fn uninstall_not_installed_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        uninstall(&e, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3220)")]
fn get_spending_limit_data_not_installed() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);

    e.as_contract(&address, || {
        // Try to get data without installing first
        get_spending_limit_data(&e, context_rule.id, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3223)")]
fn enforce_non_transfer_context_errors() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = SpendingLimitAccountParams { spending_limit: 1_000_000, period_ledgers: 100 };

        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        // Try to enforce with a non-transfer context (using a different
        // function name)
        let contract_address = Address::generate(&e);
        let args = Vec::new(&e);
        let context = Context::Contract(ContractContext {
            contract: contract_address,
            fn_name: symbol_short!("deploy"),
            args,
        });

        enforce(&e, &context, &Vec::new(&e), &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3223)")]
fn enforce_on_non_contract_context_errors() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = SpendingLimitAccountParams { spending_limit: 1_000_000, period_ledgers: 100 };
        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        let context = Context::CreateContractHostFn(CreateContractHostFnContext {
            salt: BytesN::from_array(&e, &[1u8; 32]),
            executable: ContractExecutable::Wasm(BytesN::from_array(&e, &[1u8; 32])),
        });

        enforce(&e, &context, &Vec::new(&e), &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3223)")]
fn enforce_invalid_amount_arg_errors() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);
    let params = SpendingLimitAccountParams { spending_limit: 1_000_000, period_ledgers: 100 };

    e.mock_all_auths();

    e.as_contract(&address, || {
        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        let contract_address = Address::generate(&e);
        let from = Address::generate(&e);
        let to = Address::generate(&e);

        let mut args = Vec::new(&e);
        args.push_back(from.into_val(&e));
        args.push_back(to.into_val(&e));
        // Push an invalid type for the amount
        args.push_back(symbol_short!("invalid").into_val(&e));

        let context = Context::Contract(ContractContext {
            contract: contract_address,
            fn_name: symbol_short!("transfer"),
            args,
        });

        enforce(&e, &context, &Vec::new(&e), &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3223)")]
fn enforce_missing_amount_arg_errors() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);
    let params = SpendingLimitAccountParams { spending_limit: 1_000_000, period_ledgers: 100 };

    e.mock_all_auths();

    e.as_contract(&address, || {
        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        let contract_address = Address::generate(&e);
        let from = Address::generate(&e);
        let to = Address::generate(&e);

        let mut args = Vec::new(&e);
        args.push_back(from.into_val(&e));
        args.push_back(to.into_val(&e));
        // Do not push the amount argument

        let context = Context::Contract(ContractContext {
            contract: contract_address,
            fn_name: symbol_short!("transfer"),
            args,
        });

        enforce(&e, &context, &Vec::new(&e), &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3226)")]
fn enforce_negative_amount_errors() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = SpendingLimitAccountParams { spending_limit: 1_000_000, period_ledgers: 100 };
        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        // A negative amount must be rejected regardless of the cached total
        let context = create_transfer_context(&e, -1);
        enforce(&e, &context, &context_rule.signers, &context_rule, &smart_account);
    });
}

#[test]
fn many_small_transfers_within_one_period() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);
    let context = create_transfer_context(&e, 100_000);

    e.mock_all_auths();

    let installed_size = e.as_contract(&address, || {
        let params =
            SpendingLimitAccountParams { spending_limit: 1_000_000_000, period_ledgers: 17_280 };
        install(&e, &params, &context_rule, &smart_account);
        get_spending_limit_data(&e, context_rule.id, &smart_account).to_xdr(&e).len()
    });
    assert_eq!(installed_size, 676);

    for i in 0..1_000 {
        e.ledger().with_mut(|li| {
            li.sequence_number = 1000 + i * 17;
        });
        e.as_contract(&address, || {
            enforce(&e, &context, &context_rule.signers, &context_rule, &smart_account);
        });
    }

    e.as_contract(&address, || {
        assert_eq!(get_spent_in_period(&e, context_rule.id, &smart_account), 100_000_000);

        let data = get_spending_limit_data(&e, context_rule.id, &smart_account);
        assert_eq!(data.to_xdr(&e).len(), installed_size);
    });
}

#[test]
fn bucket_layout_follows_period() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let context_rule = create_context_rule(&e);

    e.mock_all_auths();

    for (period_ledgers, bucket_width, bucket_count) in [
        (1, 1, 1),
        (24, 1, 24),
        (25, 2, 13),
        (100, 5, 21),
        (17_280, 720, 25),
        (17_281, 721, 25),
        (u32::MAX, 178_956_971, 25),
    ] {
        let smart_account = Address::generate(&e);
        e.as_contract(&address, || {
            let params = SpendingLimitAccountParams { spending_limit: 1, period_ledgers };
            install(&e, &params, &context_rule, &smart_account);

            let data = get_spending_limit_data(&e, context_rule.id, &smart_account);
            assert_eq!(data.bucket_width, bucket_width);
            assert_eq!(data.buckets.len(), bucket_count);
        });
    }
}

#[contracttype]
#[derive(Clone)]
struct LegacySpendingEntry {
    amount: i128,
    ledger_sequence: u32,
}

#[contracttype]
#[derive(Clone)]
struct LegacySpendingLimitData {
    spending_limit: i128,
    period_ledgers: u32,
    spending_history: Vec<LegacySpendingEntry>,
    cached_total_spent: i128,
}

fn write_legacy_entry(e: &Env, smart_account: &Address, context_rule_id: u32) {
    let mut spending_history = Vec::new(e);
    spending_history.push_back(LegacySpendingEntry { amount: 500_000, ledger_sequence: 1000 });
    let data = LegacySpendingLimitData {
        spending_limit: 1_000_000,
        period_ledgers: 100,
        spending_history,
        cached_total_spent: 500_000,
    };
    let key = SpendingLimitStorageKey::AccountContext(smart_account.clone(), context_rule_id);
    e.storage().persistent().set(&key, &data);
}

#[test]
#[should_panic(expected = "ConversionError")]
fn legacy_entry_fails_enforce() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        write_legacy_entry(&e, &smart_account, context_rule.id);

        let context = create_transfer_context(&e, 100);
        enforce(&e, &context, &context_rule.signers, &context_rule, &smart_account);
    });
}

#[test]
fn legacy_entry_can_be_uninstalled_and_reinstalled() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        write_legacy_entry(&e, &smart_account, context_rule.id);
        uninstall(&e, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        let params = SpendingLimitAccountParams { spending_limit: 1_000_000, period_ledgers: 100 };
        install(&e, &params, &context_rule, &smart_account);
        assert_eq!(get_spent_in_period(&e, context_rule.id, &smart_account), 0);
    });
}

// These tests exercise the error paths in `enforce` that require non-empty
// `authenticated_signers` so the early empty-signer check is bypassed and
// execution reaches the targeted code path.

#[test]
#[should_panic(expected = "Error(Contract, #3223)")]
fn enforce_non_transfer_fn_name_with_signers_errors() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = SpendingLimitAccountParams { spending_limit: 1_000_000, period_ledgers: 100 };
        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        let contract_address = Address::generate(&e);
        let context = Context::Contract(ContractContext {
            contract: contract_address,
            fn_name: symbol_short!("deploy"),
            args: Vec::new(&e),
        });

        enforce(&e, &context, &context_rule.signers, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3223)")]
fn enforce_missing_amount_arg_with_signers_errors() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = SpendingLimitAccountParams { spending_limit: 1_000_000, period_ledgers: 100 };
        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        let contract_address = Address::generate(&e);
        let from = Address::generate(&e);
        let to = Address::generate(&e);

        let mut args = Vec::new(&e);
        args.push_back(from.into_val(&e));
        args.push_back(to.into_val(&e));
        // No amount argument

        let context = Context::Contract(ContractContext {
            contract: contract_address,
            fn_name: symbol_short!("transfer"),
            args,
        });

        enforce(&e, &context, &context_rule.signers, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3223)")]
fn enforce_invalid_amount_arg_with_signers_errors() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = SpendingLimitAccountParams { spending_limit: 1_000_000, period_ledgers: 100 };
        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        let contract_address = Address::generate(&e);
        let from = Address::generate(&e);
        let to = Address::generate(&e);

        let mut args = Vec::new(&e);
        args.push_back(from.into_val(&e));
        args.push_back(to.into_val(&e));
        args.push_back(symbol_short!("invalid").into_val(&e));

        let context = Context::Contract(ContractContext {
            contract: contract_address,
            fn_name: symbol_short!("transfer"),
            args,
        });

        enforce(&e, &context, &context_rule.signers, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3223)")]
fn enforce_create_contract_context_with_signers_errors() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = SpendingLimitAccountParams { spending_limit: 1_000_000, period_ledgers: 100 };
        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        let context = Context::CreateContractHostFn(CreateContractHostFnContext {
            salt: BytesN::from_array(&e, &[1u8; 32]),
            executable: ContractExecutable::Wasm(BytesN::from_array(&e, &[1u8; 32])),
        });

        enforce(&e, &context, &context_rule.signers, &context_rule, &smart_account);
    });
}

#[test]
fn enforce_with_large_trailing_argument_succeeds() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = SpendingLimitAccountParams { spending_limit: 1_000_000, period_ledgers: 100 };
        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        let mut args = Vec::new(&e);
        args.push_back(Address::generate(&e).into_val(&e));
        args.push_back(Address::generate(&e).into_val(&e));
        args.push_back(100_i128.into_val(&e));
        args.push_back(Bytes::from_slice(&e, &std::vec![0; 20_000]).into_val(&e));
        let contract = Address::generate(&e);
        let fn_name = symbol_short!("transfer");
        let context = Context::Contract(ContractContext {
            contract: contract.clone(),
            fn_name: fn_name.clone(),
            args,
        });

        enforce(&e, &context, &context_rule.signers, &context_rule, &smart_account);

        let events = e.events().all();
        assert_eq!(events.events().len(), 1);
        assert_eq!(
            events.events().first().unwrap(),
            &SpendingLimitEnforced {
                smart_account: smart_account.clone(),
                context_rule_id: context_rule.id,
                context: EnforcedContext::CallContract(contract, fn_name),
                amount: 100,
                total_spent_in_period: 100,
            }
            .to_xdr(&e, &address),
        );
    });

    assert_events_and_return_within(&e, (), LIBRARY_HEADROOM_PERCENT);
}

#[test]
fn enforce_event_reports_total_spent_in_window() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_context_rule(&e);
    let contract = Address::generate(&e);
    let fn_name = symbol_short!("transfer");

    e.mock_all_auths();
    e.ledger().with_mut(|li| {
        li.sequence_number = 1000;
    });

    e.as_contract(&address, || {
        let params = SpendingLimitAccountParams { spending_limit: 1_000_000, period_ledgers: 100 };
        install(&e, &params, &context_rule, &smart_account);
    });

    // Ledger 1000 is in bucket 200 and ledger 1010 in bucket 202. At ledger
    // 1105 bucket 200 has left the 21-bucket ring and bucket 202 is still in.
    for (ledger, amount, total_spent_in_period) in
        [(1000, 300_000, 300_000), (1010, 200_000, 500_000), (1105, 100_000, 300_000)]
    {
        e.ledger().with_mut(|li| {
            li.sequence_number = ledger;
        });

        e.as_contract(&address, || {
            let mut args = Vec::new(&e);
            args.push_back(Address::generate(&e).into_val(&e));
            args.push_back(Address::generate(&e).into_val(&e));
            args.push_back(amount.into_val(&e));
            let context = Context::Contract(ContractContext {
                contract: contract.clone(),
                fn_name: fn_name.clone(),
                args,
            });

            enforce(&e, &context, &context_rule.signers, &context_rule, &smart_account);

            let events = e.events().all();
            assert_eq!(events.events().len(), 1);
            assert_eq!(
                events.events().first().unwrap(),
                &SpendingLimitEnforced {
                    smart_account: smart_account.clone(),
                    context_rule_id: context_rule.id,
                    context: EnforcedContext::CallContract(contract.clone(), fn_name.clone()),
                    amount,
                    total_spent_in_period,
                }
                .to_xdr(&e, &address),
            );
        });
    }
}
