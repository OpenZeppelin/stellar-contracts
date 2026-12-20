extern crate std;

use core::cell::Cell;

use soroban_sdk::{
    auth::Context,
    contract, contractevent, contractimpl, map, panic_with_error, symbol_short,
    testutils::{Address as _, Events, Ledger, MuxedAddress as _},
    token::{StellarAssetClient, TokenClient},
    vec,
    xdr::{
        InvokeContractArgs, ScVal, SorobanAddressCredentials, SorobanAuthorizationEntry,
        SorobanAuthorizedFunction, SorobanAuthorizedInvocation, SorobanCredentials, VecM,
    },
    Address, Bytes, BytesN, Env, Event, IntoVal, Map, MuxedAddress, String, Symbol, TryFromVal,
    Val, Vec,
};
use stellar_accounts::{
    policies::{
        recipient_guard::{
            self, RecipientGuardAccountParams, RecipientGuardEnforced, MAX_RECIPIENTS,
        },
        simple_threshold::SimpleThresholdAccountParams,
        social_recovery::{
            self, hash_signers, RecoveryAttempt, RecoveryAuthorized, SocialRecoveryAccountParams,
            RECOVERED_RULE_NAME,
        },
        spending_limit::{self, SpendingLimitAccountParams},
        EnforcedContext, Policy,
    },
    smart_account::{
        AuthPayload, ContextRule, ContextRuleAdded, ContextRuleType, Signer, SignerRegistered,
        MAX_EXTERNAL_KEY_SIZE, MAX_SIGNERS,
    },
};
use stellar_test_utils::assert_events_and_return_within;

use crate::contract::{MultisigContract, MultisigContractClient};

#[contract]
struct MockPolicyContract;

#[contractimpl]
impl Policy for MockPolicyContract {
    type AccountParams = Val;

    fn enforce(
        _e: &Env,
        _context: soroban_sdk::auth::Context,
        _authenticated_signers: Vec<Signer>,
        _rule: ContextRule,
        _smart_account: Address,
    ) {
    }

    fn install(
        _e: &Env,
        _install_params: Self::AccountParams,
        _rule: ContextRule,
        _smart_account: Address,
    ) {
    }

    fn uninstall(_e: &Env, _rule: ContextRule, _smart_account: Address) {}
}

#[contract]
struct MockVerifierContract;

#[contractimpl]
impl MockVerifierContract {
    pub fn verify(_e: &Env, _hash: Bytes, _key_data: Val, _sig_data: Val) -> bool {
        true
    }

    pub fn canonicalize_key(e: &Env, key_data: Val) -> Bytes {
        Bytes::try_from_val(e, &key_data).unwrap()
    }

    pub fn batch_canonicalize_key(e: &Env, key_data: Vec<Val>) -> Vec<Bytes> {
        if e.storage().instance().has(&symbol_short!("failing")) {
            panic_with_error!(e, soroban_sdk::Error::from_contract_error(VERIFIER_FAILURE))
        }
        Vec::from_iter(e, key_data.iter().map(|key| Bytes::try_from_val(e, &key).unwrap()))
    }

    pub fn set_failing(e: &Env, failing: bool) {
        if failing {
            e.storage().instance().set(&symbol_short!("failing"), &());
        } else {
            e.storage().instance().remove(&symbol_short!("failing"));
        }
    }
}

/// The error a failing [`MockVerifierContract`] panics with.
const VERIFIER_FAILURE: u32 = 99;

#[test]
fn create_account() {
    let e = Env::default();
    let verifier = e.register(MockVerifierContract, ());
    let policy = e.register(MockPolicyContract, ());
    let signers = vec![
        &e,
        Signer::External(
            verifier.clone(),
            Bytes::from_array(
                &e,
                b"4cb5abf6ad79fbf5abbccafcc269d85cd2651ed4b885b5869f241aedf0a5ba29",
            ),
        ),
        Signer::External(
            verifier.clone(),
            Bytes::from_array(
                &e,
                b"3b6a27bcceb6a42d62a3a8d02a6f0d73653215771de243a63ac048a18b59da29",
            ),
        ),
    ];
    let policies = map![&e, (policy, SimpleThresholdAccountParams { threshold: 2 })];
    e.register(MultisigContract, (String::from_str(&e, "multisig"), signers, policies));
}

#[test]
fn batch_add_signer_adds_all_signers() {
    let e = Env::default();
    e.mock_all_auths();

    let verifier = e.register(MockVerifierContract, ());
    let initial_signer = Signer::External(
        verifier.clone(),
        Bytes::from_array(&e, b"4cb5abf6ad79fbf5abbccafcc269d85cd2651ed4b885b5869f241aedf0a5ba29"),
    );
    let account = e.register(
        MultisigContract,
        (
            String::from_str(&e, "multisig"),
            vec![&e, initial_signer.clone()],
            soroban_sdk::Map::<Address, Val>::new(&e),
        ),
    );

    let new_signer_1 = Signer::External(
        verifier.clone(),
        Bytes::from_array(&e, b"3b6a27bcceb6a42d62a3a8d02a6f0d73653215771de243a63ac048a18b59da29"),
    );
    let new_signer_2 = Signer::External(
        verifier.clone(),
        Bytes::from_array(&e, b"1111111111111111111111111111111111111111111111111111111111111111"),
    );

    let client = crate::contract::MultisigContractClient::new(&e, &account);
    client.batch_add_signer(&0, &vec![&e, new_signer_1.clone(), new_signer_2.clone()]);

    let rule = client.get_context_rule(&0);
    assert_eq!(rule.signers.len(), 3);
    assert!(rule.signers.contains(&initial_signer));
    assert!(rule.signers.contains(&new_signer_1));
    assert!(rule.signers.contains(&new_signer_2));
}

// ################## SOCIAL RECOVERY ##################
//
// The recovery, threshold and spending-limit policies are inline wrappers with
// the same dispatch as their example contracts, which are `cdylib`-only and
// cannot be linked here. The account is the unmodified `MultisigContract`, and
// completions go through its real `__check_auth`.

#[contract]
struct RecoveryPolicyContract;

#[contractimpl]
impl Policy for RecoveryPolicyContract {
    type AccountParams = SocialRecoveryAccountParams;

    fn enforce(
        e: &Env,
        context: Context,
        authenticated_signers: Vec<Signer>,
        context_rule: ContextRule,
        smart_account: Address,
    ) {
        social_recovery::enforce(e, &context, &authenticated_signers, &context_rule, &smart_account)
    }

    fn install(
        e: &Env,
        install_params: Self::AccountParams,
        context_rule: ContextRule,
        smart_account: Address,
    ) {
        social_recovery::install(e, &install_params, &context_rule, &smart_account)
    }

    fn uninstall(e: &Env, context_rule: ContextRule, smart_account: Address) {
        social_recovery::uninstall(e, &context_rule, &smart_account)
    }
}

