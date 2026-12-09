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
fn update_replaces_weights_and_threshold_together() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let other_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let weights = create_test_weights(&e, &context_rule);
    e.mock_all_auths();

    e.as_contract(&address, || {
        let initial = WeightedThresholdAccountParams { signer_weights: weights, threshold: 75 };
        install(&e, &initial, &context_rule, &smart_account);
        assert_eq!(get_epoch(&e, context_rule.id, &smart_account), 1);
    });

    e.as_contract(&address, || {
        let config = WeightedThresholdAccountParams {
            signer_weights: Map::from_array(&e, [(context_rule.signers.get_unchecked(1), 200u32)]),
            threshold: 175,
        };
        let params = WeightedThresholdUpdateParams { config: config.clone(), expected_epoch: 1 };
        update(&e, &params, &context_rule, &smart_account);

        assert_eq!(get_threshold(&e, context_rule.id, &smart_account), 175);
        assert_eq!(get_signer_weights(&e, &context_rule, &smart_account), config.signer_weights);
        assert_eq!(get_epoch(&e, context_rule.id, &smart_account), 2);
        assert_eq!(get_epoch(&e, context_rule.id, &other_account), 0);
        assert_eq!(get_epoch(&e, context_rule.id + 1, &smart_account), 0);

        let events = e.events().all();
        assert_eq!(events.events().len(), 1);
        assert_eq!(
            events.events().first().unwrap(),
            &WeightedConfigUpdated {
                smart_account: smart_account.clone(),
                context_rule_id: context_rule.id,
                config,
                epoch: 2,
            }
            .to_xdr(&e, &address),
        );
    });
}

#[test]
fn update_uses_epoch_zero_for_legacy_config() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    let config = WeightedThresholdAccountParams {
        signer_weights: create_test_weights(&e, &context_rule),
        threshold: 75,
    };
    e.mock_all_auths();

    e.as_contract(&address, || {
        let key =
            WeightedThresholdStorageKey::AccountContext(smart_account.clone(), context_rule.id);
        e.storage().persistent().set(&key, &config);
        assert_eq!(get_threshold(&e, context_rule.id, &smart_account), 75);
        assert_eq!(get_epoch(&e, context_rule.id, &smart_account), 0);

        let params = WeightedThresholdUpdateParams {
            config: WeightedThresholdAccountParams { threshold: 100, ..config },
            expected_epoch: 0,
        };
        update(&e, &params, &context_rule, &smart_account);
        assert_eq!(get_threshold(&e, context_rule.id, &smart_account), 100);
        assert_eq!(get_epoch(&e, context_rule.id, &smart_account), 1);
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
#[should_panic(expected = "Error(Contract, #3210)")]
fn update_requires_installation() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    e.mock_all_auths();

    e.as_contract(&address, || {
        let config = WeightedThresholdAccountParams {
            signer_weights: create_test_weights(&e, &context_rule),
            threshold: 75,
        };
        let params = WeightedThresholdUpdateParams { config, expected_epoch: 0 };
        update(&e, &params, &context_rule, &smart_account);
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
fn update_rejects_threshold_only_reachable_with_non_rule_weight() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    e.mock_all_auths();

    let mut config = WeightedThresholdAccountParams {
        signer_weights: create_test_weights(&e, &context_rule),
        threshold: 75,
    };
    e.as_contract(&address, || {
        install(&e, &config, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        config.signer_weights.set(Signer::Delegated(Address::generate(&e)), 100);
        config.threshold = 175;
        let params = WeightedThresholdUpdateParams { config, expected_epoch: 1 };
        update(&e, &params, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3212)")]
fn update_rejects_weight_overflow() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    e.mock_all_auths();

    let mut config = WeightedThresholdAccountParams {
        signer_weights: create_test_weights(&e, &context_rule),
        threshold: 75,
    };
    e.as_contract(&address, || {
        install(&e, &config, &context_rule, &smart_account);
    });

    e.as_contract(&address, || {
        config.signer_weights.set(Signer::Delegated(Address::generate(&e)), u32::MAX);
        let params = WeightedThresholdUpdateParams { config, expected_epoch: 1 };
        update(&e, &params, &context_rule, &smart_account);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3215)")]
fn update_rejects_epoch_from_previous_installation() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let smart_account = Address::generate(&e);
    let context_rule = create_test_context_rule(&e);
    e.mock_all_auths();

    let config = WeightedThresholdAccountParams {
        signer_weights: create_test_weights(&e, &context_rule),
        threshold: 75,
    };
    let expected_epoch = e.as_contract(&address, || {
        install(&e, &config, &context_rule, &smart_account);
        get_epoch(&e, context_rule.id, &smart_account)
    });
    assert_eq!(expected_epoch, 1);

    e.as_contract(&address, || {
        uninstall(&e, &context_rule, &smart_account);
        assert_eq!(get_epoch(&e, context_rule.id, &smart_account), 1);
    });
    e.as_contract(&address, || {
        install(&e, &config, &context_rule, &smart_account);
        assert_eq!(get_epoch(&e, context_rule.id, &smart_account), 2);
    });
    e.as_contract(&address, || {
        update(
            &e,
            &WeightedThresholdUpdateParams { config, expected_epoch },
            &context_rule,
            &smart_account,
        );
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
