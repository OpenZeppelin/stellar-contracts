extern crate std;

use soroban_sdk::{
    auth::{
        Context, ContractContext, ContractExecutable, ContractExecutableRef,
        CreateContractHostFnContext, CreateContractWithConstructorHostFnContext,
    },
    contract, contractimpl, symbol_short,
    testutils::{Address as _, AuthorizedFunction, Events, Ledger},
    vec, Address, Bytes, BytesN, Env, IntoVal, Map, String, Symbol, TryFromVal, Val, Vec,
};

use crate::{
    policies::Policy,
    smart_account::{
        storage::{
            add_context_rule, authenticate, do_check_auth, get_context_rule,
            get_context_rules_count, get_validated_context_by_id, remove_context_rule,
            update_context_rule_name, update_context_rule_valid_until,
            validate_no_canonical_duplicates, AuthDigestPreimage, AuthPayload, ContextRule,
            ContextRuleType, Signer, SmartAccountStorageKey,
        },
        SmartAccountError, MAX_EXTERNAL_KEY_SIZE,
    },
};

#[contract]
struct MockContract;

#[contract]
struct MockPolicyContract;

#[contractimpl]
impl Policy for MockPolicyContract {
    type AccountParams = Val;

    fn enforce(
        _e: &Env,
        _context: Context,
        _authenticated_signers: Vec<Signer>,
        _rule: ContextRule,
        _smart_account: Address,
    ) {
    }

    fn install(_e: &Env, _param: Val, _rule: ContextRule, _smart_account: Address) {}

    fn uninstall(e: &Env, _rule: ContextRule, _smart_account: Address) {
        let block_uninstall = e.storage().persistent().get(&symbol_short!("veto")).unwrap_or(false);
        if block_uninstall {
            panic!("Veto Uninstall Policy")
        }
    }
}

#[contract]
struct MockVerifierContract;

#[contractimpl]
impl MockVerifierContract {
    pub fn verify(e: &Env, _hash: Bytes, _key_data: Val, _sig_data: Val) -> bool {
        e.storage().persistent().get(&symbol_short!("verify")).unwrap_or(true)
    }

    pub fn canonicalize_key(e: &Env, key_data: Val) -> Bytes {
        Bytes::try_from_val(e, &key_data).unwrap()
    }

    pub fn batch_canonicalize_key(e: &Env, key_data: Vec<Val>) -> Vec<Bytes> {
        Vec::from_iter(e, key_data.iter().map(|key| Bytes::try_from_val(e, &key).unwrap()))
    }
}

fn create_test_signers(e: &Env) -> Vec<Signer> {
    let addr1 = Address::generate(e);
    let addr2 = Address::generate(e);

    Vec::from_array(e, [Signer::Delegated(addr1), Signer::Delegated(addr2)])
}

fn create_test_policies(e: &Env) -> Vec<Address> {
    let policy1 = e.register(MockPolicyContract, ());
    let policy2 = e.register(MockPolicyContract, ());

    Vec::from_array(e, [policy1, policy2])
}

fn create_test_policies_map(e: &Env) -> Map<Address, Val> {
    let policies = create_test_policies(e);
    let mut policies_map = Map::new(e);
    for policy in policies.iter() {
        policies_map.set(policy, Val::from_void().into());
    }
    policies_map
}

fn setup_test_rule(e: &Env, address: &Address) -> ContextRule {
    e.as_contract(address, || {
        let contract_addr = Address::generate(e);

        add_context_rule(
            e,
            &ContextRuleType::CallContract(contract_addr),
            &String::from_str(e, "test_rule"),
            None,
            &create_test_signers(e),
            &Map::new(e),
        )
    })
}

fn get_context(contract: Address, fn_name: Symbol, args: Vec<Val>) -> Context {
    Context::Contract(ContractContext { contract, fn_name, args })
}

fn create_signatures(e: &Env, signers: &Vec<Signer>, context_rule_ids: Vec<u32>) -> AuthPayload {
    let mut signature_map = Map::new(e);
    for signer in signers.iter() {
        signature_map.set(signer, Bytes::new(e));
    }
    AuthPayload { signers: signature_map, context_rule_ids }
}

#[test]
fn do_check_auth_single_context_with_policies_success() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.mock_all_auths();

    e.as_contract(&address, || {
        let contract_addr = Address::generate(&e);
        let context_type = ContextRuleType::CallContract(contract_addr.clone());

        // Add rule with policies
        let policies_map = create_test_policies_map(&e);
        let rule = add_context_rule(
            &e,
            &context_type,
            &String::from_str(&e, "policy_rule"),
            None,
            &Vec::new(&e),
            &policies_map,
        );

        let context = get_context(contract_addr, symbol_short!("test"), vec![&e]);
        let auth_contexts = Vec::from_array(&e, [context]);
        let signatures = create_signatures(&e, &Vec::new(&e), vec![&e, rule.id]);
        let payload = Bytes::from_array(&e, &[1u8; 32]);

        let result = do_check_auth(&e, &e.crypto().sha256(&payload), &signatures, &auth_contexts);

        assert!(result.is_ok());
    });
}