#[contractimpl]
impl RecoveryPolicyContract {
    pub fn approve(
        e: &Env,
        guardian: Address,
        epoch: u32,
        signers: Vec<Signer>,
        context_rule_id: u32,
        smart_account: Address,
    ) {
        social_recovery::approve(e, &guardian, epoch, &signers, context_rule_id, &smart_account)
    }

    pub fn cancel(e: &Env, context_rule_id: u32, smart_account: Address) {
        social_recovery::cancel(e, context_rule_id, &smart_account)
    }

    pub fn set_config(
        e: &Env,
        params: SocialRecoveryAccountParams,
        context_rule_id: u32,
        smart_account: Address,
    ) {
        social_recovery::set_config(e, &params, context_rule_id, &smart_account)
    }

    pub fn get_epoch(e: &Env, context_rule_id: u32, smart_account: Address) -> u32 {
        social_recovery::get_epoch(e, context_rule_id, &smart_account)
    }

    pub fn get_attempt(
        e: &Env,
        epoch: u32,
        signers_hash: BytesN<32>,
        context_rule_id: u32,
        smart_account: Address,
    ) -> Option<RecoveryAttempt> {
        social_recovery::get_attempt(e, epoch, &signers_hash, context_rule_id, &smart_account)
    }
}

#[contract]
struct SpendingLimitPolicyContract;

#[contractimpl]
impl Policy for SpendingLimitPolicyContract {
    type AccountParams = SpendingLimitAccountParams;

    fn enforce(
        e: &Env,
        context: Context,
        authenticated_signers: Vec<Signer>,
        context_rule: ContextRule,
        smart_account: Address,
    ) {
        spending_limit::enforce(e, &context, &authenticated_signers, &context_rule, &smart_account)
    }

    fn install(
        e: &Env,
        install_params: Self::AccountParams,
        context_rule: ContextRule,
        smart_account: Address,
    ) {
        spending_limit::install(e, &install_params, &context_rule, &smart_account)
    }

    fn uninstall(e: &Env, context_rule: ContextRule, smart_account: Address) {
        spending_limit::uninstall(e, &context_rule, &smart_account)
    }
}

#[contract]
struct RouterContract;

#[contractimpl]
impl RouterContract {
    /// Submits a completion and catches its failure.
    pub fn try_recover(e: &Env, account: Address, signers: Vec<Signer>) -> Option<ContextRule> {
        MultisigContractClient::new(e, &account)
            .try_add_context_rule(
                &ContextRuleType::Default,
                &String::from_str(e, RECOVERED_RULE_NAME),
                &None,
                &signers,
                &Map::new(e),
            )
            .ok()
            .and_then(Result::ok)
    }
}

const START: u32 = 1_000_000;
const DELAY: u32 = 17_280;
const EXPIRY: u32 = 120_960;
const EXECUTABLE_AFTER: u32 = START + DELAY;

fn to_scval<T: IntoVal<Env, Val>>(e: &Env, value: T) -> ScVal {
    ScVal::try_from_val(e, &value.into_val(e)).unwrap()
}

fn contract_fn(contract: &Address, name: &str, args: &[ScVal]) -> SorobanAuthorizedInvocation {
    SorobanAuthorizedInvocation {
        function: SorobanAuthorizedFunction::ContractFn(InvokeContractArgs {
            contract_address: contract.into(),
            function_name: name.try_into().unwrap(),
            args: args.to_vec().try_into().unwrap(),
        }),
        sub_invocations: VecM::default(),
    }
}

struct Recovery {
    e: Env,
    account: Address,
    client: MultisigContractClient<'static>,
    policy: Address,
    policy_client: RecoveryPolicyContractClient<'static>,
    verifier: Address,
    owner: Signer,
    bob: Address,
    carol: Address,
    dave: Address,
    rule_id: Cell<u32>,
    nonce: Cell<i64>,
}

impl Recovery {
    /// An account with an owner rule (ID 0) and no recovery rule.
    fn bare() -> Self {
        let e = Env::default();
        e.mock_all_auths();
        e.ledger().with_mut(|li| {
            li.sequence_number = START;
            li.min_persistent_entry_ttl = 1_000_000;
        });
        let verifier = e.register(MockVerifierContract, ());
        let owner = Signer::External(verifier.clone(), Bytes::from_array(&e, &[1; 32]));
        let account = e.register(
            MultisigContract,
            (String::from_str(&e, "owner"), vec![&e, owner.clone()], Map::<Address, Val>::new(&e)),
        );
        let policy = e.register(RecoveryPolicyContract, ());
        Recovery {
            client: MultisigContractClient::new(&e, &account),
            policy_client: RecoveryPolicyContractClient::new(&e, &policy),
            bob: Address::generate(&e),
            carol: Address::generate(&e),
            dave: Address::generate(&e),
            rule_id: Cell::new(u32::MAX),
            nonce: Cell::new(0),
            e,
            account,
            policy,
            verifier,
            owner,
        }
    }

    /// An account with an owner rule and a recovery rule.
    fn new() -> Self {
        let r = Self::bare();
        r.add_recovery_rule(&r.params(), None);
        r
    }

    fn params(&self) -> SocialRecoveryAccountParams {
        SocialRecoveryAccountParams {
            guardians: vec![&self.e, self.bob.clone(), self.carol.clone(), self.dave.clone()],
            threshold: 2,
            delay_ledgers: DELAY,
            expiry_ledgers: EXPIRY,
        }
    }

    fn recovered_name(&self) -> String {
        String::from_str(&self.e, RECOVERED_RULE_NAME)
    }

    fn add_recovery_rule(
        &self,
        params: &SocialRecoveryAccountParams,
        extra_policy: Option<(Address, Val)>,
    ) -> u32 {
        self.e.mock_all_auths();
        let mut policies = map![&self.e, (self.policy.clone(), params.into_val(&self.e))];
        if let Some((policy, install_param)) = extra_policy {
            policies.set(policy, install_param);
        }
        let rule = self.client.add_context_rule(
            &ContextRuleType::CallContract(self.account.clone()),
            &String::from_str(&self.e, "recovery"),
            &None,
            &Vec::new(&self.e),
            &policies,
        );
        self.rule_id.set(rule.id);
        rule.id
    }

    fn signers(&self, keys: &[u8]) -> Vec<Signer> {
        Vec::from_iter(
            &self.e,
            keys.iter().map(|key| {
                Signer::External(self.verifier.clone(), Bytes::from_array(&self.e, &[*key; 32]))
            }),
        )
    }

    fn at(&self, ledger: u32) {
        self.e.ledger().set_sequence_number(ledger);
    }

    fn epoch(&self) -> u32 {
        self.policy_client.get_epoch(&self.rule_id.get(), &self.account)
    }

    fn attempt(&self, epoch: u32, signers: &Vec<Signer>) -> Option<RecoveryAttempt> {
        let hash = hash_signers(&self.e, signers);
        self.policy_client.get_attempt(&epoch, &hash, &self.rule_id.get(), &self.account)
    }

