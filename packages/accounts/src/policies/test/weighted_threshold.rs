extern crate std;

use soroban_sdk::{
    auth::{Context, ContractExecutable, CreateContractWithConstructorHostFnContext},
    contract,
    testutils::{Address as _, Events},
    Address, Bytes, BytesN, Env, Event, IntoVal, Map, Vec,
};
use stellar_test_utils::{assert_events_and_return_within, LIBRARY_HEADROOM_PERCENT};

use crate::{
    policies::{weighted_threshold::*, EnforcedContext, EnforcedExecutable},
    smart_account::{ContextRule, ContextRuleType, Signer},
};

#[contract]
struct MockContract;

fn create_test_context_rule(e: &Env) -> ContextRule {
    let signers = Vec::from_array(
        e,
        [Signer::Delegated(Address::generate(e)), Signer::Delegated(Address::generate(e))],
    );
    ContextRule {
        id: 1,
        context_type: ContextRuleType::Default,
        name: soroban_sdk::String::from_str(e, "test_rule"),
        signers,
        signer_ids: Vec::from_array(e, [1, 2]),
        policies: Vec::new(e),
        policy_ids: Vec::new(e),
        valid_until: None,
    }
}

fn create_test_weights(e: &Env, context_rule: &ContextRule) -> Map<Signer, u32> {
    Map::from_array(
        e,
        [
            (context_rule.signers.get_unchecked(0), 100u32),
            (context_rule.signers.get_unchecked(1), 50u32),
        ],
    )
}

#[test]
fn install_success() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let weights = create_test_weights(&e, &context_rule);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 75 };

        install(&e, &params, &context_rule, &smart_account);

        assert_eq!(get_threshold(&e, context_rule.id, &smart_account), 75);
        let stored_weights = get_signer_weights(&e, &context_rule, &smart_account);
        assert_eq!(stored_weights.len(), 2);

        // Verify install event was emitted
        assert_eq!(e.events().all().events().len(), 1);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3214)")]
fn install_already_installed_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);

    e.mock_all_auths();
    let context_rule = create_test_context_rule(&e);
    let weights = create_test_weights(&e, &context_rule);
    let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 75 };

    e.as_contract(&address, || {
        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        install(&e, &params, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3211)")]
fn install_zero_threshold_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let weights = create_test_weights(&e, &context_rule);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = WeightedThresholdAccountParams {
            signer_weights: weights,
            threshold: 0, // Invalid
        };

        install(&e, &params, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3215)")]
fn install_zero_weight_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let mut context_rule = create_test_context_rule(&e);
    let zero_weight_signer = Signer::Delegated(Address::generate(&e));
    context_rule.signers.push_back(zero_weight_signer.clone());
    context_rule.signer_ids.push_back(3);
    let mut weights = create_test_weights(&e, &context_rule);
    weights.set(zero_weight_signer, 0);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 75 };

        install(&e, &params, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3211)")]
fn install_threshold_exceeds_total_weight_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let weights = create_test_weights(&e, &context_rule);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = WeightedThresholdAccountParams {
            signer_weights: weights,
            threshold: 200, // Exceeds total weight of 150
        };

        install(&e, &params, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3211)")]
fn install_threshold_reachable_only_with_non_signer_weight_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let mut weights = create_test_weights(&e, &context_rule);
    weights.set(Signer::Delegated(Address::generate(&e)), 100);

    e.mock_all_auths();

    e.as_contract(&address, || {
        // All weights sum to 250, but the rule's signers only reach 150
        let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 200 };

        install(&e, &params, &context_rule, &smart_account);
    });
}

#[test]
fn install_with_non_signer_weight_success() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let mut weights = create_test_weights(&e, &context_rule);
    weights.set(Signer::Delegated(Address::generate(&e)), 100);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 150 };

        install(&e, &params, &context_rule, &smart_account);

        assert_eq!(get_threshold(&e, context_rule.id, &smart_account), 150);
        assert_eq!(get_signer_weights(&e, &context_rule, &smart_account).len(), 3);
    });
}