#[test]
fn do_check_auth_multiple_contexts_success() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.mock_all_auths();

    e.as_contract(&address, || {
        let contract_addr1 = Address::generate(&e);
        let contract_addr2 = Address::generate(&e);
        let context_type1 = ContextRuleType::CallContract(contract_addr1.clone());
        let context_type2 = ContextRuleType::CallContract(contract_addr2.clone());

        // Add rules for both contexts
        let signers = create_test_signers(&e);
        let policies = Map::new(&e);
        let rule1 = add_context_rule(
            &e,
            &context_type1,
            &String::from_str(&e, "rule1"),
            None,
            &signers,
            &policies,
        );
        let rule2 = add_context_rule(
            &e,
            &context_type2,
            &String::from_str(&e, "rule2"),
            None,
            &signers,
            &policies,
        );

        let context1 = get_context(contract_addr1, symbol_short!("test1"), vec![&e]);
        let context2 = get_context(contract_addr2, symbol_short!("test2"), vec![&e]);
        let auth_contexts = Vec::from_array(&e, [context1, context2]);

        // Create signatures with all required signers
        let mut all_signers = rule1.signers.clone();
        all_signers.append(&rule2.signers);
        let signatures = create_signatures(&e, &all_signers, vec![&e, rule1.id, rule2.id]);
        let payload = Bytes::from_array(&e, &[1u8; 32]);

        let result = do_check_auth(&e, &e.crypto().sha256(&payload), &signatures, &auth_contexts);

        assert!(result.is_ok());
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3003)")]
fn do_check_auth_authentication_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let verifier_addr = e.register(MockVerifierContract, ());

    e.as_contract(&address, || {
        let contract_addr = Address::generate(&e);
        let context_type = ContextRuleType::CallContract(contract_addr.clone());

        // Create rule with external signer
        let key_data = Bytes::from_array(&e, &[1, 2, 3, 4]);
        let external_signer = Signer::External(verifier_addr.clone(), key_data.clone());
        let signers = Vec::from_array(&e, [external_signer.clone()]);
        let rule = add_context_rule(
            &e,
            &context_type,
            &String::from_str(&e, "external_rule"),
            None,
            &signers,
            &Map::new(&e),
        );

        // Set verifier to return false
        e.as_contract(&verifier_addr, || {
            e.storage().persistent().set(&symbol_short!("verify"), &false);
        });

        let context = get_context(contract_addr, symbol_short!("test"), vec![&e]);
        let auth_contexts = Vec::from_array(&e, [context]);

        let mut signature_map = Map::new(&e);
        signature_map.set(external_signer, Bytes::from_array(&e, &[5, 6, 7, 8]));
        let signatures =
            AuthPayload { signers: signature_map, context_rule_ids: vec![&e, rule.id] };
        let payload = Bytes::from_array(&e, &[1u8; 32]);

        let _ = do_check_auth(&e, &e.crypto().sha256(&payload), &signatures, &auth_contexts);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3002)")]
fn do_check_auth_context_validation_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.mock_all_auths();

    e.as_contract(&address, || {
        let contract_addr = Address::generate(&e);
        let context_type = ContextRuleType::CallContract(contract_addr.clone());

        // Add rule requiring 2 signers
        let rule = add_context_rule(
            &e,
            &context_type,
            &String::from_str(&e, "strict_rule"),
            None,
            &create_test_signers(&e),
            &Map::new(&e),
        );

        let context = get_context(contract_addr, symbol_short!("test"), vec![&e]);
        let auth_contexts = Vec::from_array(&e, [context]);

        // Provide insufficient signers
        let insufficient_signers = rule.signers.slice(..1);
        let signatures = create_signatures(&e, &insufficient_signers, vec![&e, rule.id]);
        let payload = Bytes::from_array(&e, &[1u8; 32]);

        let _ = do_check_auth(&e, &e.crypto().sha256(&payload), &signatures, &auth_contexts);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3014)")]
fn do_check_auth_context_rule_ids_length_mismatch_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let contract_addr = Address::generate(&e);
        let context_type = ContextRuleType::CallContract(contract_addr.clone());

        let signers = create_test_signers(&e);
        let rule = add_context_rule(
            &e,
            &context_type,
            &String::from_str(&e, "rule"),
            None,
            &signers,
            &Map::new(&e),
        );

        let context_a = get_context(contract_addr.clone(), symbol_short!("fn_a"), vec![&e]);
        let context_b = get_context(contract_addr, symbol_short!("fn_b"), vec![&e]);
        let auth_contexts = Vec::from_array(&e, [context_a, context_b]);

        let mut signature_map = Map::new(&e);
        for signer in signers.iter() {
            signature_map.set(signer, Bytes::new(&e));
        }
        // 2 auth contexts but only 1 rule ID — must fail.
        let signatures =
            AuthPayload { signers: signature_map, context_rule_ids: vec![&e, rule.id] };

        let payload = Bytes::from_array(&e, &[1u8; 32]);
        let _ = do_check_auth(&e, &e.crypto().sha256(&payload), &signatures, &auth_contexts);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3016)")]
fn do_check_auth_unauthorized_external_signer_rejected() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let verifier_addr = e.register(MockVerifierContract, ());

    e.mock_all_auths();

    e.as_contract(&address, || {
        let contract_addr = Address::generate(&e);
        let context_type = ContextRuleType::CallContract(contract_addr.clone());

        // Create a rule with only delegated signers
        let signers = create_test_signers(&e);
        let rule = add_context_rule(
            &e,
            &context_type,
            &String::from_str(&e, "legit_rule"),
            None,
            &signers,
            &Map::new(&e),
        );

        let context = get_context(contract_addr, symbol_short!("test"), vec![&e]);
        let auth_contexts = Vec::from_array(&e, [context]);

        // Attacker appends an external signer with an attacker-controlled
        // verifier that is NOT part of any selected rule.
        let rogue_key = Bytes::from_array(&e, &[0xAA; 4]);
        let rogue_signer = Signer::External(verifier_addr.clone(), rogue_key);

        let mut all = signers.clone();
        all.push_back(rogue_signer);

        let signatures = create_signatures(&e, &all, vec![&e, rule.id]);
        let payload = Bytes::from_array(&e, &[1u8; 32]);

        let _ = do_check_auth(&e, &e.crypto().sha256(&payload), &signatures, &auth_contexts);
    });
}

#[test]
fn add_context_rule_multiple_rules() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let signers = create_test_signers(&e);
        let policies_map = create_test_policies_map(&e);

        let rule1 = add_context_rule(
            &e,
            &ContextRuleType::Default,
            &String::from_str(&e, "rule_1"),
            Some(1000),
            &signers,
            &Map::new(&e),
        );

        let rule2 = add_context_rule(
            &e,
            &ContextRuleType::Default,
            &String::from_str(&e, "rule_2"),
            None,
            &signers,
            &policies_map,
        );

        assert_eq!(rule1.id, 0);
        assert_eq!(rule1.name, String::from_str(&e, "rule_1"));
        assert_eq!(rule1.signers.len(), 2);
        assert_eq!(rule1.policies.len(), 0);
        assert_eq!(rule1.valid_until, Some(1000));

        assert_eq!(rule2.id, 1);
        assert_eq!(rule2.name, String::from_str(&e, "rule_2"));
        assert_eq!(rule2.signers.len(), 2);
        assert_eq!(rule2.policies.len(), 2);
        assert_eq!(rule2.valid_until, None);

        // Events: 2 ContextRuleAdded + 2 SignerRegistered (shared) + 2
        // PolicyRegistered = 6
        assert_eq!(e.events().all().events().len(), 6);
        assert_eq!(get_context_rules_count(&e), 2);
    });
}