    fn approve(&self, guardian: &Address, signers: &Vec<Signer>) {
        self.e.mock_all_auths();
        let epoch = self.epoch();
        self.policy_client.approve(guardian, &epoch, signers, &self.rule_id.get(), &self.account);
    }

    /// Bob and Carol approve `signers` at START, so the attempt is executable
    /// from EXECUTABLE_AFTER.
    fn reach_quorum(&self, signers: &Vec<Signer>) {
        self.at(START);
        self.approve(&self.bob, signers);
        self.approve(&self.carol, signers);
    }

    /// Returns an authorization entry for `address` whose `AuthPayload` holds
    /// `signatures` and selects `context_rule_ids`.
    fn account_entry(
        &self,
        address: &Address,
        signatures: Map<Signer, Bytes>,
        context_rule_ids: Vec<u32>,
        root_invocation: SorobanAuthorizedInvocation,
    ) -> SorobanAuthorizationEntry {
        let nonce = self.nonce.get() + 1;
        self.nonce.set(nonce);
        let payload = AuthPayload { signers: signatures, context_rule_ids };
        SorobanAuthorizationEntry {
            credentials: SorobanCredentials::Address(SorobanAddressCredentials {
                address: address.into(),
                nonce,
                signature_expiration_ledger: self.e.ledger().sequence() + 100,
                signature: to_scval(&self.e, payload),
            }),
            root_invocation,
        }
    }

    /// Authorizes a completion with no signatures through the recovery rule.
    fn authorize_completion(&self, signers: &Vec<Signer>) {
        self.authorize_completion_with(signers, &Map::new(&self.e));
    }

    /// Authorizes a completion that also passes `policies`, with no signatures
    /// through the recovery rule.
    fn authorize_completion_with(&self, signers: &Vec<Signer>, policies: &Map<Address, Val>) {
        let invocation = contract_fn(
            &self.account,
            "add_context_rule",
            &[
                to_scval(&self.e, ContextRuleType::Default),
                to_scval(&self.e, self.recovered_name()),
                to_scval(&self.e, None::<u32>),
                to_scval(&self.e, signers.clone()),
                to_scval(&self.e, policies.clone()),
            ],
        );
        let rule_ids = vec![&self.e, self.rule_id.get()];
        let entry = self.account_entry(&self.account, Map::new(&self.e), rule_ids, invocation);
        self.e.set_auths(&[entry]);
    }

    fn complete(&self, signers: &Vec<Signer>) -> ContextRule {
        self.authorize_completion(signers);
        self.client.add_context_rule(
            &ContextRuleType::Default,
            &self.recovered_name(),
            &None,
            signers,
            &Map::new(&self.e),
        )
    }

    fn try_complete(&self, signers: &Vec<Signer>) -> bool {
        self.authorize_completion(signers);
        self.client
            .try_add_context_rule(
                &ContextRuleType::Default,
                &self.recovered_name(),
                &None,
                signers,
                &Map::new(&self.e),
            )
            .is_ok()
    }

    /// Authorizes `cancel` on the policy with `signatures` selecting
    /// `context_rule_id`.
    fn authorize_cancel(&self, signatures: Map<Signer, Bytes>, context_rule_id: u32) {
        let invocation = contract_fn(
            &self.policy,
            "cancel",
            &[to_scval(&self.e, self.rule_id.get()), to_scval(&self.e, self.account.clone())],
        );
        let rule_ids = vec![&self.e, context_rule_id];
        let entry = self.account_entry(&self.account, signatures, rule_ids, invocation);
        self.e.set_auths(&[entry]);
    }

    /// Authorizes `remove_context_rule(0)` on the account with `signatures`
    /// selecting `context_rule_id`.
    fn authorize_owner_rule_removal(&self, signatures: Map<Signer, Bytes>, context_rule_id: u32) {
        let invocation =
            contract_fn(&self.account, "remove_context_rule", &[to_scval(&self.e, 0u32)]);
        let rule_ids = vec![&self.e, context_rule_id];
        let entry = self.account_entry(&self.account, signatures, rule_ids, invocation);
        self.e.set_auths(&[entry]);
    }

    /// Returns a separate verifier and a one-key signer set on it.
    fn switchable_signers(&self) -> (MockVerifierContractClient<'static>, Vec<Signer>) {
        let verifier = self.e.register(MockVerifierContract, ());
        let signers =
            vec![&self.e, Signer::External(verifier.clone(), Bytes::from_array(&self.e, &[2; 32]))];
        (MockVerifierContractClient::new(&self.e, &verifier), signers)
    }
}

#[test]
fn recovery_completes_through_account() {
    let r = Recovery::new();
    let rule_id = r.rule_id.get();
    let owner_rule = r.client.get_context_rule(&0);
    let recovery_rule = r.client.get_context_rule(&rule_id);
    let count = r.client.get_context_rules_count();
    let signers = r.signers(&[2]);
    r.reach_quorum(&signers);
    r.at(EXECUTABLE_AFTER);

    let rule = r.complete(&signers);

    let events = r.e.events().all();
    assert_eq!(events.events().len(), 3);
    assert_eq!(
        events.events().first().unwrap(),
        &RecoveryAuthorized {
            smart_account: r.account.clone(),
            context_rule_id: rule_id,
            epoch: 1,
            signers_hash: hash_signers(&r.e, &signers),
        }
        .to_xdr(&r.e, &r.policy)
    );
    assert_eq!(
        events.events().get(1).unwrap(),
        &SignerRegistered {
            signer_id: rule.signer_ids.get(0).unwrap(),
            signer: signers.get(0).unwrap(),
        }
        .to_xdr(&r.e, &r.account)
    );
    assert_eq!(
        events.events().get(2).unwrap(),
        &ContextRuleAdded {
            context_rule_id: rule.id,
            name: r.recovered_name(),
            context_type: ContextRuleType::Default,
            valid_until: None,
            signer_ids: rule.signer_ids.clone(),
            policy_ids: Vec::new(&r.e),
        }
        .to_xdr(&r.e, &r.account)
    );

    assert_eq!(rule.context_type, ContextRuleType::Default);
    assert_eq!(rule.name, r.recovered_name());
    assert_eq!(rule.valid_until, None);
    assert_eq!(rule.signers, signers);
    assert!(rule.policies.is_empty());
    assert_eq!(r.client.get_context_rules_count(), count + 1);
    assert_eq!(r.client.get_context_rule(&0), owner_rule);
    assert_eq!(r.client.get_context_rule(&rule_id), recovery_rule);
    assert_eq!(r.client.get_context_rule(&rule.id), rule);
    assert_eq!(r.epoch(), 2);
    assert_eq!(r.attempt(1, &signers), None);
}

