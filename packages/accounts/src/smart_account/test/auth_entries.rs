extern crate std;

use ed25519_dalek::{Signer as Ed25519Signer, SigningKey};
use soroban_sdk::{
    auth::{Context, CustomAccountInterface},
    contract, contractimpl,
    crypto::Hash,
    map,
    testutils::{Address as _, Ledger},
    vec,
    xdr::{
        Hash as XdrHash, HashIdPreimage, HashIdPreimageSorobanAuthorization, InvokeContractArgs,
        Limits, ScErrorCode, ScErrorType, ScVal, SorobanAddressCredentials,
        SorobanAuthorizationEntry, SorobanAuthorizedFunction, SorobanAuthorizedInvocation,
        SorobanCredentials, VecM, WriteXdr,
    },
    Address, Bytes, BytesN, Env, Error, FromVal, IntoVal, Map, String, TryFromVal, Val, Vec,
};

use crate::{
    policies::{
        simple_threshold::{self, SimpleThresholdAccountParams, SimpleThresholdUpdateParams},
        Policy,
    },
    smart_account::{
        add_context_rule, do_check_auth, AuthDigestPreimage, AuthPayload, ContextRule,
        ContextRuleType, Signer, SmartAccount, SmartAccountError,
    },
    testutils::TestEd25519Verifier,
};

const ACCOUNT_NONCE: i64 = 1;
const DELEGATE_NONCE: i64 = 2;
const EXPIRATION_LEDGER: u32 = 100;
const SECRET_KEY: [u8; 32] = [
    157, 97, 177, 157, 239, 253, 90, 96, 186, 132, 74, 244, 146, 236, 44, 196, 68, 73, 197, 105,
    123, 50, 105, 25, 112, 59, 172, 3, 28, 174, 127, 96,
];

#[contract]
struct SmartAccountContract;

#[contractimpl]
impl CustomAccountInterface for SmartAccountContract {
    type Error = SmartAccountError;
    type Signature = AuthPayload;

    fn __check_auth(
        e: Env,
        signature_payload: Hash<32>,
        signatures: AuthPayload,
        auth_contexts: Vec<Context>,
    ) -> Result<(), Self::Error> {
        do_check_auth(&e, &signature_payload, &signatures, &auth_contexts)
    }
}

#[contractimpl(contracttrait)]
impl SmartAccount for SmartAccountContract {}

#[contract]
struct ThresholdPolicy;

#[contractimpl]
impl Policy for ThresholdPolicy {
    type AccountParams = SimpleThresholdAccountParams;

    fn enforce(
        e: &Env,
        context: Context,
        authenticated_signers: Vec<Signer>,
        context_rule: ContextRule,
        smart_account: Address,
    ) {
        simple_threshold::enforce(
            e,
            &context,
            &authenticated_signers,
            &context_rule,
            &smart_account,
        );
    }

    fn install(
        e: &Env,
        install_params: Self::AccountParams,
        context_rule: ContextRule,
        smart_account: Address,
    ) {
        simple_threshold::install(e, &install_params, &context_rule, &smart_account);
    }

    fn update(e: &Env, update_params: Val, context_rule: ContextRule, smart_account: Address) {
        let params = SimpleThresholdUpdateParams::from_val(e, &update_params);
        simple_threshold::update(e, &params, &context_rule, &smart_account);
    }

    fn uninstall(e: &Env, context_rule: ContextRule, smart_account: Address) {
        simple_threshold::uninstall(e, &context_rule, &smart_account);
    }
}

#[contract]
struct Probe;

#[contractimpl]
impl Probe {
    pub fn ping(_e: &Env, caller: Address) {
        caller.require_auth();
    }
}

#[contract]
struct ApprovingAccount;

#[contractimpl]
impl CustomAccountInterface for ApprovingAccount {
    type Error = SmartAccountError;
    type Signature = Val;

    fn __check_auth(
        _e: Env,
        _signature_payload: Hash<32>,
        _signature: Val,
        _auth_contexts: Vec<Context>,
    ) -> Result<(), Self::Error> {
        Ok(())
    }
}

fn to_scval<T: IntoVal<Env, Val>>(e: &Env, value: T) -> ScVal {
    ScVal::try_from_val(e, &value.into_val(e)).unwrap()
}

