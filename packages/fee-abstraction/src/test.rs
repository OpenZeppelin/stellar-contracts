use soroban_sdk::{
    contract, contractimpl, contracttype, map,
    testutils::{
        storage::Persistent as _, Address as _, AuthorizedFunction, Events, Ledger,
        MuxedAddress as _,
    },
    token::TokenClient,
    vec, Address, Env, Event, FromVal, IntoVal, MuxedAddress, String, Symbol, Val, Vec,
};
use stellar_tokens::fungible::{Approve, Base, Compose, FungibleToken, Transfer};

use crate::{
    collect_fee, collect_fee_and_invoke, is_allowed_fee_token, is_fee_token_allowlist_enabled,
    set_allowed_fee_token, sweep_token, validate_expiration_ledger, validate_fee_bounds,
    validate_target_args, FeeAbstractionApproval, FeeAbstractionStorageKey, FeeCollected,
    FEE_ABSTRACTION_EXTEND_AMOUNT,
};

#[contract]
struct MockContract;

#[contract]
pub struct MockTarget;

#[contractimpl]
impl MockTarget {
    pub fn greet(e: Env) -> String {
        String::from_str(&e, "hello")
    }
}

#[contract]
struct MockToken;

#[contracttype]
pub struct MockTransfer {
    pub from: Address,
    pub amount: i128,
}

#[contracttype]
pub enum MockSource {
    Account(Address),
}

#[contractimpl]
impl MockToken {
    pub fn __constructor(e: Env, user: Address) {
        Base::mint(&e, &user, 1_000);
    }
}

#[contractimpl(contracttrait)]
impl FungibleToken for MockToken {
    type ContractType = Compose<(Base,)>;
}

#[test]
fn collect_fee_with_eager_approval_overwrites_allowance() {
    let e = Env::default();
    e.mock_all_auths_allowing_non_root_auth();

    let contract_address = e.register(MockContract, ());
    let user = Address::generate(&e);
    let token_address = e.register(MockToken, (user.clone(),));
    let recipient = Address::generate(&e);

    let max_fee_amount = 50;

    let token_client = TokenClient::new(&e, &token_address);
    // approve initially > max_fee_amount, but it will be overwritten
    token_client.approve(&user, &contract_address, &60, &100);

    e.as_contract(&contract_address, || {
        // approve 50, spend 20
        collect_fee(
            &e,
            &token_address,
            20,
            max_fee_amount,
            100,
            &user,
            &recipient,
            FeeAbstractionApproval::Eager,
        );
    });

    let events = e.events().all();
    assert_eq!(events.events().len(), 5);
    assert_eq!(
        events.events().first().unwrap(),
        &Approve {
            owner: user.clone(),
            spender: contract_address.clone(),
            amount: max_fee_amount,
            live_until_ledger: 100,
        }
        .to_xdr(&e, &token_address)
    );
    assert_eq!(
        events.events().get(1).unwrap(),
        &Transfer { from: user.clone(), to: contract_address.clone(), amount: max_fee_amount }
            .to_xdr(&e, &token_address)
    );
    assert_eq!(
        events.events().get(2).unwrap(),
        &Transfer { from: contract_address.clone(), to: recipient.clone(), amount: 20 }
            .to_xdr(&e, &token_address)
    );
    assert_eq!(
        events.events().get(3).unwrap(),
        &Transfer { from: contract_address.clone(), to: user.clone(), amount: 30 }
            .to_xdr(&e, &token_address)
    );
    assert_eq!(
        events.events().get(4).unwrap(),
        &FeeCollected {
            user: user.clone(),
            recipient: recipient.clone(),
            token: token_address.clone(),
            amount: 20,
        }
        .to_xdr(&e, &contract_address)
    );

    let allowance = token_client.allowance(&user, &contract_address);
    assert_eq!(allowance, 0);

    assert_eq!(token_client.balance(&recipient), 20);
    assert_eq!(token_client.balance(&user), 980);
    assert_eq!(token_client.balance(&contract_address), 0);
}