#[test]
fn recovery_rule_valid_until_ledger_still_completes() {
    let r = Recovery::bare();
    let params = r.params();
    let rule = r.client.add_context_rule(
        &ContextRuleType::CallContract(r.account.clone()),
        &String::from_str(&r.e, "recovery"),
        &Some(EXECUTABLE_AFTER),
        &Vec::new(&r.e),
        &map![&r.e, (r.policy.clone(), params.into_val(&r.e))],
    );
    r.rule_id.set(rule.id);
    let signers = r.signers(&[2]);
    r.reach_quorum(&signers);

    r.at(EXECUTABLE_AFTER + 1);
    assert!(!r.try_complete(&signers));
    r.at(EXECUTABLE_AFTER);
    assert!(r.try_complete(&signers));
}

#[test]
#[should_panic(expected = "Error(Contract, #3238)")] // SocialRecoveryError::NotAllowed
fn completion_below_threshold_panics() {
    let r = Recovery::new();
    let signers = r.signers(&[2]);
    r.approve(&r.bob, &signers);
    r.at(START + EXPIRY - 1);
    r.complete(&signers);
}

#[test]
fn completion_with_reordered_signers_works() {
    let r = Recovery::new();
    let signers = r.signers(&[2, 3]);
    let reordered = r.signers(&[3, 2]);
    r.reach_quorum(&signers);
    r.at(EXECUTABLE_AFTER);
    let rule = r.complete(&reordered);
    assert_eq!(rule.signers, reordered);
    assert_eq!(r.attempt(1, &signers), None);
}

#[test]
#[should_panic(expected = "Error(Contract, #3238)")] // SocialRecoveryError::NotAllowed
fn completion_replay_through_account_panics() {
    let r = Recovery::new();
    let signers = r.signers(&[2]);
    r.reach_quorum(&signers);
    r.at(EXECUTABLE_AFTER);
    r.complete(&signers);
    r.complete(&signers);
}

#[test]
fn failed_completion_consumes_nothing() {
    let r = Recovery::new();
    let (verifier, signers) = r.switchable_signers();
    r.reach_quorum(&signers);
    verifier.set_failing(&true);
    r.at(EXECUTABLE_AFTER);
    let before = r.attempt(1, &signers);
    assert_eq!(before.as_ref().unwrap().executable_after, Some(EXECUTABLE_AFTER));
    let count = r.client.get_context_rules_count();

    r.authorize_completion(&signers);
    let result = r.client.try_add_context_rule(
        &ContextRuleType::Default,
        &r.recovered_name(),
        &None,
        &signers,
        &Map::new(&r.e),
    );
    assert_eq!(result.err(), Some(Ok(soroban_sdk::Error::from_contract_error(VERIFIER_FAILURE))));
    assert!(r.e.events().all().events().is_empty());
    assert_eq!(r.epoch(), 1);
    assert_eq!(r.attempt(1, &signers), before);
    assert_eq!(r.client.get_context_rules_count(), count);
}

#[test]
fn caught_failed_completion_consumes_nothing() {
    let r = Recovery::new();
    let router = RouterContractClient::new(&r.e, &r.e.register(RouterContract, ()));
    let (verifier, signers) = r.switchable_signers();
    r.reach_quorum(&signers);
    verifier.set_failing(&true);
    r.at(EXECUTABLE_AFTER);
    let before = r.attempt(1, &signers);
    assert_eq!(before.as_ref().unwrap().executable_after, Some(EXECUTABLE_AFTER));
    let count = r.client.get_context_rules_count();

    r.authorize_completion(&signers);
    assert_eq!(router.try_recover(&r.account, &signers), None);
    assert!(r.e.events().all().events().is_empty());
    assert_eq!(r.epoch(), 1);
    assert_eq!(r.attempt(1, &signers), before);
    assert_eq!(r.client.get_context_rules_count(), count);

    verifier.set_failing(&false);
    r.authorize_completion(&signers);
    let rule = router.try_recover(&r.account, &signers).unwrap();
    assert_eq!(rule.context_type, ContextRuleType::Default);
    assert_eq!(rule.name, r.recovered_name());
    assert_eq!(rule.valid_until, None);
    assert_eq!(rule.signers, signers);
    assert!(rule.policies.is_empty());
    assert_eq!(r.epoch(), 2);
}

#[test]
#[should_panic(expected = "Error(Contract, #3238)")] // SocialRecoveryError::NotAllowed
fn completion_with_extra_policy_panics() {
    let r = Recovery::new();
    let signers = r.signers(&[2]);
    r.reach_quorum(&signers);
    r.at(EXECUTABLE_AFTER);
    let other = r.e.register(MockPolicyContract, ());
    let policies = map![&r.e, (other, 0u32.into_val(&r.e))];
    r.authorize_completion_with(&signers, &policies);
    r.client.add_context_rule(
        &ContextRuleType::Default,
        &r.recovered_name(),
        &None,
        &signers,
        &policies,
    );
}

#[test]
fn recovered_rule_requires_every_signer() {
    let r = Recovery::new();
    let signers = r.signers(&[2, 3]);
    r.reach_quorum(&signers);
    r.at(EXECUTABLE_AFTER);
    let recovered = r.complete(&signers);
    let owner_rule = r.client.get_context_rule(&0);
    let count = r.client.get_context_rules_count();
    let signature = Bytes::from_array(&r.e, &[9; 64]);

    let one = map![&r.e, (signers.get(0).unwrap(), signature.clone())];
    r.authorize_owner_rule_removal(one, recovered.id);
    assert!(r.client.try_remove_context_rule(&0).is_err());
    assert_eq!(r.client.get_context_rule(&0), owner_rule);

    let both = map![
        &r.e,
        (signers.get(0).unwrap(), signature.clone()),
        (signers.get(1).unwrap(), signature)
    ];
    r.authorize_owner_rule_removal(both, recovered.id);
    r.client.remove_context_rule(&0);
    assert_eq!(r.client.get_context_rules_count(), count - 1);
    assert!(r.client.try_get_context_rule(&0).is_err());
}

#[test]
#[should_panic(expected = "Error(Contract, #3002)")] // SmartAccountError::UnvalidatedContext
fn recovered_rule_with_one_of_two_signers_panics() {
    let r = Recovery::new();
    let signers = r.signers(&[2, 3]);
    r.reach_quorum(&signers);
    r.at(EXECUTABLE_AFTER);
    let recovered = r.complete(&signers);

    let one = map![&r.e, (signers.get(0).unwrap(), Bytes::from_array(&r.e, &[9; 64]))];
    r.authorize_owner_rule_removal(one, recovered.id);
    r.client.remove_context_rule(&0);
}