fn contract_fn(
    contract: &Address,
    name: &str,
    args: std::vec::Vec<ScVal>,
) -> SorobanAuthorizedInvocation {
    SorobanAuthorizedInvocation {
        function: SorobanAuthorizedFunction::ContractFn(InvokeContractArgs {
            contract_address: contract.into(),
            function_name: name.try_into().unwrap(),
            args: args.try_into().unwrap(),
        }),
        sub_invocations: VecM::default(),
    }
}

fn signature_payload(e: &Env, nonce: i64, invocation: &SorobanAuthorizedInvocation) -> BytesN<32> {
    let preimage = HashIdPreimage::SorobanAuthorization(HashIdPreimageSorobanAuthorization {
        network_id: XdrHash(e.ledger().get().network_id),
        nonce,
        signature_expiration_ledger: EXPIRATION_LEDGER,
        invocation: invocation.clone(),
    });
    let xdr = preimage.to_xdr(Limits::none()).unwrap();
    e.crypto().sha256(&Bytes::from_slice(e, &xdr)).to_bytes()
}

fn auth_entry(
    address: &Address,
    nonce: i64,
    signature: ScVal,
    root_invocation: SorobanAuthorizedInvocation,
) -> SorobanAuthorizationEntry {
    SorobanAuthorizationEntry {
        credentials: SorobanCredentials::Address(SorobanAddressCredentials {
            address: address.into(),
            nonce,
            signature_expiration_ledger: EXPIRATION_LEDGER,
            signature,
        }),
        root_invocation,
    }
}

fn add_rule(e: &Env, account: &Address, contract: &Address, signer: &Signer) -> u32 {
    e.as_contract(account, || {
        add_context_rule(
            e,
            &ContextRuleType::CallContract(contract.clone()),
            &String::from_str(e, "call"),
            None,
            &vec![e, signer.clone()],
            &Map::new(e),
        )
        .id
    })
}

fn register_account(e: &Env, signer: &Signer) -> (Address, Address, u32) {
    let account = e.register(SmartAccountContract, ());
    let probe = e.register(Probe, ());
    let rule_id = add_rule(e, &account, &probe, signer);
    (account, probe, rule_id)
}

fn ping_invocation(e: &Env, probe: &Address, account: &Address) -> SorobanAuthorizedInvocation {
    contract_fn(probe, "ping", std::vec![to_scval(e, account.clone())])
}

fn account_preimage(
    e: &Env,
    account: &Address,
    rule_id: u32,
    root_invocation: &SorobanAuthorizedInvocation,
) -> AuthDigestPreimage {
    AuthDigestPreimage {
        account: account.clone(),
        signature_payload: signature_payload(e, ACCOUNT_NONCE, root_invocation),
        context_rule_ids: vec![e, rule_id],
    }
}

fn account_entry(
    e: &Env,
    account: &Address,
    signer: &Signer,
    sig_data: Bytes,
    rule_id: u32,
    root_invocation: SorobanAuthorizedInvocation,
) -> SorobanAuthorizationEntry {
    let payload = AuthPayload {
        signers: map![e, (signer.clone(), sig_data)],
        context_rule_ids: vec![e, rule_id],
    };
    auth_entry(account, ACCOUNT_NONCE, to_scval(e, payload), root_invocation)
}

fn delegate_entry(delegate: &Address, account: &Address, arg: ScVal) -> SorobanAuthorizationEntry {
    auth_entry(
        delegate,
        DELEGATE_NONCE,
        ScVal::Void,
        contract_fn(account, "__check_auth", std::vec![arg]),
    )
}

fn external_signer(e: &Env) -> (Signer, SigningKey) {
    let verifier = e.register(TestEd25519Verifier, ());
    let signing_key = SigningKey::from_bytes(&SECRET_KEY);
    let public_key = Bytes::from_array(e, signing_key.verifying_key().as_bytes());
    (Signer::External(verifier, public_key), signing_key)
}

fn sign(e: &Env, signing_key: &SigningKey, message: &BytesN<32>) -> Bytes {
    Bytes::from_array(e, &signing_key.sign(&message.to_array()).to_bytes())
}