#[test]
fn add_context_rule_different_context_types() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let signers = create_test_signers(&e);
        let contract_addr = Address::generate(&e);
        let wasm_hash = BytesN::from_array(&e, &[1u8; 32]);

        let call_rule = add_context_rule(
            &e,
            &ContextRuleType::CallContract(contract_addr),
            &String::from_str(&e, "call_rule"),
            None,
            &signers,
            &Map::new(&e),
        );

        let create_rule = add_context_rule(
            &e,
            &ContextRuleType::CreateContract(wasm_hash),
            &String::from_str(&e, "create_rule"),
            None,
            &signers,
            &Map::new(&e),
        );

        assert_eq!(call_rule.id, 0);
        assert_eq!(create_rule.id, 1);
        assert!(matches!(call_rule.context_type, ContextRuleType::CallContract(_)));
        assert!(matches!(create_rule.context_type, ContextRuleType::CreateContract(_)));
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3005)")]
fn add_context_rule_past_valid_until_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let signers = create_test_signers(&e);
        let contract_addr = Address::generate(&e);
        e.ledger().set_sequence_number(100);

        add_context_rule(
            &e,
            &ContextRuleType::CallContract(contract_addr),
            &String::from_str(&e, "expired_rule"),
            Some(99),
            &signers,
            &Map::new(&e),
        );
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3007)")]
fn add_context_rule_duplicate_signer_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let contract_addr = Address::generate(&e);
        let context_type = ContextRuleType::CallContract(contract_addr);
        let policies_map = create_test_policies_map(&e);

        // Create signers with duplicate
        let signer1 = Signer::Delegated(Address::generate(&e));
        let signer2 = Signer::Delegated(Address::generate(&e));
        let duplicate_signer = signer1.clone(); // Duplicate of signer1

        let mut signers = Vec::new(&e);
        signers.push_back(signer1);
        signers.push_back(signer2);
        signers.push_back(duplicate_signer); // This should cause the error

        add_context_rule(
            &e,
            &context_type,
            &String::from_str(&e, "test_rule"),
            None,
            &signers,
            &policies_map,
        );
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3015)")]
fn add_context_rule_name_too_long_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let signers = create_test_signers(&e);
        let contract_addr = Address::generate(&e);
        let too_long_name = String::from_str(&e, "name_that_is_way_too_long");

        add_context_rule(
            &e,
            &ContextRuleType::CallContract(contract_addr),
            &too_long_name,
            None,
            &signers,
            &Map::new(&e),
        );
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3013)")]
fn add_context_rule_oversized_external_key_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let verifier = e.register(MockVerifierContract, ());

    e.as_contract(&address, || {
        let oversized_key = Bytes::from_array(&e, &[0u8; 257]);
        let signer = Signer::External(verifier.clone(), oversized_key);
        let signers = Vec::from_array(&e, [signer]);

        add_context_rule(
            &e,
            &ContextRuleType::Default,
            &String::from_str(&e, "oversized_key_rule"),
            None,
            &signers,
            &Map::new(&e),
        );
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3018)")]
fn add_context_rule_self_delegated_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let signers = Vec::from_array(&e, [Signer::Delegated(address.clone())]);

        add_context_rule(
            &e,
            &ContextRuleType::Default,
            &String::from_str(&e, "self_delegated_rule"),
            None,
            &signers,
            &Map::new(&e),
        );
    });
}

#[test]
fn add_context_rule_max_size_external_key_succeeds() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let verifier = e.register(MockVerifierContract, ());

    e.as_contract(&address, || {
        let max_key = Bytes::from_slice(&e, &[0u8; 256]);
        let signer = Signer::External(verifier.clone(), max_key);
        let signers = Vec::from_array(&e, [signer]);

        let rule = add_context_rule(
            &e,
            &ContextRuleType::Default,
            &String::from_str(&e, "max_key_rule"),
            None,
            &signers,
            &Map::new(&e),
        );

        assert_eq!(rule.signers.len(), 1);
        if let Signer::External(_, key_data) = rule.signers.get(0).unwrap() {
            assert_eq!(key_data.len(), MAX_EXTERNAL_KEY_SIZE);
        }
    });
}

#[test]
fn update_context_rule_success() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    let rule = setup_test_rule(&e, &address);

    e.as_contract(&address, || {
        let future_sequence = e.ledger().sequence() + 500;
        // Update name and valid_until separately
        update_context_rule_name(&e, rule.id, &String::from_str(&e, "modified_rule"));
        update_context_rule_valid_until(&e, rule.id, Some(future_sequence));
        assert_eq!(e.events().all().events().len(), 2);

        let modified_rule = get_context_rule(&e, rule.id);

        assert_eq!(modified_rule.id, rule.id);
        assert_eq!(modified_rule.name, String::from_str(&e, "modified_rule"));
        assert_eq!(modified_rule.valid_until, Some(future_sequence));

        // Verify it was actually stored
        let rule = get_context_rule(&e, rule.id);
        assert_eq!(rule.name, String::from_str(&e, "modified_rule"));

        // Modify again new valid_until None
        update_context_rule_valid_until(&e, rule.id, None);
        let modified_rule = get_context_rule(&e, rule.id);

        assert_eq!(modified_rule.id, rule.id);
        assert_eq!(modified_rule.valid_until, None);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3015)")]
fn update_context_rule_name_too_long_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    let rule = setup_test_rule(&e, &address);

    e.as_contract(&address, || {
        update_context_rule_name(&e, rule.id, &String::from_str(&e, "name_that_is_way_too_long"));
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3000)")]
fn update_context_rule_nonexistent_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        update_context_rule_name(&e, 999, &String::from_str(&e, "nonexistent"));
        // Non-existent ID
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3005)")]
fn update_context_rule_past_valid_until_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    let rule = setup_test_rule(&e, &address);

    e.as_contract(&address, || {
        e.ledger().set_sequence_number(100);

        update_context_rule_valid_until(&e, rule.id, Some(99));
    });
}