#[test]
fn remove_and_readd_policy_keeps_epoch_monotonic() {
    let r = Recovery::bare();
    let other = r.e.register(MockPolicyContract, ());
    let params = r.params();
    let rule_id = r.add_recovery_rule(&params, Some((other, 0u32.into_val(&r.e))));
    assert_eq!(r.epoch(), 1);

    let rule = r.client.get_context_rule(&rule_id);
    let index = rule.policies.first_index_of(&r.policy).unwrap();
    r.client.remove_policy(&rule_id, &rule.policy_ids.get(index).unwrap());
    assert_eq!(r.epoch(), 1);
    r.client.add_policy(&rule_id, &r.policy, &params.into_val(&r.e));
    assert_eq!(r.epoch(), 2);

    let signers = r.signers(&[2]);
    assert_eq!(
        r.policy_client.try_approve(&r.bob, &1, &signers, &rule_id, &r.account),
        Err(Ok(soroban_sdk::Error::from_contract_error(3235))) // SocialRecoveryError::StaleEpoch
    );
    r.policy_client.cancel(&rule_id, &r.account);
    assert_eq!(r.epoch(), 3);

    r.reach_quorum(&signers);
    r.at(EXECUTABLE_AFTER);
    r.complete(&signers);
    assert_eq!(r.epoch(), 4);
}

#[test]
fn ready_attempt_does_not_survive_reinstall() {
    let r = Recovery::bare();
    let other = r.e.register(MockPolicyContract, ());
    let params = r.params();
    let rule_id = r.add_recovery_rule(&params, Some((other, 0u32.into_val(&r.e))));
    let signers = r.signers(&[2]);
    r.reach_quorum(&signers);

    r.e.mock_all_auths();
    let rule = r.client.get_context_rule(&rule_id);
    let index = rule.policies.first_index_of(&r.policy).unwrap();
    r.client.remove_policy(&rule_id, &rule.policy_ids.get(index).unwrap());
    r.client.add_policy(&rule_id, &r.policy, &params.into_val(&r.e));
    assert_eq!(r.epoch(), 2);

    r.at(EXECUTABLE_AFTER);
    let count = r.client.get_context_rules_count();
    assert!(!r.try_complete(&signers));
    assert_eq!(r.client.get_context_rules_count(), count);

    r.reach_quorum(&signers);
    r.at(EXECUTABLE_AFTER);
    assert!(r.try_complete(&signers));
    assert_eq!(r.client.get_context_rules_count(), count + 1);
    assert_eq!(r.epoch(), 3);
}

#[test]
fn owner_rule_can_cancel() {
    let r = Recovery::new();
    r.authorize_cancel(map![&r.e, (r.owner.clone(), Bytes::from_array(&r.e, &[9; 64]))], 0);
    r.policy_client.cancel(&r.rule_id.get(), &r.account);
    assert_eq!(r.epoch(), 2);
}

#[test]
#[should_panic(expected = "Error(Contract, #3002)")] // SmartAccountError::UnvalidatedContext
fn spending_limit_session_key_on_token_cannot_cancel() {
    let r = Recovery::new();
    let spending_limit = r.e.register(SpendingLimitPolicyContract, ());
    let session = Signer::External(r.verifier.clone(), Bytes::from_array(&r.e, &[5; 32]));
    let limit = SpendingLimitAccountParams { spending_limit: 1_000, period_ledgers: DELAY };
    let session_rule = r.client.add_context_rule(
        &ContextRuleType::CallContract(Address::generate(&r.e)),
        &String::from_str(&r.e, "session"),
        &None,
        &vec![&r.e, session.clone()],
        &map![&r.e, (spending_limit, limit.into_val(&r.e))],
    );

    r.authorize_cancel(map![&r.e, (session, Bytes::from_array(&r.e, &[9; 64]))], session_rule.id);
    r.policy_client.cancel(&r.rule_id.get(), &r.account);
}

#[test]
#[should_panic(expected = "Error(Contract, #3223)")] // SpendingLimitError::NotAllowed
fn spending_limit_rule_on_policy_cannot_cancel() {
    let r = Recovery::new();
    let spending_limit = r.e.register(SpendingLimitPolicyContract, ());
    let session = Signer::External(r.verifier.clone(), Bytes::from_array(&r.e, &[5; 32]));
    let limit = SpendingLimitAccountParams { spending_limit: 1_000, period_ledgers: DELAY };
    let session_rule = r.client.add_context_rule(
        &ContextRuleType::CallContract(r.policy.clone()),
        &String::from_str(&r.e, "session"),
        &None,
        &vec![&r.e, session.clone()],
        &map![&r.e, (spending_limit, limit.into_val(&r.e))],
    );

    r.authorize_cancel(map![&r.e, (session, Bytes::from_array(&r.e, &[9; 64]))], session_rule.id);
    r.policy_client.cancel(&r.rule_id.get(), &r.account);
}

#[test]
#[should_panic(expected = "Error(Contract, #3002)")] // SmartAccountError::UnvalidatedContext
fn recovery_rule_cannot_authorize_cancel() {
    let r = Recovery::new();
    r.authorize_cancel(Map::new(&r.e), r.rule_id.get());
    r.policy_client.cancel(&r.rule_id.get(), &r.account);
}

/// `key` signs a 1-unit `transfer` on `token` under `key_rule_id` that declares
/// the completion for `signers` as a sub-invocation, which the token never
/// makes, and selects the recovery rule for it. Returns whether the transfer
/// went through.
fn transfer_declaring_completion(
    r: &Recovery,
    token: &Address,
    key: &Signer,
    key_rule_id: u32,
    signers: &Vec<Signer>,
) -> bool {
    let recipient = Address::generate(&r.e);
    let mut transfer = contract_fn(
        token,
        "transfer",
        &[
            to_scval(&r.e, r.account.clone()),
            to_scval(&r.e, recipient.clone()),
            to_scval(&r.e, 1i128),
        ],
    );
    let completion = contract_fn(
        &r.account,
        "add_context_rule",
        &[
            to_scval(&r.e, ContextRuleType::Default),
            to_scval(&r.e, r.recovered_name()),
            to_scval(&r.e, None::<u32>),
            to_scval(&r.e, signers.clone()),
            to_scval(&r.e, Map::<Address, Val>::new(&r.e)),
        ],
    );
    transfer.sub_invocations = std::vec![completion].try_into().unwrap();
    let entry = r.account_entry(
        &r.account,
        map![&r.e, (key.clone(), Bytes::from_array(&r.e, &[9; 64]))],
        vec![&r.e, key_rule_id, r.rule_id.get()],
        transfer,
    );
    r.e.set_auths(&[entry]);
    MockTokenContractClient::new(&r.e, token)
        .try_transfer(&r.account, MuxedAddress::from(&recipient), &1)
        .is_ok()
}