#[test]
fn collect_fee_with_eager_approval_no_remainder() {
    let e = Env::default();
    e.mock_all_auths_allowing_non_root_auth();

    let contract_address = e.register(MockContract, ());
    let user = Address::generate(&e);
    let token_address = e.register(MockToken, (user.clone(),));
    let recipient = Address::generate(&e);

    let token_client = TokenClient::new(&e, &token_address);

    e.as_contract(&contract_address, || {
        // approve 50, spend 50
        collect_fee(
            &e,
            &token_address,
            50,
            50,
            100,
            &user,
            &recipient,
            FeeAbstractionApproval::Eager,
        );
    });

    let events = e.events().all();
    assert_eq!(events.events().len(), 4);
    assert_eq!(
        events.events().first().unwrap(),
        &Approve {
            owner: user.clone(),
            spender: contract_address.clone(),
            amount: 50,
            live_until_ledger: 100,
        }
        .to_xdr(&e, &token_address)
    );
    assert_eq!(
        events.events().get(1).unwrap(),
        &Transfer { from: user.clone(), to: contract_address.clone(), amount: 50 }
            .to_xdr(&e, &token_address)
    );
    assert_eq!(
        events.events().get(2).unwrap(),
        &Transfer { from: contract_address.clone(), to: recipient.clone(), amount: 50 }
            .to_xdr(&e, &token_address)
    );
    assert_eq!(
        events.events().get(3).unwrap(),
        &FeeCollected {
            user: user.clone(),
            recipient: recipient.clone(),
            token: token_address.clone(),
            amount: 50,
        }
        .to_xdr(&e, &contract_address)
    );

    let allowance = token_client.allowance(&user, &contract_address);
    assert_eq!(allowance, 0);

    assert_eq!(token_client.balance(&recipient), 50);
    assert_eq!(token_client.balance(&user), 950);
    assert_eq!(token_client.balance(&contract_address), 0);
}

#[test]
fn collect_fee_with_eager_approval_to_current_contract() {
    let e = Env::default();
    e.mock_all_auths_allowing_non_root_auth();

    let contract_address = e.register(MockContract, ());
    let user = Address::generate(&e);
    let token_address = e.register(MockToken, (user.clone(),));

    let token_client = TokenClient::new(&e, &token_address);

    e.as_contract(&contract_address, || {
        // approve 50, spend 20, the fee stays on the contract
        collect_fee(
            &e,
            &token_address,
            20,
            50,
            100,
            &user,
            &contract_address,
            FeeAbstractionApproval::Eager,
        );
    });

    let events = e.events().all();
    assert_eq!(events.events().len(), 4);
    assert_eq!(
        events.events().first().unwrap(),
        &Approve {
            owner: user.clone(),
            spender: contract_address.clone(),
            amount: 50,
            live_until_ledger: 100,
        }
        .to_xdr(&e, &token_address)
    );
    assert_eq!(
        events.events().get(1).unwrap(),
        &Transfer { from: user.clone(), to: contract_address.clone(), amount: 50 }
            .to_xdr(&e, &token_address)
    );
    assert_eq!(
        events.events().get(2).unwrap(),
        &Transfer { from: contract_address.clone(), to: user.clone(), amount: 30 }
            .to_xdr(&e, &token_address)
    );
    assert_eq!(
        events.events().get(3).unwrap(),
        &FeeCollected {
            user: user.clone(),
            recipient: contract_address.clone(),
            token: token_address.clone(),
            amount: 20,
        }
        .to_xdr(&e, &contract_address)
    );

    let allowance = token_client.allowance(&user, &contract_address);
    assert_eq!(allowance, 0);

    assert_eq!(token_client.balance(&contract_address), 20);
    assert_eq!(token_client.balance(&user), 980);
}

#[test]
#[should_panic(expected = "Error(Contract, #100)")]
fn collect_fee_with_eager_approval_requires_max_fee_balance() {
    let e = Env::default();
    e.mock_all_auths_allowing_non_root_auth();

    let contract_address = e.register(MockContract, ());
    let user = Address::generate(&e);
    let token_address = e.register(MockToken, (user.clone(),));
    let recipient = Address::generate(&e);
    let other = Address::generate(&e);

    let token_client = TokenClient::new(&e, &token_address);
    // the user keeps 25, which covers the fee but not the approved maximum
    token_client.transfer(&user, &other, &975);

    e.as_contract(&contract_address, || {
        collect_fee(
            &e,
            &token_address,
            20,
            50,
            100,
            &user,
            &recipient,
            FeeAbstractionApproval::Eager,
        );
    });
}