#[test]
fn remove_context_rule_success() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    let rule = setup_test_rule(&e, &address);

    e.as_contract(&address, || {
        // Verify rule exists
        let retrieved_rule = get_context_rule(&e, rule.id);
        assert_eq!(retrieved_rule.id, rule.id);

        remove_context_rule(&e, rule.id);
        // Events: 1 ContextRuleRemoved + 2 SignerDeregistered (no policies) = 3
        assert_eq!(e.events().all().events().len(), 3);
    });

    let rule = e.as_contract(&address, || {
        let contract_addr = Address::generate(&e);

        add_context_rule(
            &e,
            &ContextRuleType::CallContract(contract_addr),
            &String::from_str(&e, "test_rule"),
            None,
            &create_test_signers(&e),
            &create_test_policies_map(&e),
        )
    });

    // `uninstall` of the first policy panics
    e.as_contract(&rule.policies.get_unchecked(0), || {
        e.storage().persistent().set(&symbol_short!("veto"), &true);
    });

    // Removal succeeds
    e.as_contract(&address, || {
        remove_context_rule(&e, rule.id);
        // Events: 1 ContextRuleRemoved + 2 SignerDeregistered + 2
        // PolicyDeregistered = 5
        assert_eq!(e.events().all().events().len(), 5);
        assert_eq!(get_context_rules_count(&e), 0);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3000)")]
fn remove_context_rule_nonexistent_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        remove_context_rule(&e, 999); // Non-existent ID
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3003)")]
fn authenticate_external_signer_verification_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let verifier_addr = e.register(MockVerifierContract, ());

    e.as_contract(&address, || {
        let key_data = Bytes::from_array(&e, &[1, 2, 3, 4]);
        let sig_data = Bytes::from_array(&e, &[5, 6, 7, 8]);
        let signer = Signer::External(verifier_addr.clone(), key_data.clone());

        // Set verifier to return false
        e.as_contract(&verifier_addr, || {
            e.storage().persistent().set(&symbol_short!("verify"), &false);
        });

        let preimage = AuthDigestPreimage {
            account: address.clone(),
            signature_payload: BytesN::from_array(&e, &[1u8; 32]),
            context_rule_ids: vec![&e, 0],
        };

        authenticate(&e, &preimage, &signer, &sig_data);
    });
}

#[test]
fn authenticate_mixed_signers_success() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let verifier_addr = e.register(MockVerifierContract, ());

    e.mock_all_auths();

    e.as_contract(&address, || {
        let native_addr = Address::generate(&e);
        let key_data = Bytes::from_array(&e, &[1u8; 32]);

        let native_signer = Signer::Delegated(native_addr);
        let external_signer = Signer::External(verifier_addr.clone(), key_data);

        // Set verifier to return true
        e.as_contract(&verifier_addr, || {
            e.storage().persistent().set(&symbol_short!("verify"), &true);
        });

        let preimage = AuthDigestPreimage {
            account: address.clone(),
            signature_payload: BytesN::from_array(&e, &[1u8; 32]),
            context_rule_ids: vec![&e, 0],
        };

        authenticate(&e, &preimage, &native_signer, &Bytes::new(&e));
        authenticate(&e, &preimage, &external_signer, &Bytes::from_array(&e, &[5, 6, 7, 8]));
    });
}

#[test]
fn authenticate_delegated_signer_authorizes_preimage() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.mock_all_auths();

    let native_addr = Address::generate(&e);
    let preimage = AuthDigestPreimage {
        account: address.clone(),
        signature_payload: BytesN::from_array(&e, &[1u8; 32]),
        context_rule_ids: vec![&e, 0],
    };

    e.as_contract(&address, || {
        authenticate(&e, &preimage, &Signer::Delegated(native_addr.clone()), &Bytes::new(&e));
    });

    let auths = e.auths();
    assert_eq!(auths.len(), 1);
    let (signer, invocation) = &auths[0];
    assert_eq!(signer, &native_addr);
    match &invocation.function {
        AuthorizedFunction::Contract((contract, _, args)) => {
            assert_eq!(contract, &address);
            assert_eq!(args, &vec![&e, preimage.into_val(&e)]);
        }
        _ => panic!("expected a contract invocation"),
    }
}

#[test]
fn get_validated_context_by_id_direct_match_success() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let contract_addr = Address::generate(&e);
        let context_type = ContextRuleType::CallContract(contract_addr.clone());

        let rule = add_context_rule(
            &e,
            &context_type,
            &String::from_str(&e, "direct_rule"),
            None,
            &create_test_signers(&e),
            &Map::new(&e),
        );

        let context = get_context(contract_addr, symbol_short!("test"), vec![&e]);
        let (validated_rule, _, authenticated_signers) =
            get_validated_context_by_id(&e, &context, &rule.signers, rule.id);

        assert_eq!(validated_rule.id, rule.id);
        assert_eq!(authenticated_signers.len(), rule.signers.len());
    });
}

#[test]
fn get_validated_context_by_id_default_rule_matches_any_context() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let contract_addr = Address::generate(&e);

        let rule = add_context_rule(
            &e,
            &ContextRuleType::Default,
            &String::from_str(&e, "default_rule"),
            None,
            &create_test_signers(&e),
            &Map::new(&e),
        );

        let context = get_context(contract_addr, symbol_short!("call"), vec![&e]);
        let (validated_rule, _, authenticated_signers) =
            get_validated_context_by_id(&e, &context, &rule.signers, rule.id);

        assert_eq!(validated_rule.id, rule.id);
        assert_eq!(authenticated_signers.len(), rule.signers.len());
    });
}

#[test]
fn get_validated_context_by_id_with_policies_success() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let contract_addr = Address::generate(&e);
        let context_type = ContextRuleType::CallContract(contract_addr.clone());

        let policies_map = create_test_policies_map(&e);
        let rule = add_context_rule(
            &e,
            &context_type,
            &String::from_str(&e, "policy_rule"),
            None,
            &Vec::new(&e),
            &policies_map,
        );

        let context = get_context(contract_addr, symbol_short!("test"), vec![&e]);
        let (validated_rule, _, _) =
            get_validated_context_by_id(&e, &context, &Vec::new(&e), rule.id);

        assert_eq!(validated_rule.id, rule.id);
    });
}