fn install_threshold_rule(
    e: &Env,
    account: &Address,
    policy: &Address,
    signers: &Vec<Signer>,
) -> ContextRule {
    let config = SimpleThresholdAccountParams { threshold: 1 };
    e.as_contract(account, || {
        add_context_rule(
            e,
            &ContextRuleType::CallContract(account.clone()),
            &String::from_str(e, "admin"),
            None,
            signers,
            &map![e, (policy.clone(), config.into_val(e))],
        )
    })
}

fn update_params(e: &Env, threshold: u32, expected_epoch: u32) -> Val {
    SimpleThresholdUpdateParams {
        config: SimpleThresholdAccountParams { threshold },
        expected_epoch,
    }
    .into_val(e)
}

#[test]
fn update_policy_requires_only_the_signed_account_call() {
    let e = Env::default();
    let (signer, signing_key) = external_signer(&e);
    let account = e.register(SmartAccountContract, ());
    let policy = e.register(ThresholdPolicy, ());
    let rule = install_threshold_rule(&e, &account, &policy, &vec![&e, signer.clone()]);
    let policy_id = rule.policy_ids.first().unwrap();
    let params = update_params(&e, 1, 1);
    let client = SmartAccountContractClient::new(&e, &account);

    assert!(client.try_update_policy(&rule.id, &policy_id, &params).is_err());
    let invocation = contract_fn(
        &account,
        "update_policy",
        std::vec![to_scval(&e, rule.id), to_scval(&e, policy_id), to_scval(&e, params)],
    );
    let preimage = account_preimage(&e, &account, rule.id, &invocation);
    let sig_data = sign(&e, &signing_key, &preimage.digest(&e));
    e.set_auths(&[account_entry(&e, &account, &signer, sig_data, rule.id, invocation)]);
    client.update_policy(&rule.id, &policy_id, &params);

    e.as_contract(&policy, || {
        assert_eq!(simple_threshold::get_epoch(&e, rule.id, &account), 2);
    });
}

#[test]
fn update_policy_validates_against_current_signers_and_epoch() {
    let e = Env::default();
    let account = e.register(SmartAccountContract, ());
    let policy = e.register(ThresholdPolicy, ());
    let signers = vec![
        &e,
        Signer::Delegated(Address::generate(&e)),
        Signer::Delegated(Address::generate(&e)),
    ];
    let rule = install_threshold_rule(&e, &account, &policy, &signers);
    let policy_id = rule.policy_ids.first().unwrap();
    let client = SmartAccountContractClient::new(&e, &account);
    e.mock_all_auths();
    client.remove_signer(&rule.id, &rule.signer_ids.last().unwrap());

    let unreachable = update_params(&e, 2, 1);
    assert_eq!(
        client.try_update_policy(&rule.id, &policy_id, &unreachable),
        Err(Ok(Error::from_contract_error(3201))),
    );

    let reachable = update_params(&e, 1, 1);
    client.update_policy(&rule.id, &policy_id, &reachable);
    assert_eq!(
        client.try_update_policy(&rule.id, &policy_id, &reachable),
        Err(Ok(Error::from_contract_error(3204))),
    );

    e.as_contract(&policy, || {
        assert_eq!(simple_threshold::get_threshold(&e, rule.id, &account), 1);
        assert_eq!(simple_threshold::get_epoch(&e, rule.id, &account), 2);
    });
}

#[test]
fn update_policy_requires_the_policy_on_the_selected_rule() {
    let e = Env::default();
    let account = e.register(SmartAccountContract, ());
    let policy = e.register(ThresholdPolicy, ());
    let signer = Signer::Delegated(Address::generate(&e));
    let rule = install_threshold_rule(&e, &account, &policy, &vec![&e, signer.clone()]);
    let other_rule = add_rule(&e, &account, &Address::generate(&e), &signer);
    let policy_id = rule.policy_ids.first().unwrap();
    let client = SmartAccountContractClient::new(&e, &account);
    e.mock_all_auths();

    assert_eq!(
        client.try_update_policy(&other_rule, &policy_id, &update_params(&e, 1, 1)),
        Err(Ok(Error::from_contract_error(3008))),
    );
    assert_eq!(
        client.try_update_policy(&u32::MAX, &policy_id, &update_params(&e, 1, 1)),
        Err(Ok(Error::from_contract_error(3000))),
    );
}