#[test]
fn collect_fee_with_lazy_approval_no_previous() {
    let e = Env::default();
    e.mock_all_auths_allowing_non_root_auth();

    let contract_address = e.register(MockContract, ());
    let user = Address::generate(&e);
    let token_address = e.register(MockToken, (user.clone(),));
    let recipient = Address::generate(&e);

    let max_fee_amount = 50;

    let token_client = TokenClient::new(&e, &token_address);
    // no previous approvals

    e.as_contract(&contract_address, || {
        // approve 50, spend 20
        collect_fee(
            &e,
            &token_address,
            20,
            max_fee_amount,
            100,
            &user,
            &recipient,
            FeeAbstractionApproval::Lazy,
        );
    });

    let events = e.events().all();
    // approval, transfer and collect fee
    assert_eq!(events.events().len(), 3);

    let allowance = token_client.allowance(&user, &contract_address);
    assert_eq!(allowance, 30);

    let balance = token_client.balance(&recipient);
    assert_eq!(balance, 20);
}

#[test]
fn collect_fee_with_lazy_approval_higher_previous() {
    let e = Env::default();
    e.mock_all_auths_allowing_non_root_auth();

    let contract_address = e.register(MockContract, ());
    let user = Address::generate(&e);
    let token_address = e.register(MockToken, (user.clone(),));
    let recipient = Address::generate(&e);

    let max_fee_amount = 50;

    let token_client = TokenClient::new(&e, &token_address);
    // approve initially > max_fee_amount
    token_client.approve(&user, &contract_address, &60, &100);

    e.as_contract(&contract_address, || {
        // no approval, only spend 20
        collect_fee(
            &e,
            &token_address,
            20,
            max_fee_amount,
            100,
            &user,
            &recipient,
            FeeAbstractionApproval::Lazy,
        );
    });

    let allowance = token_client.allowance(&user, &contract_address);
    assert_eq!(allowance, 40);

    let balance = token_client.balance(&recipient);
    assert_eq!(balance, 20);
}

#[test]
fn collect_fee_with_lazy_approval_lower_previous() {
    let e = Env::default();
    e.mock_all_auths_allowing_non_root_auth();

    let contract_address = e.register(MockContract, ());
    let user = Address::generate(&e);
    let token_address = e.register(MockToken, (user.clone(),));
    let recipient = Address::generate(&e);

    let max_fee_amount = 50;

    let token_client = TokenClient::new(&e, &token_address);
    // approve initially < max_fee_amount
    token_client.approve(&user, &contract_address, &30, &100);

    e.as_contract(&contract_address, || {
        // approve 50 by overwriting the previous 30 and spend 20
        collect_fee(
            &e,
            &token_address,
            20,
            max_fee_amount,
            100,
            &user,
            &recipient,
            FeeAbstractionApproval::Lazy,
        );
    });

    let allowance = token_client.allowance(&user, &contract_address);
    assert_eq!(allowance, 30);

    let balance = token_client.balance(&recipient);
    assert_eq!(balance, 20);
}