#[test]
fn get_validated_context_by_id_not_yet_expired_succeeds() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let contract_addr = Address::generate(&e);
        let context_type = ContextRuleType::CallContract(contract_addr.clone());
        e.ledger().set_sequence_number(50);

        let rule = add_context_rule(
            &e,
            &context_type,
            &String::from_str(&e, "future_expiry_rule"),
            Some(100),
            &create_test_signers(&e),
            &Map::new(&e),
        );

        // Sequence 50 < valid_until 100 → not expired, should succeed
        let context = get_context(contract_addr, symbol_short!("test"), vec![&e]);
        let (validated_rule, _, _) =
            get_validated_context_by_id(&e, &context, &rule.signers, rule.id);
        assert_eq!(validated_rule.id, rule.id);
    });
}

#[test]
fn get_validated_context_by_id_create_contract_host_fn_success() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let wasm_hash = BytesN::from_array(&e, &[7u8; 32]);
        let context_type = ContextRuleType::CreateContract(wasm_hash.clone());

        let rule = add_context_rule(
            &e,
            &context_type,
            &String::from_str(&e, "create_contract_rule"),
            None,
            &create_test_signers(&e),
            &Map::new(&e),
        );

        let context = Context::CreateContractHostFn(CreateContractHostFnContext {
            salt: BytesN::from_array(&e, &[1u8; 32]),
            executable: ContractExecutable::Wasm(wasm_hash),
        });

        let (validated_rule, _, _) =
            get_validated_context_by_id(&e, &context, &rule.signers, rule.id);
        assert_eq!(validated_rule.id, rule.id);
    });
}

#[test]
fn get_validated_context_by_id_create_contract_with_ctor_success() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let wasm_hash = BytesN::from_array(&e, &[8u8; 32]);
        let context_type = ContextRuleType::CreateContract(wasm_hash.clone());

        let rule = add_context_rule(
            &e,
            &context_type,
            &String::from_str(&e, "ctor_rule"),
            None,
            &create_test_signers(&e),
            &Map::new(&e),
        );

        let context =
            Context::CreateContractWithCtorHostFn(CreateContractWithConstructorHostFnContext {
                salt: BytesN::from_array(&e, &[2u8; 32]),
                executable: ContractExecutable::Wasm(wasm_hash),
                constructor_args: Vec::new(&e),
            });

        let (validated_rule, _, _) =
            get_validated_context_by_id(&e, &context, &rule.signers, rule.id);
        assert_eq!(validated_rule.id, rule.id);
    });
}

#[test]
fn get_validated_context_by_id_create_contract_external_ref_success() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let owner = Address::generate(&e);
        let tag = String::from_str(&e, "pool");
        let context_type = ContextRuleType::CreateContractExternalRef(owner.clone(), tag.clone());

        let rule = add_context_rule(
            &e,
            &context_type,
            &String::from_str(&e, "external_ref_rule"),
            None,
            &create_test_signers(&e),
            &Map::new(&e),
        );

        let context = Context::CreateContractHostFn(CreateContractHostFnContext {
            salt: BytesN::from_array(&e, &[3u8; 32]),
            executable: ContractExecutable::ExternalRef(ContractExecutableRef { owner, tag }),
        });

        let (validated_rule, _, _) =
            get_validated_context_by_id(&e, &context, &rule.signers, rule.id);
        assert_eq!(validated_rule.id, rule.id);
    });
}

#[test]
fn get_validated_context_by_id_create_contract_external_ref_with_ctor_success() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let owner = Address::generate(&e);
        let tag = String::from_str(&e, "pool");
        let context_type = ContextRuleType::CreateContractExternalRef(owner.clone(), tag.clone());

        let rule = add_context_rule(
            &e,
            &context_type,
            &String::from_str(&e, "ext_ref_ctor_rule"),
            None,
            &create_test_signers(&e),
            &Map::new(&e),
        );

        let context =
            Context::CreateContractWithCtorHostFn(CreateContractWithConstructorHostFnContext {
                salt: BytesN::from_array(&e, &[4u8; 32]),
                executable: ContractExecutable::ExternalRef(ContractExecutableRef { owner, tag }),
                constructor_args: Vec::new(&e),
            });

        let (validated_rule, _, _) =
            get_validated_context_by_id(&e, &context, &rule.signers, rule.id);
        assert_eq!(validated_rule.id, rule.id);
    });
}

#[test]
fn get_validated_context_by_id_default_rule_matches_external_ref() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let rule = add_context_rule(
            &e,
            &ContextRuleType::Default,
            &String::from_str(&e, "default_rule"),
            None,
            &create_test_signers(&e),
            &Map::new(&e),
        );

        let context = Context::CreateContractHostFn(CreateContractHostFnContext {
            salt: BytesN::from_array(&e, &[5u8; 32]),
            executable: ContractExecutable::ExternalRef(ContractExecutableRef {
                owner: Address::generate(&e),
                tag: String::from_str(&e, "pool"),
            }),
        });

        let (validated_rule, _, _) =
            get_validated_context_by_id(&e, &context, &rule.signers, rule.id);
        assert_eq!(validated_rule.id, rule.id);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3002)")]
fn get_validated_context_by_id_wasm_rule_rejects_external_ref() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let rule = add_context_rule(
            &e,
            &ContextRuleType::CreateContract(BytesN::from_array(&e, &[9u8; 32])),
            &String::from_str(&e, "wasm_rule"),
            None,
            &create_test_signers(&e),
            &Map::new(&e),
        );

        let context = Context::CreateContractHostFn(CreateContractHostFnContext {
            salt: BytesN::from_array(&e, &[6u8; 32]),
            executable: ContractExecutable::ExternalRef(ContractExecutableRef {
                owner: Address::generate(&e),
                tag: String::from_str(&e, "pool"),
            }),
        });

        get_validated_context_by_id(&e, &context, &rule.signers, rule.id);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3002)")]