#[test]
fn policy_without_update_export_keeps_its_existing_lifecycle() {
    let e = Env::default();
    let account = e.register(SmartAccountContract, ());
    let policy = e.register(super::signers_and_policies::MockPolicyContract, ());
    let signer = Signer::Delegated(Address::generate(&e));
    let rule_id = add_rule(&e, &account, &Address::generate(&e), &signer);
    let client = SmartAccountContractClient::new(&e, &account);
    e.mock_all_auths();

    let policy_id = client.add_policy(&rule_id, &policy, &().into_val(&e));
    assert_eq!(
        client.try_update_policy(&rule_id, &policy_id, &().into_val(&e)),
        Err(Ok(Error::from_type_and_code(ScErrorType::Context, ScErrorCode::InvalidAction))),
    );
    assert_eq!(client.get_context_rule(&rule_id).policies, vec![&e, policy]);
    client.remove_policy(&rule_id, &policy_id);
    assert!(client.get_context_rule(&rule_id).policies.is_empty());
}

#[test]
fn delegated_signer_authorizes_with_nested_auth_entry() {
    let e = Env::default();
    let delegate = e.register(ApprovingAccount, ());
    let signer = Signer::Delegated(delegate.clone());
    let (account, probe, rule_id) = register_account(&e, &signer);

    let root_invocation = ping_invocation(&e, &probe, &account);
    let preimage = account_preimage(&e, &account, rule_id, &root_invocation);

    e.set_auths(&[
        account_entry(&e, &account, &signer, Bytes::new(&e), rule_id, root_invocation),
        delegate_entry(&delegate, &account, to_scval(&e, preimage)),
    ]);

    ProbeClient::new(&e, &probe).ping(&account);
}

#[test]
fn delegated_signer_without_nested_auth_entry_fails() {
    let e = Env::default();
    let delegate = e.register(ApprovingAccount, ());
    let signer = Signer::Delegated(delegate.clone());
    let (account, probe, rule_id) = register_account(&e, &signer);

    let root_invocation = ping_invocation(&e, &probe, &account);

    e.set_auths(&[account_entry(&e, &account, &signer, Bytes::new(&e), rule_id, root_invocation)]);

    assert!(ProbeClient::new(&e, &probe).try_ping(&account).is_err());
}

#[test]
fn delegated_signer_nested_entry_with_digest_argument_fails() {
    let e = Env::default();
    let delegate = e.register(ApprovingAccount, ());
    let signer = Signer::Delegated(delegate.clone());
    let (account, probe, rule_id) = register_account(&e, &signer);

    let root_invocation = ping_invocation(&e, &probe, &account);
    let preimage = account_preimage(&e, &account, rule_id, &root_invocation);
    let digest = to_scval(&e, preimage.digest(&e));

    e.set_auths(&[
        account_entry(&e, &account, &signer, Bytes::new(&e), rule_id, root_invocation),
        delegate_entry(&delegate, &account, digest),
    ]);

    assert!(ProbeClient::new(&e, &probe).try_ping(&account).is_err());
}

#[test]
#[should_panic(expected = "Error(Contract, #3017)")]
fn mutually_delegated_signers_without_keys_fail() {
    let e = Env::default();
    let probe = e.register(Probe, ());
    let account_a = e.register(SmartAccountContract, ());
    let account_b = e.register(SmartAccountContract, ());
    let signer_a = Signer::Delegated(account_b.clone());
    let signer_b = Signer::Delegated(account_a.clone());
    let rule_a = add_rule(&e, &account_a, &probe, &signer_a);
    let rule_b = add_rule(&e, &account_b, &account_a, &signer_b);

    let root_invocation = ping_invocation(&e, &probe, &account_a);
    let preimage = account_preimage(&e, &account_a, rule_a, &root_invocation);
    let check_auth_invocation =
        contract_fn(&account_a, "__check_auth", std::vec![to_scval(&e, preimage)]);

    e.set_auths(&[
        account_entry(&e, &account_a, &signer_a, Bytes::new(&e), rule_a, root_invocation),
        account_entry(&e, &account_b, &signer_b, Bytes::new(&e), rule_b, check_auth_invocation),
    ]);

    ProbeClient::new(&e, &probe).ping(&account_a);
}