#[test]
#[should_panic(expected = "Error(Contract, #5006)")]
fn collect_fee_with_lazy_approval_expired_ledger_panics() {
    let e = Env::default();
    e.mock_all_auths_allowing_non_root_auth();

    let contract_address = e.register(MockContract, ());
    let user = Address::generate(&e);
    let token_address = e.register(MockToken, (user.clone(),));
    let recipient = Address::generate(&e);

    let max_fee_amount = 50;

    let token_client = TokenClient::new(&e, &token_address);
    // approve enough (100 > max_fee_amount) till ledger 200
    token_client.approve(&user, &contract_address, &100, &200);

    e.ledger().set_sequence_number(101);

    e.as_contract(&contract_address, || {
        collect_fee(
            &e,
            &token_address,
            20,
            max_fee_amount,
            100, // expiration_ledger < 101
            &user,
            &recipient,
            FeeAbstractionApproval::Lazy,
        );
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #5005)")]
fn collect_fee_panics_invalid_user() {
    let e = Env::default();

    let contract_address = e.register(MockContract, ());
    let user = Address::generate(&e);
    let token_address = e.register(MockToken, (user.clone(),));
    let recipient = Address::generate(&e);

    e.as_contract(&contract_address, || {
        collect_fee(
            &e,
            &token_address,
            20,
            50,
            100,
            &contract_address,
            &recipient,
            FeeAbstractionApproval::Lazy,
        );
    });
}

#[test]
fn collect_fee_and_invoke_success() {
    let e = Env::default();
    e.mock_all_auths();

    let user = Address::generate(&e);
    let token = e.register(MockToken, (user.clone(),));
    let fee_recipient = Address::generate(&e);

    let contract_address = e.register(MockContract, ());

    let current_ledger = e.ledger().sequence();
    let target_contract = e.register(MockTarget, ());
    let target_fn = Symbol::new(&e, "greet");
    let target_args: Vec<Val> = vec![&e];

    let greeting = e.as_contract(&contract_address, || {
        collect_fee_and_invoke(
            &e,
            &token,
            20,
            50,
            current_ledger + 10,
            &target_contract,
            &target_fn,
            &target_args,
            &user,
            &fee_recipient,
            FeeAbstractionApproval::Lazy,
        )
    });
    assert_eq!(String::from_val(&e, &greeting), String::from_str(&e, "hello"));

    let events = e.events().all();
    assert_eq!(events.events().len(), 4);
}

#[test]
fn collect_fee_and_invoke_user_signs_own_address() {
    let e = Env::default();
    e.mock_all_auths();

    let contract_address = e.register(MockContract, ());
    let target_contract = e.register(MockTarget, ());
    let user = Address::generate(&e);
    let token_address = e.register(MockToken, (user.clone(),));
    let recipient = Address::generate(&e);
    let target_fn = Symbol::new(&e, "greet");
    let target_args = Vec::<Val>::new(&e);

    // With enough allowance left, `Lazy` asks for no approval, so the signed
    // arguments are the only place that names the user.
    TokenClient::new(&e, &token_address).approve(&user, &contract_address, &100, &100);

    e.as_contract(&contract_address, || {
        collect_fee_and_invoke(
            &e,
            &token_address,
            20,
            50,
            100,
            &target_contract,
            &target_fn,
            &target_args,
            &user,
            &recipient,
            FeeAbstractionApproval::Lazy,
        );
    });

    let auths = e.auths();
    assert_eq!(auths.len(), 1);
    let (signer, invocation) = &auths[0];
    assert_eq!(signer, &user);
    assert!(invocation.sub_invocations.is_empty());
    let AuthorizedFunction::Contract((_, _, args)) = &invocation.function else {
        panic!("expected a contract call")
    };
    let expected: Vec<Val> =
        (token_address, 50i128, 100u32, target_contract, target_fn, target_args, user.clone())
            .into_val(&e);
    assert_eq!(args, &expected);
}

#[test]
#[should_panic(expected = "Error(Contract, #5007)")]
fn collect_fee_and_invoke_current_contract_in_target_args_panics() {
    let e = Env::default();
    e.mock_all_auths();

    let user = Address::generate(&e);
    let token = e.register(MockToken, (user.clone(),));
    let fee_recipient = Address::generate(&e);
    let attacker = Address::generate(&e);

    let contract_address = e.register(MockContract, ());

    let current_ledger = e.ledger().sequence();
    let target_fn = Symbol::new(&e, "transfer");
    let target_args: Vec<Val> =
        vec![&e, contract_address.into_val(&e), attacker.into_val(&e), 1i128.into_val(&e)];

    e.as_contract(&contract_address, || {
        collect_fee_and_invoke(
            &e,
            &token,
            20,
            50,
            current_ledger + 10,
            &token,
            &target_fn,
            &target_args,
            &user,
            &fee_recipient,
            FeeAbstractionApproval::Lazy,
        )
    });
}

// ################## FEE TOKEN ALLOWLIST TESTS ##################

#[test]
fn allowlist_disabled_by_default() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());

    e.as_contract(&contract_address, || {
        assert!(!is_fee_token_allowlist_enabled(&e));
    });
}

#[test]
fn set_allowed_fee_token_success() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    let token = Address::generate(&e);

    e.as_contract(&contract_address, || {
        set_allowed_fee_token(&e, &token, true);

        // Should be allowed
        assert!(is_allowed_fee_token(&e, &token));

        // Disallow the token
        set_allowed_fee_token(&e, &token, false);
    });

    // Should emit 2 events (2 token allowlist updates)
    let events = e.events().all();
    assert_eq!(events.events().len(), 2);
}