#[test]
fn calculate_weight_success() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let weights = create_test_weights(&e, &context_rule);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 75 };

        install(&e, &params, &context_rule, &smart_account);

        let total_weight =
            calculate_weight(&e, &context_rule.signers, &context_rule, &smart_account);

        assert_eq!(total_weight, 150);
    });
}

#[test]
fn calculate_weight_partial_signers() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let weights = create_test_weights(&e, &context_rule);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 75 };

        install(&e, &params, &context_rule, &smart_account);

        let signers = Vec::from_array(&e, [context_rule.signers.get_unchecked(0)]);
        let total_weight = calculate_weight(&e, &signers, &context_rule, &smart_account);

        assert_eq!(total_weight, 100);
    });
}

#[test]
fn calculate_weight_signer_without_weight() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let weights = create_test_weights(&e, &context_rule);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 75 };

        install(&e, &params, &context_rule, &smart_account);

        // Create a signer that doesn't have weight assigned
        let unknown_signer = Address::generate(&e);
        let signers = Vec::from_array(
            &e,
            [
                context_rule.signers.get_unchecked(0), // This has weight 100
                Signer::Delegated(unknown_signer),     // This has no weight assigned
            ],
        );

        let total_weight = calculate_weight(&e, &signers, &context_rule, &smart_account);

        // Should only count the first signer's weight (100), unknown_signer is
        // skipped
        assert_eq!(total_weight, 100);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3210)")]
fn calculate_weight_not_installed_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);

    e.as_contract(&address, || {
        let signers = Vec::from_array(&e, [Signer::Delegated(Address::generate(&e))]);
        let context_rule = create_test_context_rule(&e);
        calculate_weight(&e, &signers, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3212)")]
fn calculate_weight_overflow_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let signer = context_rule.signers.get_unchecked(0);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let weights = Map::from_array(&e, [(signer.clone(), u32::MAX)]);
        let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 100 };
        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        // A repeated signer is counted once per occurrence
        let signers = Vec::from_array(&e, [signer.clone(), signer]);
        calculate_weight(&e, &signers, &context_rule, &smart_account);
    });
}

#[test]
fn enforce_success() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let signer = context_rule.signers.get_unchecked(0);
    let authenticated_signers = Vec::from_array(&e, [signer.clone()]);
    let mut signer_weights = Map::new(&e);
    signer_weights.set(signer, 100);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = WeightedThresholdAccountParams { signer_weights, threshold: 75 };

        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        let context = Context::Contract(soroban_sdk::auth::ContractContext {
            contract: Address::generate(&e),
            fn_name: soroban_sdk::symbol_short!("test"),
            args: ().into_val(&e),
        });

        enforce(&e, &context, &authenticated_signers, &context_rule, &smart_account);

        assert_eq!(e.events().all().events().len(), 1)
    });
}

#[test]
fn set_threshold_success() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let weights = create_test_weights(&e, &context_rule);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 75 };

        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        set_threshold(&e, 100, &context_rule, &smart_account);
        assert_eq!(get_threshold(&e, context_rule.id, &smart_account), 100);
        assert_eq!(e.events().all().events().len(), 1);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3211)")]
fn set_threshold_zero_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let weights = create_test_weights(&e, &context_rule);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 75 };

        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        set_threshold(&e, 0, &context_rule, &smart_account); // Invalid threshold
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3212)")]
fn install_math_overflow_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        // Create weights that will overflow when added together
        let weights = Map::from_array(
            &e,
            [
                (context_rule.signers.get_unchecked(0), u32::MAX),
                (context_rule.signers.get_unchecked(1), 1u32),
            ],
        );

        let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 100 };

        install(&e, &params, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3212)")]
fn install_non_signer_weight_overflow_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        // The rule's signers alone sum to u32::MAX
        let weights = Map::from_array(
            &e,
            [
                (context_rule.signers.get_unchecked(0), u32::MAX),
                (Signer::Delegated(Address::generate(&e)), 1u32),
            ],
        );

        let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 100 };

        install(&e, &params, &context_rule, &smart_account);
    });
}