fn get_validated_context_by_id_external_ref_rule_rejects_other_tag() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let owner = Address::generate(&e);
        let rule = add_context_rule(
            &e,
            &ContextRuleType::CreateContractExternalRef(
                owner.clone(),
                String::from_str(&e, "pool"),
            ),
            &String::from_str(&e, "external_ref_rule"),
            None,
            &create_test_signers(&e),
            &Map::new(&e),
        );

        let context = Context::CreateContractHostFn(CreateContractHostFnContext {
            salt: BytesN::from_array(&e, &[7u8; 32]),
            executable: ContractExecutable::ExternalRef(ContractExecutableRef {
                owner,
                tag: String::from_str(&e, "vault"),
            }),
        });

        get_validated_context_by_id(&e, &context, &rule.signers, rule.id);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3000)")]
fn get_validated_context_by_id_nonexistent_rule_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let contract_addr = Address::generate(&e);
        let context = get_context(contract_addr, symbol_short!("test"), vec![&e]);

        get_validated_context_by_id(&e, &context, &Vec::new(&e), 999u32);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3002)")]
fn get_validated_context_by_id_expired_rule_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let contract_addr = Address::generate(&e);
        let context_type = ContextRuleType::CallContract(contract_addr.clone());

        let rule = add_context_rule(
            &e,
            &context_type,
            &String::from_str(&e, "expiring_rule"),
            Some(50),
            &create_test_signers(&e),
            &Map::new(&e),
        );

        e.ledger().set_sequence_number(100);

        let context = get_context(contract_addr, symbol_short!("test"), vec![&e]);
        get_validated_context_by_id(&e, &context, &rule.signers, rule.id);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3002)")]
fn get_validated_context_by_id_wrong_context_type_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let contract_a = Address::generate(&e);
        let contract_b = Address::generate(&e);

        let rule = add_context_rule(
            &e,
            &ContextRuleType::CallContract(contract_a),
            &String::from_str(&e, "contract_a_rule"),
            None,
            &create_test_signers(&e),
            &Map::new(&e),
        );

        let context = get_context(contract_b, symbol_short!("test"), vec![&e]);
        get_validated_context_by_id(&e, &context, &rule.signers, rule.id);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3002)")]
fn get_validated_context_by_id_insufficient_signers_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let contract_addr = Address::generate(&e);
        let context_type = ContextRuleType::CallContract(contract_addr.clone());

        let rule = add_context_rule(
            &e,
            &context_type,
            &String::from_str(&e, "two_signer_rule"),
            None,
            &create_test_signers(&e),
            &Map::new(&e),
        );

        let context = get_context(contract_addr, symbol_short!("test"), vec![&e]);
        let only_one = rule.signers.slice(..1);
        get_validated_context_by_id(&e, &context, &only_one, rule.id);
    });
}

// ################## CANONICAL DUPLICATE DETECTION TESTS ##################

/// Mock verifier that canonicalizes keys by returning only the first 32
/// bytes. This simulates a verifier (like WebAuthn) where key_data contains
/// both a cryptographic key and additional metadata (like a credential ID).
#[contract]
struct MockCanonicalizingVerifier;

#[contractimpl]
impl MockCanonicalizingVerifier {
    pub fn verify(e: &Env, _hash: Bytes, _key_data: Val, _sig_data: Val) -> bool {
        e.storage().persistent().get(&symbol_short!("verify")).unwrap_or(true)
    }

    pub fn canonicalize_key(e: &Env, key_data: Val) -> Bytes {
        let key = Bytes::try_from_val(e, &key_data).unwrap();
        key.slice(0..32)
    }

    pub fn batch_canonicalize_key(e: &Env, key_data: Vec<Val>) -> Vec<Bytes> {
        Vec::from_iter(
            e,
            key_data.iter().map(|key| Bytes::try_from_val(e, &key).unwrap().slice(0..32)),
        )
    }
}

// ################## VALIDATE NO CANONICAL DUPLICATES TESTS ##################

#[test]
fn validate_no_canonical_duplicates_no_duplicates() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let verifier = e.register(MockCanonicalizingVerifier, ());

        let mut key1 = Bytes::from_array(&e, &[1u8; 32]);
        key1.extend_from_array(&[0xAA; 8]);
        let mut key2 = Bytes::from_array(&e, &[2u8; 32]);
        key2.extend_from_array(&[0xBB; 8]);

        let signers = Vec::from_array(
            &e,
            [Signer::External(verifier.clone(), key1), Signer::External(verifier.clone(), key2)],
        );

        validate_no_canonical_duplicates(&e, &signers);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3007)")]
fn validate_no_canonical_duplicates_same_canonical_keys() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let verifier = e.register(MockCanonicalizingVerifier, ());

        // Same first 32 bytes → same canonical form.
        let mut key1 = Bytes::from_array(&e, &[1u8; 32]);
        key1.extend_from_array(&[0xAA; 8]);
        let mut key2 = Bytes::from_array(&e, &[1u8; 32]);
        key2.extend_from_array(&[0xBB; 8]);

        let signers = Vec::from_array(
            &e,
            [Signer::External(verifier.clone(), key1), Signer::External(verifier.clone(), key2)],
        );

        validate_no_canonical_duplicates(&e, &signers);
    });
}

#[test]
fn validate_no_canonical_duplicates_different_verifiers_same_key() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let verifier1 = e.register(MockCanonicalizingVerifier, ());
        let verifier2 = e.register(MockCanonicalizingVerifier, ());

        let mut key = Bytes::from_array(&e, &[1u8; 32]);
        key.extend_from_array(&[0xAA; 8]);

        // Same canonical key but different verifiers → not duplicates.
        let signers = Vec::from_array(
            &e,
            [Signer::External(verifier1, key.clone()), Signer::External(verifier2, key)],
        );

        validate_no_canonical_duplicates(&e, &signers);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3007)")]
fn validate_no_canonical_duplicates_delegated_duplicates() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let delegated = Address::generate(&e);
        let signers = Vec::from_array(
            &e,
            [Signer::Delegated(delegated.clone()), Signer::Delegated(delegated)],
        );

        validate_no_canonical_duplicates(&e, &signers);
    });
}

// ################## RULE-SELECTION DOWNGRADE TESTS ##################

#[contract]
struct HashCheckingVerifier;

#[contractimpl]
impl HashCheckingVerifier {
    pub fn verify(e: &Env, hash: Bytes, _key_data: Val, _sig_data: Val) -> bool {
        let expected: Bytes = e.storage().persistent().get(&symbol_short!("exp_hash")).unwrap();
        hash == expected
    }