#[test]
fn swap_and_pop_removal_updates_mappings() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    let token1 = Address::generate(&e);
    let token2 = Address::generate(&e);
    let token3 = Address::generate(&e);

    e.as_contract(&contract_address, || {
        // Allow three tokens -> indices 0,1,2
        set_allowed_fee_token(&e, &token1, true);
        set_allowed_fee_token(&e, &token2, true);
        set_allowed_fee_token(&e, &token3, true);

        // Remove the middle token (index 1). This should trigger swap-and-pop,
        // moving token3 from index 2 to index 1 and updating its TokenIndex.
        set_allowed_fee_token(&e, &token2, false);

        // token3 is now at index 1
        let i: u32 = e
            .storage()
            .persistent()
            .get(&FeeAbstractionStorageKey::TokenIndex(token3.clone()))
            .unwrap();
        assert_eq!(i, 1);
    });
}

#[test]
fn swap_and_pop_removal_extends_moved_token_entries() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    let token1 = Address::generate(&e);
    let token2 = Address::generate(&e);
    let token3 = Address::generate(&e);

    e.as_contract(&contract_address, || {
        set_allowed_fee_token(&e, &token1, true);
        set_allowed_fee_token(&e, &token2, true);
        set_allowed_fee_token(&e, &token3, true);

        // token3's entries are extended, token1's keep their creation TTL.
        assert!(is_allowed_fee_token(&e, &token3));

        // token3 moves from index 2 into token1's slot at index 0.
        set_allowed_fee_token(&e, &token1, false);

        let slot_key = FeeAbstractionStorageKey::Token(0);
        let index_key = FeeAbstractionStorageKey::TokenIndex(token3.clone());
        assert_eq!(e.storage().persistent().get_ttl(&slot_key), FEE_ABSTRACTION_EXTEND_AMOUNT);
        assert_eq!(e.storage().persistent().get_ttl(&index_key), FEE_ABSTRACTION_EXTEND_AMOUNT);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #5001)")]
fn allowing_already_allowed_token_panics() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    let token = Address::generate(&e);

    e.as_contract(&contract_address, || {
        set_allowed_fee_token(&e, &token, true);
        // Second allow should panic with FeeTokenAlreadyAllowed
        set_allowed_fee_token(&e, &token, true);
    });
}

#[test]
fn not_allowed_token() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    let token = Address::generate(&e);

    e.as_contract(&contract_address, || {
        set_allowed_fee_token(&e, &Address::generate(&e), true);
        // Token not allowed
        assert!(!is_allowed_fee_token(&e, &token));
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #5000)")]
fn not_allowed_token_panics() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    let token = Address::generate(&e);

    e.as_contract(&contract_address, || {
        set_allowed_fee_token(&e, &Address::generate(&e), true);
        collect_fee(
            &e,
            &token,
            20,
            50,
            100,
            &Address::generate(&e),
            &Address::generate(&e),
            FeeAbstractionApproval::Eager,
        );
    });
}

#[test]
fn allowlist_disabled_allows_all_tokens() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    let token = Address::generate(&e);

    e.as_contract(&contract_address, || {
        // Allowlist disabled when no tokens are allowed
        // Should return true even though token is not explicitly allowed
        assert!(is_allowed_fee_token(&e, &token));
    });
}

// ################## VALIDATION TESTS ##################

#[test]
fn validate_fee_bounds_success() {
    let e = Env::default();
    validate_fee_bounds(&e, 100, 100);
    validate_fee_bounds(&e, 50, 100);
}

#[test]
#[should_panic(expected = "Error(Contract, #5003)")]
fn validate_fee_bounds_exceeds_max() {
    let e = Env::default();
    validate_fee_bounds(&e, 101, 100);
}

#[test]
#[should_panic(expected = "Error(Contract, #5003)")]
fn validate_fee_bounds_zero() {
    let e = Env::default();
    validate_fee_bounds(&e, 0, 100);
}

#[test]
#[should_panic(expected = "Error(Contract, #5003)")]
fn validate_fee_bounds_neg() {
    let e = Env::default();
    validate_fee_bounds(&e, 0, -1);
}

#[test]
#[should_panic(expected = "Error(Contract, #5006)")]
fn validate_expiration_ledger_past() {
    let e = Env::default();
    e.ledger().set_sequence_number(10);
    validate_expiration_ledger(&e, 9);
}

#[test]
fn validate_target_args_success() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    let target_args: Vec<Val> = vec![
        &e,
        Address::generate(&e).into_val(&e),
        Symbol::new(&e, "transfer").into_val(&e),
        1i128.into_val(&e),
    ];

    e.as_contract(&contract_address, || validate_target_args(&e, &target_args));
}