#[test]
fn spending_limit_session_key_cannot_retire_a_ready_attempt() {
    let r = Recovery::new();
    let token = r.e.register(MockTokenContract, ());
    let spending_limit = r.e.register(SpendingLimitPolicyContract, ());
    let session = Signer::External(r.verifier.clone(), Bytes::from_array(&r.e, &[5; 32]));
    let limit = SpendingLimitAccountParams { spending_limit: 1_000, period_ledgers: DELAY };
    let session_rule = r.client.add_context_rule(
        &ContextRuleType::CallContract(token.clone()),
        &String::from_str(&r.e, "session"),
        &None,
        &vec![&r.e, session.clone()],
        &map![&r.e, (spending_limit, limit.into_val(&r.e))],
    );
    let signers = r.signers(&[2]);
    r.reach_quorum(&signers);
    r.at(EXECUTABLE_AFTER);

    assert!(!transfer_declaring_completion(&r, &token, &session, session_rule.id, &signers));
    assert_eq!(r.epoch(), 1);
    assert!(r.attempt(1, &signers).is_some());

    let rule = r.complete(&signers);
    assert_eq!(rule.signers, signers);
    assert_eq!(r.epoch(), 2);
}

#[test]
fn recovery_rule_signer_cannot_retire_a_ready_attempt() {
    let r = Recovery::new();
    let token = r.e.register(MockTokenContract, ());
    let key = Signer::External(r.verifier.clone(), Bytes::from_array(&r.e, &[5; 32]));
    let token_rule = r.client.add_context_rule(
        &ContextRuleType::CallContract(token.clone()),
        &String::from_str(&r.e, "token"),
        &None,
        &vec![&r.e, key.clone()],
        &Map::new(&r.e),
    );
    r.client.add_signer(&r.rule_id.get(), &key);
    let signers = r.signers(&[2]);
    r.reach_quorum(&signers);
    r.at(EXECUTABLE_AFTER);

    assert!(!transfer_declaring_completion(&r, &token, &key, token_rule.id, &signers));
    assert_eq!(r.epoch(), 1);
    assert!(r.attempt(1, &signers).is_some());

    let rule = r.complete(&signers);
    assert_eq!(rule.signers, signers);
    assert_eq!(r.epoch(), 2);
}

#[test]
fn policy_contract_rule_can_take_over() {
    let r = Recovery::new();
    let key = Signer::External(r.verifier.clone(), Bytes::from_array(&r.e, &[5; 32]));
    let key_rule = r.client.add_context_rule(
        &ContextRuleType::CallContract(r.policy.clone()),
        &String::from_str(&r.e, "canceller"),
        &None,
        &vec![&r.e, key.clone()],
        &Map::new(&r.e),
    );
    let attacker = Address::generate(&r.e);
    let mut params = r.params();
    params.guardians = vec![&r.e, attacker.clone()];
    params.threshold = 1;
    params.delay_ledgers = 1;
    let invocation = contract_fn(
        &r.policy,
        "set_config",
        &[
            to_scval(&r.e, params.clone()),
            to_scval(&r.e, r.rule_id.get()),
            to_scval(&r.e, r.account.clone()),
        ],
    );
    let signatures = map![&r.e, (key, Bytes::from_array(&r.e, &[9; 64]))];
    let entry = r.account_entry(&r.account, signatures, vec![&r.e, key_rule.id], invocation);
    r.e.set_auths(&[entry]);
    r.policy_client.set_config(&params, &r.rule_id.get(), &r.account);

    let signers = r.signers(&[6]);
    r.approve(&attacker, &signers);
    r.at(START + 1);
    let rule = r.complete(&signers);

    assert_eq!(rule.context_type, ContextRuleType::Default);
    assert_eq!(rule.signers, signers);
}

#[test]
fn smart_account_guardian_approves_through_check_auth() {
    let r = Recovery::bare();
    let guardian_owner = Signer::External(r.verifier.clone(), Bytes::from_array(&r.e, &[7; 32]));
    let guardian = r.e.register(
        MultisigContract,
        (
            String::from_str(&r.e, "guardian"),
            vec![&r.e, guardian_owner.clone()],
            Map::<Address, Val>::new(&r.e),
        ),
    );
    let mut params = r.params();
    params.guardians = vec![&r.e, guardian.clone(), r.carol.clone()];
    let rule_id = r.add_recovery_rule(&params, None);
    let signers = r.signers(&[2]);

    let invocation = contract_fn(
        &r.policy,
        "approve",
        &[
            to_scval(&r.e, guardian.clone()),
            to_scval(&r.e, 1u32),
            to_scval(&r.e, signers.clone()),
            to_scval(&r.e, rule_id),
            to_scval(&r.e, r.account.clone()),
        ],
    );
    let entry = r.account_entry(
        &guardian,
        map![&r.e, (guardian_owner, Bytes::from_array(&r.e, &[9; 64]))],
        vec![&r.e, 0],
        invocation,
    );
    r.e.set_auths(&[entry]);
    r.policy_client.approve(&guardian, &1, &signers, &rule_id, &r.account);

    assert_eq!(r.attempt(1, &signers).unwrap().approvals, vec![&r.e, guardian]);
}

#[test]
fn max_signer_completion_events_fit() {
    let r = Recovery::new();
    let signers = Vec::from_iter(
        &r.e,
        (0..MAX_SIGNERS).map(|i| {
            let mut key = [0u8; MAX_EXTERNAL_KEY_SIZE as usize];
            key[0] = i as u8;
            Signer::External(r.verifier.clone(), Bytes::from_slice(&r.e, &key))
        }),
    );
    r.reach_quorum(&signers);
    r.at(EXECUTABLE_AFTER);

    let rule = r.complete(&signers);
    // The whole transaction is this call, so it gets the full limit.
    assert_events_and_return_within(&r.e, rule, 100);
}

// ################## RECIPIENT GUARD ##################

#[contract]
struct RecipientGuardPolicyContract;

#[contractimpl]
impl Policy for RecipientGuardPolicyContract {
    type AccountParams = RecipientGuardAccountParams;

    fn enforce(
        e: &Env,
        context: Context,
        authenticated_signers: Vec<Signer>,
        context_rule: ContextRule,
        smart_account: Address,
    ) {
        recipient_guard::enforce(e, &context, &authenticated_signers, &context_rule, &smart_account)
    }

    fn install(
        e: &Env,
        install_params: Self::AccountParams,
        context_rule: ContextRule,
        smart_account: Address,
    ) {
        recipient_guard::install(e, &install_params, &context_rule, &smart_account)
    }

    fn uninstall(e: &Env, context_rule: ContextRule, smart_account: Address) {
        recipient_guard::uninstall(e, &context_rule, &smart_account)
    }
}

#[contractimpl]
impl RecipientGuardPolicyContract {
    pub fn add_recipient(
        e: &Env,
        recipient: MuxedAddress,
        context_rule_id: u32,
        smart_account: Address,
    ) {
        recipient_guard::add_recipient(e, &recipient, context_rule_id, &smart_account)
    }

    pub fn get_recipients(
        e: &Env,
        context_rule_id: u32,
        smart_account: Address,
    ) -> Vec<MuxedAddress> {
        recipient_guard::get_recipients(e, context_rule_id, &smart_account)
    }
}