    pub fn canonicalize_key(e: &Env, key_data: Val) -> Bytes {
        Bytes::try_from_val(e, &key_data).unwrap()
    }

    pub fn batch_canonicalize_key(e: &Env, key_data: Vec<Val>) -> Vec<Bytes> {
        Vec::from_iter(e, key_data.iter().map(|key| Bytes::try_from_val(e, &key).unwrap()))
    }
}

#[test]
#[should_panic(expected = "Error(Contract, #3003)")]
fn do_check_auth_rule_selection_downgrade_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let verifier_addr = e.register(HashCheckingVerifier, ());

    e.as_contract(&address, || {
        let contract_addr = Address::generate(&e);
        let context_type = ContextRuleType::CallContract(contract_addr.clone());

        let key_data = Bytes::from_array(&e, &[1, 2, 3, 4]);
        let external_signer = Signer::External(verifier_addr.clone(), key_data.clone());

        // Create a strict rule (id 0) with our external signer
        let strict_rule = add_context_rule(
            &e,
            &context_type,
            &String::from_str(&e, "strict_rule"),
            None,
            &Vec::from_array(&e, [external_signer.clone()]),
            &create_test_policies_map(&e),
        );

        // Create a weak rule (id 1) with the same signer but no policies
        let weak_rule = add_context_rule(
            &e,
            &context_type,
            &String::from_str(&e, "weak_rule"),
            None,
            &Vec::from_array(&e, [external_signer.clone()]),
            &Map::new(&e),
        );

        let payload = Bytes::from_array(&e, &[1u8; 32]);
        let signature_payload = e.crypto().sha256(&payload);

        // Signer signs expecting the STRICT rule (id 0).
        let intended_digest = AuthDigestPreimage {
            account: address.clone(),
            signature_payload: signature_payload.to_bytes(),
            context_rule_ids: vec![&e, strict_rule.id],
        }
        .digest(&e);

        // Store the expected hash in the verifier so it accepts this digest
        e.as_contract(&verifier_addr, || {
            e.storage().persistent().set(&symbol_short!("exp_hash"), &intended_digest.to_bytes());
        });

        // Attacker swaps context_rule_ids to the WEAK rule after signatures
        // were collected for the STRICT rule.
        let context = get_context(contract_addr, symbol_short!("test"), vec![&e]);
        let auth_contexts = Vec::from_array(&e, [context]);

        let mut signature_map = Map::new(&e);
        signature_map.set(external_signer, Bytes::from_array(&e, &[5, 6, 7, 8]));
        let tampered_signatures =
            AuthPayload { signers: signature_map, context_rule_ids: vec![&e, weak_rule.id] };

        // This must fail: the digest computed inside do_check_auth will use
        // weak_rule.id, which differs from the digest the signer signed.
        let _ = do_check_auth(&e, &signature_payload, &tampered_signatures, &auth_contexts);
    });
}