#[test]
#[should_panic(expected = "Error(Contract, #5007)")]
fn validate_target_args_current_contract_panics() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    let target_args: Vec<Val> = vec![
        &e,
        Address::generate(&e).into_val(&e),
        Address::generate(&e).into_val(&e),
        contract_address.into_val(&e),
    ];

    e.as_contract(&contract_address, || validate_target_args(&e, &target_args));
}

#[test]
fn validate_target_args_other_addresses_at_any_depth_success() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    let other_contract = e.register(MockContract, ());
    let other = Address::generate(&e);
    let target_args: Vec<Val> = vec![
        &e,
        MuxedAddress::generate(&e).into_val(&e),
        MuxedAddress::new(other_contract.clone(), 7).into_val(&e),
        vec![&e, other.clone(), other_contract.clone()].into_val(&e),
        vec![&e, MuxedAddress::new(other.clone(), 7)].into_val(&e),
        map![&e, (other.clone(), other_contract.clone())].into_val(&e),
        MockTransfer { from: other.clone(), amount: 1 }.into_val(&e),
        MockSource::Account(other_contract).into_val(&e),
    ];

    e.as_contract(&contract_address, || validate_target_args(&e, &target_args));
}

#[test]
#[should_panic(expected = "Error(Contract, #5007)")]
fn validate_target_args_current_contract_in_vec_panics() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    let recipients = vec![&e, Address::generate(&e), contract_address.clone()];
    let target_args: Vec<Val> = vec![&e, recipients.into_val(&e), 1i128.into_val(&e)];

    e.as_contract(&contract_address, || validate_target_args(&e, &target_args));
}

#[test]
#[should_panic(expected = "Error(Contract, #5007)")]
fn validate_target_args_current_contract_as_map_key_panics() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    let debits = map![&e, (contract_address.clone(), 1i128)];
    let target_args: Vec<Val> = vec![&e, debits.into_val(&e)];

    e.as_contract(&contract_address, || validate_target_args(&e, &target_args));
}

#[test]
#[should_panic(expected = "Error(Contract, #5007)")]
fn validate_target_args_current_contract_as_map_value_panics() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    let accounts = map![&e, (1u32, contract_address.clone())];
    let target_args: Vec<Val> = vec![&e, accounts.into_val(&e)];

    e.as_contract(&contract_address, || validate_target_args(&e, &target_args));
}

#[test]
#[should_panic(expected = "Error(Contract, #5007)")]
fn validate_target_args_current_contract_in_struct_panics() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    let transfer = MockTransfer { from: contract_address.clone(), amount: 1 };
    let target_args: Vec<Val> = vec![&e, transfer.into_val(&e)];

    e.as_contract(&contract_address, || validate_target_args(&e, &target_args));
}

#[test]
#[should_panic(expected = "Error(Contract, #5007)")]
fn validate_target_args_current_contract_in_enum_panics() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    let source = MockSource::Account(contract_address.clone());
    let target_args: Vec<Val> = vec![&e, source.into_val(&e)];

    e.as_contract(&contract_address, || validate_target_args(&e, &target_args));
}

#[test]
#[should_panic(expected = "Error(Contract, #5007)")]
fn validate_target_args_muxed_current_contract_panics() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    let muxed = MuxedAddress::new(contract_address.clone(), 7);
    let target_args: Vec<Val> = vec![&e, muxed.into_val(&e)];

    e.as_contract(&contract_address, || validate_target_args(&e, &target_args));
}