#[test]
fn set_signer_weight_success() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let weights = create_test_weights(&e, &context_rule);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 75 };

        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        let new_signer = Signer::Delegated(Address::generate(&e));
        set_signer_weight(&e, &new_signer, 25, &context_rule, &smart_account);

        let updated_weights = get_signer_weights(&e, &context_rule, &smart_account);
        assert_eq!(updated_weights.get(new_signer).unwrap(), 25);
        assert_eq!(e.events().all().events().len(), 1);
    });
}

#[test]
fn set_signer_weight_zero_removes_signer() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let weights = create_test_weights(&e, &context_rule);
    let signer2 = context_rule.signers.get_unchecked(1);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 75 };

        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        set_signer_weight(&e, &signer2, 0, &context_rule, &smart_account);

        let updated_weights = get_signer_weights(&e, &context_rule, &smart_account);
        assert_eq!(updated_weights.len(), 1);
        assert!(!updated_weights.contains_key(signer2.clone()));
        assert_eq!(updated_weights.get(context_rule.signers.get_unchecked(0)).unwrap(), 100);

        let events = e.events().all();
        assert_eq!(events.events().len(), 1);
        assert_eq!(
            events.events().first().unwrap(),
            &WeightedSignerWeightChanged {
                smart_account: smart_account.clone(),
                context_rule_id: context_rule.id,
                signer: signer2.clone(),
                weight: 0,
            }
            .to_xdr(&e, &address),
        );
    });
}

#[test]
fn set_signer_weight_zero_for_unweighted_signer_success() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let weights = create_test_weights(&e, &context_rule);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 75 };

        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        let unweighted_signer = Signer::Delegated(Address::generate(&e));
        set_signer_weight(&e, &unweighted_signer, 0, &context_rule, &smart_account);

        let updated_weights = get_signer_weights(&e, &context_rule, &smart_account);
        assert_eq!(updated_weights.len(), 2);
        assert!(!updated_weights.contains_key(unweighted_signer));
        assert_eq!(e.events().all().events().len(), 0);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3211)")]