#[test]
#[should_panic(expected = "Error(Contract, #3017)")]
fn delegated_signer_invoking_account_fails() {
    let e = Env::default();
    let probe = e.register(Probe, ());
    let account = e.register(SmartAccountContract, ());
    let signer = Signer::Delegated(probe.clone());
    let rule_id = add_rule(&e, &account, &probe, &signer);

    let root_invocation = ping_invocation(&e, &probe, &account);

    e.set_auths(&[account_entry(&e, &account, &signer, Bytes::new(&e), rule_id, root_invocation)]);

    ProbeClient::new(&e, &probe).ping(&account);
}

#[test]
fn mutually_delegated_account_authorizes_with_partner_key() {
    let e = Env::default();
    let (key_signer, signing_key) = external_signer(&e);
    let probe = e.register(Probe, ());
    let account_a = e.register(SmartAccountContract, ());
    let account_b = e.register(SmartAccountContract, ());
    let signer_a = Signer::Delegated(account_b.clone());
    let rule_a = add_rule(&e, &account_a, &probe, &signer_a);
    let rule_b = add_rule(&e, &account_b, &account_a, &key_signer);
    add_rule(&e, &account_b, &probe, &Signer::Delegated(account_a.clone()));

    let root_invocation = ping_invocation(&e, &probe, &account_a);
    let preimage_a = account_preimage(&e, &account_a, rule_a, &root_invocation);
    let check_auth_invocation =
        contract_fn(&account_a, "__check_auth", std::vec![to_scval(&e, preimage_a)]);
    let preimage_b = account_preimage(&e, &account_b, rule_b, &check_auth_invocation);
    let sig_data = sign(&e, &signing_key, &preimage_b.digest(&e));

    e.set_auths(&[
        account_entry(&e, &account_a, &signer_a, Bytes::new(&e), rule_a, root_invocation),
        account_entry(&e, &account_b, &key_signer, sig_data, rule_b, check_auth_invocation),
    ]);

    ProbeClient::new(&e, &probe).ping(&account_a);
}

#[test]
fn external_signer_authorizes_by_signing_auth_digest() {
    let e = Env::default();
    let (signer, signing_key) = external_signer(&e);
    let (account, probe, rule_id) = register_account(&e, &signer);

    let root_invocation = ping_invocation(&e, &probe, &account);
    let preimage = account_preimage(&e, &account, rule_id, &root_invocation);
    let sig_data = sign(&e, &signing_key, &preimage.digest(&e));

    e.set_auths(&[account_entry(&e, &account, &signer, sig_data, rule_id, root_invocation)]);

    ProbeClient::new(&e, &probe).ping(&account);
}

#[test]
fn external_signer_signing_signature_payload_fails() {
    let e = Env::default();
    let (signer, signing_key) = external_signer(&e);
    let (account, probe, rule_id) = register_account(&e, &signer);

    let root_invocation = ping_invocation(&e, &probe, &account);
    let preimage = account_preimage(&e, &account, rule_id, &root_invocation);
    let sig_data = sign(&e, &signing_key, &preimage.signature_payload);

    e.set_auths(&[account_entry(&e, &account, &signer, sig_data, rule_id, root_invocation)]);

    assert!(ProbeClient::new(&e, &probe).try_ping(&account).is_err());
}

#[test]
fn auth_digest_matches_off_chain_encoding() {
    let e = Env::default();
    let account = e.register(SmartAccountContract, ());
    let preimage = AuthDigestPreimage {
        account: account.clone(),
        signature_payload: BytesN::from_array(&e, &[7u8; 32]),
        context_rule_ids: vec![&e, 0, 1],
    };

    let scval = to_scval(&e, preimage.clone());
    let ScVal::Map(Some(map)) = &scval else { panic!("preimage must encode as a map") };
    let keys: std::vec::Vec<ScVal> = map.iter().map(|entry| entry.key.clone()).collect();
    assert_eq!(
        keys,
        std::vec![
            ScVal::Symbol("account".try_into().unwrap()),
            ScVal::Symbol("context_rule_ids".try_into().unwrap()),
            ScVal::Symbol("signature_payload".try_into().unwrap()),
        ]
    );

    let xdr = scval.to_xdr(Limits::none()).unwrap();
    let expected = e.crypto().sha256(&Bytes::from_slice(&e, &xdr)).to_bytes();
    assert_eq!(SmartAccountContractClient::new(&e, &account).auth_digest(&preimage), expected);
}