#[test]
#[should_panic(expected = "Error(Contract, #5007)")]
fn validate_target_args_nested_muxed_current_contract_panics() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    let muxed = MuxedAddress::new(contract_address.clone(), 7);
    let batch = vec![&e, map![&e, (Symbol::new(&e, "from"), muxed)]];
    let target_args: Vec<Val> = vec![&e, batch.into_val(&e)];

    e.as_contract(&contract_address, || validate_target_args(&e, &target_args));
}

#[test]
#[should_panic(expected = "Error(Contract, #5007)")]
fn validate_target_args_muxed_current_contract_as_map_key_panics() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    let muxed = MuxedAddress::new(contract_address.clone(), 7);
    let debits = map![&e, (muxed, 1i128)];
    let target_args: Vec<Val> = vec![&e, debits.into_val(&e)];

    e.as_contract(&contract_address, || validate_target_args(&e, &target_args));
}

#[test]
#[should_panic(expected = "Error(Contract, #5007)")]
fn validate_target_args_current_contract_in_tuple_panics() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    let debit = (contract_address.clone(), 1i128);
    let target_args: Vec<Val> = vec![&e, debit.into_val(&e)];

    e.as_contract(&contract_address, || validate_target_args(&e, &target_args));
}

#[test]
#[should_panic(expected = "Error(Contract, #5007)")]
fn validate_target_args_current_contract_in_option_panics() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    let spenders: Vec<Option<Address>> = vec![&e, None, Some(contract_address.clone())];
    let target_args: Vec<Val> = vec![&e, spenders.into_val(&e)];

    e.as_contract(&contract_address, || validate_target_args(&e, &target_args));
}

// ################## TOKEN SWEEPING TESTS ##################

#[test]
fn sweep_token_full_balance() {
    let e = Env::default();
    e.mock_all_auths_allowing_non_root_auth();

    let contract_address = e.register(MockContract, ());
    let recipient = Address::generate(&e);

    let token_address = e.register(MockToken, (contract_address.clone(),));
    let token_client = TokenClient::new(&e, &token_address);

    let balance = token_client.balance(&contract_address);

    e.as_contract(&contract_address, || sweep_token(&e, &token_address, &recipient, balance));

    // transfer + token swept
    let events = e.events().all();
    assert_eq!(events.events().len(), 2);

    assert_eq!(token_client.balance(&recipient), balance);
    assert_eq!(token_client.balance(&contract_address), 0i128);
}

#[test]
fn sweep_token_partial_amount() {
    let e = Env::default();
    e.mock_all_auths_allowing_non_root_auth();

    let contract_address = e.register(MockContract, ());
    let recipient = Address::generate(&e);

    let token_address = e.register(MockToken, (contract_address.clone(),));
    let token_client = TokenClient::new(&e, &token_address);

    let balance = token_client.balance(&contract_address);
    let amount = 300;

    e.as_contract(&contract_address, || sweep_token(&e, &token_address, &recipient, amount));

    assert_eq!(token_client.balance(&recipient), amount);
    assert_eq!(token_client.balance(&contract_address), balance - amount);
}

#[test]
#[should_panic(expected = "Error(Contract, #100)")]
fn sweep_token_amount_above_balance_panics() {
    let e = Env::default();
    e.mock_all_auths_allowing_non_root_auth();

    let contract_address = e.register(MockContract, ());
    let token_address = e.register(MockToken, (contract_address.clone(),));
    let recipient = Address::generate(&e);

    let balance = TokenClient::new(&e, &token_address).balance(&contract_address);

    e.as_contract(&contract_address, || {
        sweep_token(&e, &token_address, &recipient, balance + 1);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #5004)")]
fn sweep_token_zero_amount_panics() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    let token_address = e.register(MockToken, (contract_address.clone(),));
    let recipient = Address::generate(&e);

    e.as_contract(&contract_address, || {
        sweep_token(&e, &token_address, &recipient, 0);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #5004)")]
fn sweep_token_negative_amount_panics() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    let token_address = e.register(MockToken, (contract_address.clone(),));
    let recipient = Address::generate(&e);

    e.as_contract(&contract_address, || {
        sweep_token(&e, &token_address, &recipient, -1);
    });
}