#[test]
fn do_check_auth_rule_selection_matching_succeeds() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let verifier_addr = e.register(HashCheckingVerifier, ());

    e.as_contract(&address, || {
        let contract_addr = Address::generate(&e);
        let context_type = ContextRuleType::CallContract(contract_addr.clone());

        let key_data = Bytes::from_array(&e, &[1, 2, 3, 4]);
        let external_signer = Signer::External(verifier_addr.clone(), key_data.clone());

        // Create a rule with our external signer (no policies for simplicity)
        let rule = add_context_rule(
            &e,
            &context_type,
            &String::from_str(&e, "target_rule"),
            None,
            &Vec::from_array(&e, [external_signer.clone()]),
            &Map::new(&e),
        );

        let payload = Bytes::from_array(&e, &[1u8; 32]);
        let signature_payload = e.crypto().sha256(&payload);

        // Signer signs with the correct rule id.
        let rule_ids = vec![&e, rule.id];
        let expected_digest = AuthDigestPreimage {
            account: address.clone(),
            signature_payload: signature_payload.to_bytes(),
            context_rule_ids: rule_ids.clone(),
        }
        .digest(&e);

        e.as_contract(&verifier_addr, || {
            e.storage().persistent().set(&symbol_short!("exp_hash"), &expected_digest.to_bytes());
        });

        let context = get_context(contract_addr, symbol_short!("test"), vec![&e]);
        let auth_contexts = Vec::from_array(&e, [context]);

        let mut signature_map = Map::new(&e);
        signature_map.set(external_signer, Bytes::from_array(&e, &[5, 6, 7, 8]));
        let signatures = AuthPayload { signers: signature_map, context_rule_ids: rule_ids };

        // This must succeed: rule_ids match what was signed.
        let result = do_check_auth(&e, &signature_payload, &signatures, &auth_contexts);
        assert!(result.is_ok());
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3003)")]
fn do_check_auth_digest_bound_to_other_account_fails() {
    let e = Env::default();
    let account_a = e.register(MockContract, ());
    let account_b = e.register(MockContract, ());
    let verifier_addr = e.register(HashCheckingVerifier, ());

    let contract_addr = Address::generate(&e);
    let context_type = ContextRuleType::CallContract(contract_addr.clone());
    let external_signer =
        Signer::External(verifier_addr.clone(), Bytes::from_array(&e, &[1, 2, 3, 4]));

    // Both accounts hold the same signer under the same rule id.
    for account in [&account_a, &account_b] {
        let rule = e.as_contract(account, || {
            add_context_rule(
                &e,
                &context_type,
                &String::from_str(&e, "rule"),
                None,
                &Vec::from_array(&e, [external_signer.clone()]),
                &Map::new(&e),
            )
        });
        assert_eq!(rule.id, 0);
    }

    let signature_payload = e.crypto().sha256(&Bytes::from_array(&e, &[1u8; 32]));
    let rule_ids = vec![&e, 0u32];

    // The signer signed a digest bound to account A.
    let digest_for_a = AuthDigestPreimage {
        account: account_a.clone(),
        signature_payload: signature_payload.to_bytes(),
        context_rule_ids: rule_ids.clone(),
    }
    .digest(&e);
    e.as_contract(&verifier_addr, || {
        e.storage().persistent().set(&symbol_short!("exp_hash"), &digest_for_a.to_bytes());
    });

    let context = get_context(contract_addr, symbol_short!("test"), vec![&e]);
    let auth_contexts = Vec::from_array(&e, [context]);
    let mut signature_map = Map::new(&e);
    signature_map.set(external_signer, Bytes::from_array(&e, &[5, 6, 7, 8]));
    let signatures = AuthPayload { signers: signature_map, context_rule_ids: rule_ids };

    // Account B must reject it.
    e.as_contract(&account_b, || {
        let _ = do_check_auth(&e, &signature_payload, &signatures, &auth_contexts);
    });
}

/// Authorizes a call on `root_contract` under `root_rule` with a declared
/// sub-invocation on `sub_contract` under `sub_rule`, signed by `signers`.
fn check_root_and_sub_context(
    e: &Env,
    root_contract: &Address,
    root_rule: &ContextRule,
    sub_contract: &Address,
    sub_rule: &ContextRule,
    signers: &Vec<Signer>,
) -> Result<(), SmartAccountError> {
    let auth_contexts = Vec::from_array(
        e,
        [
            get_context(root_contract.clone(), symbol_short!("root"), vec![e]),
            get_context(sub_contract.clone(), symbol_short!("sub"), vec![e]),
        ],
    );
    let signatures = create_signatures(e, signers, vec![e, root_rule.id, sub_rule.id]);
    let payload = e.crypto().sha256(&Bytes::from_array(e, &[1u8; 32]));
    do_check_auth(e, &payload, &signatures, &auth_contexts)
}

#[test]
#[should_panic(expected = "Error(Contract, #3002)")]
fn do_check_auth_sub_context_without_signers_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    e.mock_all_auths();

    e.as_contract(&address, || {
        let root_contract = Address::generate(&e);
        let sub_contract = Address::generate(&e);
        let signers = create_test_signers(&e);
        let root_rule = add_context_rule(
            &e,
            &ContextRuleType::CallContract(root_contract.clone()),
            &String::from_str(&e, "signed"),
            None,
            &signers,
            &Map::new(&e),
        );
        let sub_rule = add_context_rule(
            &e,
            &ContextRuleType::CallContract(sub_contract.clone()),
            &String::from_str(&e, "open"),
            None,
            &Vec::new(&e),
            &create_test_policies_map(&e),
        );

        let _ = check_root_and_sub_context(
            &e,
            &root_contract,
            &root_rule,
            &sub_contract,
            &sub_rule,
            &signers,
        );
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3002)")]
fn do_check_auth_sub_context_without_matched_signer_fails() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    e.mock_all_auths();

    e.as_contract(&address, || {
        let root_contract = Address::generate(&e);
        let sub_contract = Address::generate(&e);
        let signers = create_test_signers(&e);
        let root_rule = add_context_rule(
            &e,
            &ContextRuleType::CallContract(root_contract.clone()),
            &String::from_str(&e, "signed"),
            None,
            &signers,
            &Map::new(&e),
        );
        // The policies accept any signer set, but none of the rule's signers
        // is in the payload.
        let sub_rule = add_context_rule(
            &e,
            &ContextRuleType::CallContract(sub_contract.clone()),
            &String::from_str(&e, "session"),
            None,
            &create_test_signers(&e),
            &create_test_policies_map(&e),
        );

        let _ = check_root_and_sub_context(
            &e,
            &root_contract,
            &root_rule,
            &sub_contract,
            &sub_rule,
            &signers,
        );
    });
}

#[test]
fn do_check_auth_root_context_without_signers_succeeds() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    e.mock_all_auths();

    e.as_contract(&address, || {
        let root_contract = Address::generate(&e);
        let sub_contract = Address::generate(&e);
        let signers = create_test_signers(&e);
        let root_rule = add_context_rule(
            &e,
            &ContextRuleType::CallContract(root_contract.clone()),
            &String::from_str(&e, "open"),
            None,
            &Vec::new(&e),
            &create_test_policies_map(&e),
        );
        let sub_rule = add_context_rule(
            &e,
            &ContextRuleType::CallContract(sub_contract.clone()),
            &String::from_str(&e, "signed"),
            None,
            &signers,
            &Map::new(&e),
        );

        let result = check_root_and_sub_context(
            &e,
            &root_contract,
            &root_rule,
            &sub_contract,
            &sub_rule,
            &signers,
        );
        assert!(result.is_ok());
    });
}

// ################## MATH OVERFLOW TESTS ##################

#[test]
#[should_panic(expected = "Error(Contract, #3012)")]
fn add_context_rule_next_id_overflow_fails() {
    // When NextId == u32::MAX, incrementing it after storing a new rule
    // must panic with MathOverflow rather than wrapping.
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        e.storage().instance().set(&SmartAccountStorageKey::NextId, &u32::MAX);

        add_context_rule(
            &e,
            &ContextRuleType::Default,
            &String::from_str(&e, "overflow"),
            None,
            &Vec::from_array(&e, [Signer::Delegated(Address::generate(&e))]),
            &Map::new(&e),
        );
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3012)")]
fn add_context_rule_next_signer_id_overflow_fails() {
    // When NextSignerId == u32::MAX, registering a new signer must panic
    // with MathOverflow rather than wrapping.
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        e.storage().instance().set(&SmartAccountStorageKey::NextSignerId, &u32::MAX);

        add_context_rule(
            &e,
            &ContextRuleType::Default,
            &String::from_str(&e, "overflow"),
            None,
            &Vec::from_array(&e, [Signer::Delegated(Address::generate(&e))]),
            &Map::new(&e),
        );
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3012)")]
fn add_context_rule_next_policy_id_overflow_fails() {
    // When NextPolicyId == u32::MAX, registering a new policy must panic
    // with MathOverflow rather than wrapping.
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        e.storage().instance().set(&SmartAccountStorageKey::NextPolicyId, &u32::MAX);

        let policy = e.register(MockPolicyContract, ());
        let mut policies = Map::new(&e);
        policies.set(policy, Val::from_void().into());

        add_context_rule(
            &e,
            &ContextRuleType::Default,
            &String::from_str(&e, "overflow"),
            None,
            &Vec::new(&e),
            &policies,
        );
    });
}