/// A token whose `transfer` only requires `from`'s authorization, so
/// transfers to muxed account addresses need no trustline.
#[contract]
struct MockTokenContract;

#[contractimpl]
impl MockTokenContract {
    pub fn transfer(_e: &Env, from: Address, _to: MuxedAddress, _amount: i128) {
        from.require_auth();
    }
}

#[contractevent(topics = ["transfer"], data_format = "single-value")]
#[derive(Clone, Debug, Eq, PartialEq)]
struct SacTransfer {
    #[topic]
    from: Address,
    #[topic]
    to: Address,
    #[topic]
    sep0011_asset: String,
    amount: i128,
}

const BALANCE: i128 = 1_000;

struct Guard {
    e: Env,
    account: Address,
    client: MultisigContractClient<'static>,
    policy: Address,
    policy_client: RecipientGuardPolicyContractClient<'static>,
    token: TokenClient<'static>,
    owner: Signer,
    agent: Signer,
    agent_rule: Cell<u32>,
    shop: Address,
    mallory: Address,
    nonce: Cell<i64>,
}

impl Guard {
    /// An account with an owner rule (ID 0), a Stellar Asset Contract balance
    /// and no agent rule.
    fn bare() -> Self {
        let g = Self::on_token(|e| {
            e.register_stellar_asset_contract_v2(Address::generate(e)).address()
        });
        StellarAssetClient::new(&g.e, &g.token.address).mint(&g.account, &BALANCE);
        g
    }

    /// An account with an owner rule (ID 0), a [`MockTokenContract`] and no
    /// agent rule.
    fn bare_with_mock_token() -> Self {
        Self::on_token(|e| e.register(MockTokenContract, ()))
    }

    fn on_token(register_token: impl FnOnce(&Env) -> Address) -> Self {
        let e = Env::default();
        e.mock_all_auths();
        e.ledger().set_sequence_number(START);
        let verifier = e.register(MockVerifierContract, ());
        let owner = Signer::External(verifier.clone(), Bytes::from_array(&e, &[1; 32]));
        let agent = Signer::External(verifier, Bytes::from_array(&e, &[2; 32]));
        let account = e.register(
            MultisigContract,
            (String::from_str(&e, "owner"), vec![&e, owner.clone()], Map::<Address, Val>::new(&e)),
        );
        let token = register_token(&e);
        let policy = e.register(RecipientGuardPolicyContract, ());
        Guard {
            client: MultisigContractClient::new(&e, &account),
            policy_client: RecipientGuardPolicyContractClient::new(&e, &policy),
            token: TokenClient::new(&e, &token),
            agent_rule: Cell::new(u32::MAX),
            shop: Address::generate(&e),
            mallory: Address::generate(&e),
            nonce: Cell::new(0),
            e,
            account,
            policy,
            owner,
            agent,
        }
    }

    /// An account with an owner rule and an agent rule listing `shop`.
    fn new() -> Self {
        let g = Self::bare();
        g.add_agent_rule(&vec![&g.e, g.plain(&g.shop)], None);
        g
    }

    fn plain(&self, address: &Address) -> MuxedAddress {
        MuxedAddress::from(address)
    }

    /// Adds a rule on the token with the agent's key, this policy listing
    /// `recipients` and an optional extra policy.
    fn add_agent_rule(
        &self,
        recipients: &Vec<MuxedAddress>,
        extra_policy: Option<(Address, Val)>,
    ) -> u32 {
        self.e.mock_all_auths();
        let params = RecipientGuardAccountParams { recipients: recipients.clone() };
        let mut policies = map![&self.e, (self.policy.clone(), params.into_val(&self.e))];
        if let Some((policy, install_param)) = extra_policy {
            policies.set(policy, install_param);
        }
        let rule = self.client.add_context_rule(
            &ContextRuleType::CallContract(self.token.address.clone()),
            &String::from_str(&self.e, "agent"),
            &None,
            &vec![&self.e, self.agent.clone()],
            &policies,
        );
        self.agent_rule.set(rule.id);
        rule.id
    }

    /// Returns an authorization entry for the account whose `AuthPayload`
    /// holds a signature of `signer` and selects `context_rule_id`.
    fn account_entry(
        &self,
        signer: &Signer,
        context_rule_id: u32,
        root_invocation: SorobanAuthorizedInvocation,
    ) -> SorobanAuthorizationEntry {
        let nonce = self.nonce.get() + 1;
        self.nonce.set(nonce);
        let payload = AuthPayload {
            signers: map![&self.e, (signer.clone(), Bytes::from_array(&self.e, &[9; 64]))],
            context_rule_ids: vec![&self.e, context_rule_id],
        };
        SorobanAuthorizationEntry {
            credentials: SorobanCredentials::Address(SorobanAddressCredentials {
                address: (&self.account).into(),
                nonce,
                signature_expiration_ledger: self.e.ledger().sequence() + 100,
                signature: to_scval(&self.e, payload),
            }),
            root_invocation,
        }
    }

    /// The agent transfers `amount` to `to` through the agent rule.
    fn pay(&self, to: impl Into<MuxedAddress>, amount: i128) {
        let to: MuxedAddress = to.into();
        let invocation = contract_fn(
            &self.token.address,
            "transfer",
            &[
                to_scval(&self.e, self.account.clone()),
                to_scval(&self.e, to.clone()),
                to_scval(&self.e, amount),
            ],
        );
        self.e.set_auths(&[self.account_entry(&self.agent, self.agent_rule.get(), invocation)]);
        self.token.transfer(&self.account, &to, &amount);
    }

    /// `signer` calls `add_recipient` on the policy through `context_rule_id`.
    fn add_recipient_as(&self, signer: &Signer, context_rule_id: u32, recipient: &MuxedAddress) {
        let invocation = contract_fn(
            &self.policy,
            "add_recipient",
            &[
                to_scval(&self.e, recipient.clone()),
                to_scval(&self.e, self.agent_rule.get()),
                to_scval(&self.e, self.account.clone()),
            ],
        );
        self.e.set_auths(&[self.account_entry(signer, context_rule_id, invocation)]);
        self.policy_client.add_recipient(recipient, &self.agent_rule.get(), &self.account);
    }

    /// The owner calls `name(args)` on the account through the owner rule.
    fn as_owner_on_account(&self, name: &str, args: &[ScVal]) {
        let invocation = contract_fn(&self.account, name, args);
        self.e.set_auths(&[self.account_entry(&self.owner, 0, invocation)]);
    }
}