fn set_signer_weight_zero_makes_threshold_unreachable_fails() {
    let e = Env::default();
    e.mock_all_auths();

    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let weights = create_test_weights(&e, &context_rule);

    e.as_contract(&address, || {
        let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 75 };

        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        // Removing signer1 leaves only signer2's weight of 50
        let signer1 = context_rule.signers.get_unchecked(0);
        set_signer_weight(&e, &signer1, 0, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3211)")]
fn set_threshold_above_weight_left_by_removed_signer_fails() {
    let e = Env::default();
    e.mock_all_auths();

    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let weights = create_test_weights(&e, &context_rule);

    e.as_contract(&address, || {
        let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 75 };

        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        let signer2 = context_rule.signers.get_unchecked(1);
        set_signer_weight(&e, &signer2, 0, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        // Only signer1's weight of 100 remains
        set_threshold(&e, 101, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3210)")]
fn set_threshold_not_installed_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let context_rule = create_test_context_rule(&e);

        // Try to set threshold without installing the policy first
        set_threshold(&e, 100, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3210)")]
fn set_signer_weight_not_installed_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let context_rule = create_test_context_rule(&e);
        let new_signer = Signer::Delegated(Address::generate(&e));

        // Try to set signer weight without installing the policy first
        set_signer_weight(&e, &new_signer, 25, &context_rule, &smart_account);
    });
}

#[test]
fn uninstall_success() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let weights = create_test_weights(&e, &context_rule);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 75 };

        install(&e, &params, &context_rule, &smart_account);

        // Verify it's installed
        assert_eq!(get_threshold(&e, context_rule.id, &smart_account), 75);
    });

    e.as_contract(&address, || {
        uninstall(&e, &context_rule, &smart_account);

        // Verify uninstall event
        assert_eq!(e.events().all().events().len(), 1);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3210)")]
fn uninstall_not_installed_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let context_rule = create_test_context_rule(&e);
        uninstall(&e, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3211)")]
fn set_threshold_unreachable_fails() {
    let e = Env::default();
    e.mock_all_auths();

    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let weights = create_test_weights(&e, &context_rule);

    e.as_contract(&address, || {
        let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 75 };

        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        // Try to set threshold higher than total weight (150)
        set_threshold(&e, 200, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3211)")]
fn set_signer_weight_makes_threshold_unreachable_fails() {
    let e = Env::default();
    e.mock_all_auths();

    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let weights = create_test_weights(&e, &context_rule);

    e.as_contract(&address, || {
        let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 75 };

        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        // Reduce signer1's weight from 100 to 10, making total weight 60
        // (10+50) This makes threshold 75 unreachable
        let signer1 = context_rule.signers.get_unchecked(0);
        set_signer_weight(&e, &signer1, 10, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3211)")]
fn set_threshold_reachable_only_with_non_signer_weight_fails() {
    let e = Env::default();
    e.mock_all_auths();

    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let weights = create_test_weights(&e, &context_rule);

    e.as_contract(&address, || {
        let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 75 };

        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        let non_rule_signer = Signer::Delegated(Address::generate(&e));
        set_signer_weight(&e, &non_rule_signer, 100, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        // All weights sum to 250, but the rule's signers only reach 150
        set_threshold(&e, 200, &context_rule, &smart_account);
    });
}

#[test]
fn set_threshold_with_joined_signer_weight_success() {
    let e = Env::default();
    e.mock_all_auths();

    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let weights = create_test_weights(&e, &context_rule);
    let new_signer = Signer::Delegated(Address::generate(&e));

    e.as_contract(&address, || {
        let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 75 };

        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        set_signer_weight(&e, &new_signer, 100, &context_rule, &smart_account);
    });

    let mut joined_rule = context_rule.clone();
    joined_rule.signers.push_back(new_signer);
    joined_rule.signer_ids.push_back(3);

    e.as_contract(&address, || {
        // 250 is reachable only with the new signer's weight
        set_threshold(&e, 250, &joined_rule, &smart_account);
        assert_eq!(get_threshold(&e, joined_rule.id, &smart_account), 250);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3212)")]
fn set_threshold_math_overflow_fails() {
    let e = Env::default();
    e.mock_all_auths();

    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let mut context_rule = create_test_context_rule(&e);
    let signer = context_rule.signers.get_unchecked(0);

    e.as_contract(&address, || {
        let weights = Map::from_array(&e, [(signer.clone(), u32::MAX)]);
        let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 100 };

        install(&e, &params, &context_rule, &smart_account);
    });

    // A repeated signer is counted once per occurrence
    context_rule.signers.push_back(signer);

    e.as_contract(&address, || {
        set_threshold(&e, 100, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3212)")]
fn set_signer_weight_non_signer_weight_overflow_fails() {
    let e = Env::default();
    e.mock_all_auths();

    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let weights = create_test_weights(&e, &context_rule);

    e.as_contract(&address, || {
        let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 75 };

        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        let non_rule_signer = Signer::Delegated(Address::generate(&e));
        set_signer_weight(&e, &non_rule_signer, u32::MAX, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3211)")]
fn set_signer_weight_with_non_signer_weight_makes_threshold_unreachable_fails() {
    let e = Env::default();
    e.mock_all_auths();

    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let mut weights = create_test_weights(&e, &context_rule);
    weights.set(Signer::Delegated(Address::generate(&e)), 100);

    e.as_contract(&address, || {
        let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 75 };

        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        // All weights would sum to 160, but the rule's signers only reach 60
        let signer1 = context_rule.signers.get_unchecked(0);
        set_signer_weight(&e, &signer1, 10, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3210)")]
fn enforce_not_installed_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let context_rule = create_test_context_rule(&e);
        let authenticated_signers = context_rule.signers.clone();

        let context = Context::Contract(soroban_sdk::auth::ContractContext {
            contract: Address::generate(&e),
            fn_name: soroban_sdk::symbol_short!("test"),
            args: ().into_val(&e),
        });

        // Try to enforce without installing the policy first
        enforce(&e, &context, &authenticated_signers, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3213)")]
fn enforce_threshold_not_met_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let weights = create_test_weights(&e, &context_rule);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 75 };

        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        // Only the second signer authenticated with weight 50, but threshold is
        // 75
        let authenticated_signers = Vec::from_array(&e, [context_rule.signers.get_unchecked(1)]);

        let context = Context::Contract(soroban_sdk::auth::ContractContext {
            contract: Address::generate(&e),
            fn_name: soroban_sdk::symbol_short!("test"),
            args: ().into_val(&e),
        });

        // Should fail because weight is 50 but threshold is 75
        enforce(&e, &context, &authenticated_signers, &context_rule, &smart_account);
    });
}

#[test]
fn enforce_with_removed_signer_success() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let weights = create_test_weights(&e, &context_rule);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 75 };

        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        let signer2 = context_rule.signers.get_unchecked(1);
        set_signer_weight(&e, &signer2, 0, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        let total_weight =
            calculate_weight(&e, &context_rule.signers, &context_rule, &smart_account);
        assert_eq!(total_weight, 100);

        let context = Context::Contract(soroban_sdk::auth::ContractContext {
            contract: Address::generate(&e),
            fn_name: soroban_sdk::symbol_short!("test"),
            args: ().into_val(&e),
        });

        enforce(&e, &context, &context_rule.signers, &context_rule, &smart_account);

        assert_eq!(e.events().all().events().len(), 1)
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3213)")]
fn enforce_removed_signer_alone_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let weights = create_test_weights(&e, &context_rule);
    let signer2 = context_rule.signers.get_unchecked(1);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = WeightedThresholdAccountParams { signer_weights: weights, threshold: 50 };

        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        set_signer_weight(&e, &signer2, 0, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        let authenticated_signers = Vec::from_array(&e, [signer2.clone()]);

        let context = Context::Contract(soroban_sdk::auth::ContractContext {
            contract: Address::generate(&e),
            fn_name: soroban_sdk::symbol_short!("test"),
            args: ().into_val(&e),
        });

        // signer2's former weight of 50 met the threshold of 50
        enforce(&e, &context, &authenticated_signers, &context_rule, &smart_account);
    });
}

#[test]
fn enforce_with_large_constructor_arguments_succeeds() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let signer = context_rule.signers.get_unchecked(0);
    let authenticated_signers = Vec::from_array(&e, [signer.clone()]);
    let mut signer_weights = Map::new(&e);
    signer_weights.set(signer, 100);

    e.mock_all_auths();

    e.as_contract(&address, || {
        let params = WeightedThresholdAccountParams { signer_weights, threshold: 75 };
        install(&e, &params, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        let wasm_hash = BytesN::from_array(&e, &[1; 32]);
        let salt = BytesN::from_array(&e, &[2; 32]);
        let constructor_args =
            Vec::from_array(&e, [Bytes::from_slice(&e, &std::vec![0; 20_000]).into_val(&e)]);
        let context =
            Context::CreateContractWithCtorHostFn(CreateContractWithConstructorHostFnContext {
                executable: ContractExecutable::Wasm(wasm_hash.clone()),
                salt: salt.clone(),
                constructor_args,
            });

        enforce(&e, &context, &authenticated_signers, &context_rule, &smart_account);

        let events = e.events().all();
        assert_eq!(events.events().len(), 1);
        assert_eq!(
            events.events().first().unwrap(),
            &WeightedEnforced {
                smart_account: smart_account.clone(),
                context_rule_id: context_rule.id,
                context: EnforcedContext::CreateContract(
                    EnforcedExecutable::Wasm(wasm_hash),
                    salt,
                ),
                signer_ids: Vec::from_array(&e, [1]),
            }
            .to_xdr(&e, &address),
        );
    });

    assert_events_and_return_within(&e, (), LIBRARY_HEADROOM_PERCENT);
}