#[test]
fn agent_pays_listed_recipient() {
    let g = Guard::new();
    g.pay(&g.shop, 10);

    let events = g.e.events().all();
    assert_eq!(events.events().len(), 2);
    assert_eq!(
        events.events().first().unwrap(),
        &RecipientGuardEnforced {
            smart_account: g.account.clone(),
            context_rule_id: g.agent_rule.get(),
            context: EnforcedContext::CallContract(
                g.token.address.clone(),
                Symbol::new(&g.e, "transfer"),
            ),
            recipient: g.plain(&g.shop),
            amount: 10,
        }
        .to_xdr(&g.e, &g.policy)
    );
    assert_eq!(
        events.events().get(1).unwrap(),
        &SacTransfer {
            from: g.account.clone(),
            to: g.shop.clone(),
            sep0011_asset: g.token.name(),
            amount: 10,
        }
        .to_xdr(&g.e, &g.token.address)
    );
    assert_eq!(g.token.balance(&g.shop), 10);
    assert_eq!(g.token.balance(&g.account), BALANCE - 10);
}

#[test]
#[should_panic(expected = "Error(Contract, #3245)")] // RecipientGuardError::RecipientNotAllowed
fn agent_pays_unlisted_recipient_panics() {
    let g = Guard::new();
    g.pay(&g.mallory, 10);
}

#[test]
fn agent_pays_listed_muxed_recipient() {
    let g = Guard::bare_with_mock_token();
    let exchange = MuxedAddress::generate(&g.e).address();
    g.add_agent_rule(&vec![&g.e, MuxedAddress::new(exchange.clone(), 5)], None);
    g.pay(MuxedAddress::new(exchange.clone(), 5), 10);

    let events = g.e.events().all();
    assert_eq!(events.events().len(), 1);
    assert_eq!(
        events.events().first().unwrap(),
        &RecipientGuardEnforced {
            smart_account: g.account.clone(),
            context_rule_id: g.agent_rule.get(),
            context: EnforcedContext::CallContract(
                g.token.address.clone(),
                Symbol::new(&g.e, "transfer"),
            ),
            recipient: MuxedAddress::new(exchange, 5),
            amount: 10,
        }
        .to_xdr(&g.e, &g.policy)
    );
}

#[test]
#[should_panic(expected = "Error(Contract, #3245)")] // RecipientGuardError::RecipientNotAllowed
fn agent_pays_other_muxed_id_panics() {
    let g = Guard::bare_with_mock_token();
    let exchange = MuxedAddress::generate(&g.e).address();
    g.add_agent_rule(&vec![&g.e, MuxedAddress::new(exchange.clone(), 5)], None);
    g.pay(MuxedAddress::new(exchange, 6), 10);
}

#[test]
#[should_panic(expected = "Error(Contract, #3243)")] // RecipientGuardError::NotAllowed
fn agent_approve_panics() {
    let g = Guard::new();
    let invocation = contract_fn(
        &g.token.address,
        "approve",
        &[
            to_scval(&g.e, g.account.clone()),
            to_scval(&g.e, g.shop.clone()),
            to_scval(&g.e, 10_i128),
            to_scval(&g.e, 1_000u32),
        ],
    );
    g.e.set_auths(&[g.account_entry(&g.agent, g.agent_rule.get(), invocation)]);
    g.token.approve(&g.account, &g.shop, &10, &1_000);
}

#[test]
fn owner_adds_recipient_through_owner_rule() {
    let g = Guard::new();
    g.add_recipient_as(&g.owner, 0, &g.plain(&g.mallory));
    assert_eq!(
        g.policy_client.get_recipients(&g.agent_rule.get(), &g.account),
        vec![&g.e, g.plain(&g.shop), g.plain(&g.mallory)]
    );
    g.pay(&g.mallory, 10);
    assert_eq!(g.token.balance(&g.mallory), 10);
}

#[test]
#[should_panic(expected = "Error(Contract, #3002)")] // SmartAccountError::UnvalidatedContext
fn agent_cannot_add_recipient() {
    let g = Guard::new();
    g.add_recipient_as(&g.agent, g.agent_rule.get(), &g.plain(&g.mallory));
}

/// An agent rule with this policy and a spending limit of 100.
fn guard_with_spending_limit() -> Guard {
    let g = Guard::bare();
    let spending_limit = g.e.register(SpendingLimitPolicyContract, ());
    let limit = SpendingLimitAccountParams { spending_limit: 100, period_ledgers: DELAY };
    g.add_agent_rule(&vec![&g.e, g.plain(&g.shop)], Some((spending_limit, limit.into_val(&g.e))));
    g
}

#[test]
fn agent_pays_listed_recipient_within_spending_limit() {
    let g = guard_with_spending_limit();
    g.pay(&g.shop, 60);
    g.pay(&g.shop, 40);
    assert_eq!(g.token.balance(&g.shop), 100);
}

#[test]
#[should_panic(expected = "Error(Contract, #3221)")] // SpendingLimitError::SpendingLimitExceeded
fn agent_pays_listed_recipient_above_spending_limit_panics() {
    let g = guard_with_spending_limit();
    g.pay(&g.shop, 60);
    g.pay(&g.shop, 60);
}

#[test]
#[should_panic(expected = "Error(Contract, #3245)")] // RecipientGuardError::RecipientNotAllowed
fn agent_pays_unlisted_recipient_within_spending_limit_panics() {
    let g = guard_with_spending_limit();
    g.pay(&g.mallory, 10);
}

#[test]
fn removing_the_policy_lets_the_agent_pay_anyone() {
    let g = Guard::new();
    let rule = g.client.get_context_rule(&g.agent_rule.get());
    let index = rule.policies.first_index_of(&g.policy).unwrap();
    let policy_id = rule.policy_ids.get_unchecked(index);
    g.as_owner_on_account(
        "remove_policy",
        &[to_scval(&g.e, g.agent_rule.get()), to_scval(&g.e, policy_id)],
    );
    g.client.remove_policy(&g.agent_rule.get(), &policy_id);

    g.pay(&g.mallory, 10);
    assert_eq!(g.token.balance(&g.mallory), 10);
}

#[test]
fn removing_the_agent_rule_uninstalls_the_policy() {
    let g = Guard::new();
    g.as_owner_on_account("remove_context_rule", &[to_scval(&g.e, g.agent_rule.get())]);
    g.client.remove_context_rule(&g.agent_rule.get());
    assert_eq!(
        g.policy_client.try_get_recipients(&g.agent_rule.get(), &g.account),
        Err(Ok(soroban_sdk::Error::from_contract_error(3240))) // RecipientGuardError::NotInstalled
    );
}

#[test]
fn max_recipient_payment_events_fit() {
    let g = Guard::bare_with_mock_token();
    let recipients = Vec::from_iter(
        &g.e,
        (0..MAX_RECIPIENTS)
            .map(|_| MuxedAddress::new(MuxedAddress::generate(&g.e).address(), u64::MAX)),
    );
    g.add_agent_rule(&recipients, None);
    let last = recipients.get_unchecked(MAX_RECIPIENTS - 1);
    g.pay(last.clone(), i128::MAX);
    // The whole transaction is this call, so it gets the full limit.
    assert_events_and_return_within(&g.e, (), 100);
}
