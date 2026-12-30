extern crate std;

use soroban_sdk::{
    contract, contractimpl, contracttype,
    testutils::{Address as _, MockAuth, MockAuthInvoke},
    token::StellarAssetClient,
    xdr::ToXdr,
    Address, Bytes, BytesN, Env, Error, IntoVal, Symbol, Val, Vec,
};
use stellar_access::access_control::AccessControlError;
use stellar_confidential::{
    auditor::{storage as auditor_storage, AuditorStorageKey},
    compliance::{
        storage::{recover_approval_args, transfer_approval_args},
        ClawbackData, ComplianceConfig, ComplianceError, PermissionedConfig, Policy, RecoverData,
        RecoverPayload,
    },
    verifier::{CircuitType, ConfidentialVerifier},
    RegisterData, RegisterPayload, TransferData, TransferPayload,
};
use stellar_contract_utils::crypto::grumpkin::Grumpkin;

use crate::contract::{PermissionedTokenContract, PermissionedTokenContractClient};

const AUDITOR_ID: u32 = 0;

// ################## MOCK CONTRACTS ##################

#[contract]
struct MockVerifier;

#[contractimpl(contracttrait)]
impl ConfidentialVerifier for MockVerifier {
    fn register_verification_key(_e: &Env, _ct: CircuitType, _vk: Bytes, _op: Address) {}

    fn update_verification_key(_e: &Env, _ct: CircuitType, _vk: Bytes, _op: Address) {}

    fn verify_proof(_e: &Env, _ct: CircuitType, _pi: Bytes, _proof: Bytes) -> bool {
        true
    }
}

/// Stands in for the auditor registry. The token only reads keys through
/// `get_key`, so the mock writes them directly, without the registry's
/// auditor binding and proof of possession.
#[contract]
struct MockAuditor;

#[contractimpl]
impl MockAuditor {
    pub fn set_key(e: &Env, auditor_id: u32, point: BytesN<64>) {
        e.storage().persistent().set(&AuditorStorageKey::Key(auditor_id), &point);
    }

    pub fn get_key(e: &Env, auditor_id: u32) -> BytesN<64> {
        auditor_storage::get_key(e, auditor_id)
    }
}

#[contracttype]
enum MockAllowlistKey {
    Allowed(Address),
}

/// Stands in for the identity policy of a regulated deployment: an
/// allowlist of verified investors.
#[contract]
struct MockAllowlist;

#[contractimpl]
impl MockAllowlist {
    pub fn allow(e: &Env, account: Address) {
        e.storage().persistent().set(&MockAllowlistKey::Allowed(account), &());
    }
}

#[contractimpl]
impl Policy for MockAllowlist {
    fn is_authorized(e: Env, account: Address, _token: Address) -> bool {
        e.storage().persistent().has(&MockAllowlistKey::Allowed(account))
    }
}

// ################## SETUP ##################

struct Harness<'a> {
    e: Env,
    sac: StellarAssetClient<'a>,
    token: PermissionedTokenContractClient<'a>,
    allowlist: MockAllowlistClient<'a>,
    admin: Address,
    freezer: Address,
    config_manager: Address,
    clawback: Address,
    treasury: Address,
}

fn setup<'a>(approver: Option<Address>) -> Harness<'a> {
    let e = Env::default();
    e.mock_all_auths();
    deploy(e, approver)
}

fn deploy<'a>(e: Env, approver: Option<Address>) -> Harness<'a> {
    let sac = e.register_stellar_asset_contract_v2(Address::generate(&e));
    let sac = StellarAssetClient::new(&e, &sac.address());

    let verifier = e.register(MockVerifier, ());
    let auditor = e.register(MockAuditor, ());
    MockAuditorClient::new(&e, &auditor).set_key(&AUDITOR_ID, &Grumpkin::generator(&e));
    let allowlist = MockAllowlistClient::new(&e, &e.register(MockAllowlist, ()));

    let admin = Address::generate(&e);
    let address = e.register(
        PermissionedTokenContract,
        (
            admin.clone(),
            sac.address.clone(),
            verifier,
            auditor,
            ComplianceConfig { policy: Some(allowlist.address.clone()), sac_passthrough: false },
            AUDITOR_ID,
            approver,
        ),
    );
    let token = PermissionedTokenContractClient::new(&e, &address);

    let freezer = Address::generate(&e);
    let config_manager = Address::generate(&e);
    let clawback = Address::generate(&e);
    token.grant_role(&freezer, &Symbol::new(&e, "freezer"), &admin);
    token.grant_role(&config_manager, &Symbol::new(&e, "config_manager"), &admin);
    token.grant_role(&clawback, &Symbol::new(&e, "clawback"), &admin);

    let treasury = Address::generate(&e);
    Harness { e, sac, token, allowlist, admin, freezer, config_manager, clawback, treasury }
}

impl Harness<'_> {
    /// Onboards `account`: allowlists it and registers its confidential
    /// account under the designated auditor.
    fn onboard(&self, account: &Address) {
        self.allowlist.allow(account);
        self.token.register(account, &AUDITOR_ID, &register_data(&self.e));
    }

    fn investor(&self) -> Address {
        let a = Address::generate(&self.e);
        self.onboard(&a);
        a
    }

    /// The issuance flow: mint to the treasury, deposit, merge.
    fn issue_to_treasury(&self, amount: i128) {
        self.onboard(&self.treasury);
        self.sac.mint(&self.treasury, &amount);
        self.token.deposit(&self.treasury, &self.treasury, &amount);
        self.token.merge(&self.treasury);
    }
}

fn field(e: &Env, byte: u8) -> BytesN<32> {
    let mut b = [0u8; 32];
    b[31] = byte;
    BytesN::from_array(e, &b)
}

fn register_data(e: &Env) -> Bytes {
    RegisterData {
        payload: RegisterPayload { y: Grumpkin::generator(e), pvk: Grumpkin::generator(e) },
        proof: Bytes::new(e),
    }
    .to_xdr(e)
}

fn transfer_payload(e: &Env) -> TransferPayload {
    TransferPayload {
        c_spend_new: Grumpkin::generator(e),
        c_transfer: Grumpkin::generator(e),
        r_e_point: Grumpkin::generator(e),
        v_tilde: field(e, 1),
        b_tilde: field(e, 2),
        sigma: field(e, 3),
        v_tilde_aud_r: field(e, 4),
        r_tilde_aud_r: field(e, 5),
        v_tilde_aud_s: field(e, 6),
        b_tilde_aud_s: field(e, 7),
        r_tilde_aud_s: field(e, 8),
    }
}

fn transfer_data(e: &Env) -> Bytes {
    TransferData { payload: transfer_payload(e), proof: Bytes::new(e) }.to_xdr(e)
}

fn proof_data(e: &Env) -> Bytes {
    ClawbackData { proof: Bytes::new(e) }.to_xdr(e)
}

fn g_times(e: &Env, n: u128) -> BytesN<64> {
    Grumpkin::mul(e, &Grumpkin::generator(e), n)
}

fn recover_payload(e: &Env) -> RecoverPayload {
    RecoverPayload {
        c_transfer: g_times(e, 300),
        r_e_point: Grumpkin::generator(e),
        v_tilde: field(e, 1),
        sigma: field(e, 2),
        v_tilde_aud_r: field(e, 3),
        r_tilde_aud_r: field(e, 4),
    }
}

fn recover_data(e: &Env) -> Bytes {
    RecoverData { payload: recover_payload(e), proof: Bytes::new(e) }.to_xdr(e)
}

fn contract_error(code: u32) -> Error {
    Error::from_contract_error(code)
}

// ################## CONSTRUCTION ##################

#[test]
fn constructor_writes_both_configurations() {
    let h = setup(None);
    assert_eq!(
        h.token.permissioned_config(),
        Some(PermissionedConfig { auditor_id: AUDITOR_ID, approver: None })
    );
    assert!(h.token.compliance_config().is_some());
}

#[test]
#[should_panic(expected = "Error(Contract, #3612)")]
fn constructor_rejects_missing_eligibility_gate() {
    let e = Env::default();
    e.mock_all_auths();
    let sac = e.register_stellar_asset_contract_v2(Address::generate(&e));
    let auditor = e.register(MockAuditor, ());
    MockAuditorClient::new(&e, &auditor).set_key(&AUDITOR_ID, &Grumpkin::generator(&e));
    e.register(
        PermissionedTokenContract,
        (
            Address::generate(&e),
            sac.address(),
            e.register(MockVerifier, ()),
            auditor,
            ComplianceConfig { policy: None, sac_passthrough: false },
            AUDITOR_ID,
            None::<Address>,
        ),
    );
}

// ################## ROLES ##################

#[test]
fn permissioned_entry_points_require_their_roles() {
    let h = setup(None);
    let outsider = Address::generate(&h.e);
    let unauthorized = Error::from_contract_error(AccessControlError::Unauthorized as u32);

    assert_eq!(
        h.token.try_set_permissioned_config(&AUDITOR_ID, &None, &outsider).unwrap_err().unwrap(),
        unauthorized
    );
    // A role does not extend to another duty.
    assert_eq!(
        h.token.try_set_permissioned_config(&AUDITOR_ID, &None, &h.freezer).unwrap_err().unwrap(),
        unauthorized
    );
    let (a, b) = (h.investor(), h.investor());
    assert_eq!(
        h.token.try_recover(&a, &b, &recover_data(&h.e), &outsider).unwrap_err().unwrap(),
        unauthorized
    );
    assert_eq!(
        h.token.try_recover(&a, &b, &recover_data(&h.e), &h.config_manager).unwrap_err().unwrap(),
        unauthorized
    );
}

#[test]
fn compliance_entry_points_require_their_roles() {
    let h = setup(None);
    let outsider = Address::generate(&h.e);
    let account = h.investor();
    let unauthorized = Error::from_contract_error(AccessControlError::Unauthorized as u32);
    let config = h.token.compliance_config().unwrap();

    assert_eq!(h.token.try_freeze(&account, &outsider).unwrap_err().unwrap(), unauthorized);
    assert_eq!(h.token.try_unfreeze(&account, &outsider).unwrap_err().unwrap(), unauthorized);
    assert_eq!(
        h.token.try_set_compliance_config(&config, &outsider).unwrap_err().unwrap(),
        unauthorized
    );
    assert_eq!(
        h.token
            .try_clawback(&account, &1, &outsider, &proof_data(&h.e), &outsider)
            .unwrap_err()
            .unwrap(),
        unauthorized
    );
    assert_eq!(
        h.token.try_force_revoke_spender(&account, &outsider, &outsider).unwrap_err().unwrap(),
        unauthorized
    );
    // The config_manager role does not carry the clawback duty.
    assert_eq!(
        h.token
            .try_clawback(&account, &1, &outsider, &proof_data(&h.e), &h.config_manager)
            .unwrap_err()
            .unwrap(),
        unauthorized
    );
}

#[test]
fn freeze_clawback_and_unfreeze_by_their_roles() {
    let h = setup(None);
    let account = h.investor();
    let destination = h.investor();
    h.sac.mint(&account, &100);
    h.token.deposit(&account, &account, &100);

    h.token.freeze(&account, &h.freezer);
    assert!(h.token.is_frozen(&account));
    h.token.clawback(&account, &40, &destination, &proof_data(&h.e), &h.clawback);
    assert_eq!(
        h.token.confidential_balance(&account).spendable_commitment,
        Grumpkin::mul(&h.e, &Grumpkin::generator(&h.e), 60)
    );
    assert_eq!(h.sac.balance(&destination), 40);
    h.token.unfreeze(&account, &h.freezer);
    assert!(!h.token.is_frozen(&account));
}

#[test]
fn config_manager_changes_the_policy() {
    let h = setup(None);
    let config =
        ComplianceConfig { policy: Some(h.allowlist.address.clone()), sac_passthrough: true };
    h.token.set_compliance_config(&config, &h.config_manager);
    assert_eq!(h.token.compliance_config(), Some(config));
}

#[test]
fn config_manager_cannot_drop_the_eligibility_gate() {
    let h = setup(None);
    let before = h.token.compliance_config();
    let open = ComplianceConfig { policy: None, sac_passthrough: false };
    assert_eq!(
        h.token.try_set_compliance_config(&open, &h.config_manager).unwrap_err().unwrap(),
        Error::from_contract_error(ComplianceError::EligibilityRequired as u32)
    );
    assert_eq!(h.token.compliance_config(), before);
}

#[test]
fn config_manager_rotates_the_approver() {
    let h = setup(None);
    let approver = Address::generate(&h.e);
    h.token.set_permissioned_config(&AUDITOR_ID, &Some(approver.clone()), &h.config_manager);
    assert_eq!(
        h.token.permissioned_config(),
        Some(PermissionedConfig { auditor_id: AUDITOR_ID, approver: Some(approver) })
    );
}

#[test]
fn designated_auditor_cannot_be_changed() {
    let h = setup(None);
    assert_eq!(
        h.token.try_set_permissioned_config(&7, &None, &h.config_manager).unwrap_err().unwrap(),
        contract_error(ComplianceError::AuditorAlreadySet as u32)
    );
}

// ################## MONITOR AND REMEDIATE ##################

#[test]
fn issuance_and_transfer_between_verified_investors() {
    let h = setup(None);
    h.issue_to_treasury(1_000);
    let alice = h.investor();

    h.token.confidential_transfer(&h.treasury, &alice, &transfer_data(&h.e));

    assert_eq!(
        h.token.confidential_balance(&alice).receiving_commitment,
        Grumpkin::generator(&h.e)
    );
}

#[test]
fn unverified_address_cannot_register_or_receive() {
    let h = setup(None);
    h.issue_to_treasury(1_000);
    let stranger = Address::generate(&h.e);

    assert_eq!(
        h.token.try_register(&stranger, &AUDITOR_ID, &register_data(&h.e)).unwrap_err().unwrap(),
        contract_error(ComplianceError::NotAuthorizedByPolicy as u32)
    );
    assert_eq!(
        h.token
            .try_confidential_transfer(&h.treasury, &stranger, &transfer_data(&h.e))
            .unwrap_err()
            .unwrap(),
        contract_error(ComplianceError::NotAuthorizedByPolicy as u32)
    );
}

#[test]
fn registration_under_another_auditor_is_rejected() {
    let h = setup(None);
    let alice = Address::generate(&h.e);
    h.allowlist.allow(&alice);
    assert_eq!(
        h.token.try_register(&alice, &1, &register_data(&h.e)).unwrap_err().unwrap(),
        contract_error(ComplianceError::AuditorNotAllowed as u32)
    );
}

#[test]
fn recovery_requires_an_approver() {
    let h = setup(None);
    let lost = h.investor();
    let fresh = h.investor();
    h.token.freeze(&lost, &h.freezer);
    assert_eq!(
        h.token.try_recover(&lost, &fresh, &recover_data(&h.e), &h.clawback).unwrap_err().unwrap(),
        contract_error(ComplianceError::RecoveryRequiresApprover as u32)
    );
}

// ################## APPROVAL GATE ##################

/// Submits `confidential_transfer(treasury, to, data)` with the treasury's
/// authorization and, when `approved`, the approver's authorization over the
/// approval arguments.
fn submit_transfer(h: &Harness, approver: &Address, to: &Address, approved: bool) {
    let e = &h.e;
    let data = transfer_data(e);
    let sender = MockAuthInvoke {
        contract: &h.token.address,
        fn_name: "confidential_transfer",
        args: (h.treasury.clone(), to.clone(), data.clone()).into_val(e),
        sub_invokes: &[],
    };
    let approval_args = e.as_contract(&h.token.address, || {
        transfer_approval_args(e, &h.treasury, to, &transfer_payload(e))
    });
    let approval = MockAuthInvoke {
        contract: &h.token.address,
        fn_name: "confidential_transfer",
        args: approval_args,
        sub_invokes: &[],
    };
    if approved {
        h.token
            .mock_auths(&[
                MockAuth { address: &h.treasury, invoke: &sender },
                MockAuth { address: approver, invoke: &approval },
            ])
            .confidential_transfer(&h.treasury, to, &data);
    } else {
        h.token
            .mock_auths(&[MockAuth { address: &h.treasury, invoke: &sender }])
            .confidential_transfer(&h.treasury, to, &data);
    }
}

fn approved_deployment<'a>() -> (Harness<'a>, Address, Address) {
    let e = Env::default();
    e.mock_all_auths();
    let approver = Address::generate(&e);
    let h = deploy(e, Some(approver.clone()));
    h.issue_to_treasury(1_000);
    let alice = h.investor();
    (h, approver, alice)
}

#[test]
fn transfer_settles_with_the_approver_authorization() {
    let (h, approver, alice) = approved_deployment();
    submit_transfer(&h, &approver, &alice, true);
    assert_eq!(
        h.token.confidential_balance(&alice).receiving_commitment,
        Grumpkin::generator(&h.e)
    );
}

#[test]
#[should_panic(expected = "Error(Auth, InvalidAction)")]
fn transfer_fails_without_the_approver_authorization() {
    let (h, approver, alice) = approved_deployment();
    submit_transfer(&h, &approver, &alice, false);
}

#[test]
#[should_panic(expected = "Error(Auth, InvalidAction)")]
fn approval_is_suspended_while_the_approver_is_replaced() {
    let (h, approver, alice) = approved_deployment();
    let e = &h.e;
    // The current approver signs the approval...
    let stale_args = e.as_contract(&h.token.address, || {
        transfer_approval_args(e, &h.treasury, &alice, &transfer_payload(e))
    });
    // ...and the issuer replaces the approver before it is used.
    h.token.set_permissioned_config(&AUDITOR_ID, &Some(Address::generate(e)), &h.config_manager);

    let data = transfer_data(e);
    let sender = MockAuthInvoke {
        contract: &h.token.address,
        fn_name: "confidential_transfer",
        args: (h.treasury.clone(), alice.clone(), data.clone()).into_val(e),
        sub_invokes: &[],
    };
    let approval = MockAuthInvoke {
        contract: &h.token.address,
        fn_name: "confidential_transfer",
        args: stale_args,
        sub_invokes: &[],
    };
    h.token
        .mock_auths(&[
            MockAuth { address: &h.treasury, invoke: &sender },
            MockAuth { address: &approver, invoke: &approval },
        ])
        .confidential_transfer(&h.treasury, &alice, &data);
}

/// Submits `recover(lost, fresh, data)` with the clawback holder's
/// authorization and the approver's authorization over `approval_args`.
fn submit_recover(
    h: &Harness,
    approver: &Address,
    lost: &Address,
    fresh: &Address,
    approval_args: Vec<Val>,
) {
    let e = &h.e;
    let data = recover_data(e);
    let operator = MockAuthInvoke {
        contract: &h.token.address,
        fn_name: "recover",
        args: (lost.clone(), fresh.clone(), data.clone(), h.clawback.clone()).into_val(e),
        sub_invokes: &[],
    };
    let approval = MockAuthInvoke {
        contract: &h.token.address,
        fn_name: "recover",
        args: approval_args,
        sub_invokes: &[],
    };
    h.token
        .mock_auths(&[
            MockAuth { address: &h.clawback, invoke: &operator },
            MockAuth { address: approver, invoke: &approval },
        ])
        .recover(lost, fresh, &data, &h.clawback);
}

#[test]
fn lost_account_is_recovered_without_revealing_the_amount() {
    let (h, approver, lost) = approved_deployment();
    h.sac.mint(&lost, &300);
    h.token.deposit(&lost, &lost, &300);
    h.token.merge(&lost);
    let fresh = h.investor();

    h.token.freeze(&lost, &h.freezer);
    let args = h.e.as_contract(&h.token.address, || {
        recover_approval_args(&h.e, &lost, &fresh, &recover_payload(&h.e))
    });
    submit_recover(&h, &approver, &lost, &fresh, args);

    assert_eq!(h.token.confidential_balance(&lost).spendable_commitment, Grumpkin::identity(&h.e));
    assert_eq!(h.token.confidential_balance(&lost).receiving_commitment, Grumpkin::identity(&h.e));
    assert_eq!(h.token.confidential_balance(&fresh).receiving_commitment, g_times(&h.e, 300));
    // No underlying moves.
    assert_eq!(h.sac.balance(&h.token.address), 1_300);
}

#[test]
#[should_panic(expected = "Error(Auth, InvalidAction)")]
fn recovery_approval_for_another_account_fails() {
    let (h, approver, lost) = approved_deployment();
    let fresh = h.investor();
    let other = h.investor();
    h.token.freeze(&lost, &h.freezer);
    let args = h.e.as_contract(&h.token.address, || {
        recover_approval_args(&h.e, &lost, &other, &recover_payload(&h.e))
    });
    submit_recover(&h, &approver, &lost, &fresh, args);
}

#[test]
fn approver_holding_the_clawback_role_cannot_recover_alone() {
    let (h, approver, lost) = approved_deployment();
    let e = &h.e;
    h.token.grant_role(&approver, &Symbol::new(e, "clawback"), &h.admin);
    let fresh = h.investor();
    h.token.freeze(&lost, &h.freezer);

    let data = recover_data(e);
    let operator = MockAuthInvoke {
        contract: &h.token.address,
        fn_name: "recover",
        args: (lost.clone(), fresh.clone(), data.clone(), approver.clone()).into_val(e),
        sub_invokes: &[],
    };
    let approval = MockAuthInvoke {
        contract: &h.token.address,
        fn_name: "recover",
        args: e.as_contract(&h.token.address, || {
            recover_approval_args(e, &lost, &fresh, &recover_payload(e))
        }),
        sub_invokes: &[],
    };
    let res = h
        .token
        .mock_auths(&[
            MockAuth { address: &approver, invoke: &operator },
            MockAuth { address: &approver, invoke: &approval },
        ])
        .try_recover(&lost, &fresh, &data, &approver);
    assert_eq!(res.unwrap_err().unwrap(), contract_error(ComplianceError::ApproverIsParty as u32));
}

#[test]
fn admin_is_not_the_approver() {
    // The access-control admin, which grants every role, does not satisfy the
    // approval gate.
    let (h, _approver, alice) = approved_deployment();
    let e = &h.e;
    let data = transfer_data(e);
    let sender = MockAuthInvoke {
        contract: &h.token.address,
        fn_name: "confidential_transfer",
        args: (h.treasury.clone(), alice.clone(), data.clone()).into_val(e),
        sub_invokes: &[],
    };
    let approval_args = e.as_contract(&h.token.address, || {
        transfer_approval_args(e, &h.treasury, &alice, &transfer_payload(e))
    });
    let forged = MockAuthInvoke {
        contract: &h.token.address,
        fn_name: "confidential_transfer",
        args: approval_args,
        sub_invokes: &[],
    };
    let res = h
        .token
        .mock_auths(&[
            MockAuth { address: &h.treasury, invoke: &sender },
            MockAuth { address: &h.admin, invoke: &forged },
        ])
        .try_confidential_transfer(&h.treasury, &alice, &data);
    assert!(res.is_err());
}

// ################## BRANCH COVERAGE ##################

/// Asserts that `f` aborts on the host's authorization check. A `try_`
/// client call reports every host error as `Error(Context, InvalidAction)`,
/// so the panic message is inspected instead.
fn assert_auth_failure(case: &str, f: impl FnOnce()) {
    let payload = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
        .expect_err(&std::format!("{case}: the call succeeded"));
    let message = payload
        .downcast_ref::<std::string::String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| std::string::String::from(*s)))
        .unwrap_or_default();
    assert!(message.contains("Error(Auth, InvalidAction)"), "{case}: {message}");
}

// Pins branch: #[only_role] entry points / the operator holds the role but
//   did not sign / Error(Auth, InvalidAction); nothing changes
#[test]
fn role_holders_must_authorize() {
    let h = setup(None);
    let a = h.investor();
    let b = h.investor();
    h.token.freeze(&a, &h.freezer);
    let config =
        ComplianceConfig { policy: Some(h.allowlist.address.clone()), sac_passthrough: true };
    let unsigned = h.token.mock_auths(&[]);

    assert_auth_failure("freeze", || unsigned.freeze(&b, &h.freezer));
    assert_auth_failure("unfreeze", || unsigned.unfreeze(&a, &h.freezer));
    assert_auth_failure("set_compliance_config", || {
        unsigned.set_compliance_config(&config, &h.config_manager)
    });
    assert_auth_failure("set_permissioned_config", || {
        unsigned.set_permissioned_config(&AUDITOR_ID, &None, &h.config_manager)
    });
    assert_auth_failure("clawback", || {
        unsigned.clawback(&a, &1, &b, &proof_data(&h.e), &h.clawback)
    });
    assert_auth_failure("force_revoke_spender", || {
        unsigned.force_revoke_spender(&a, &b, &h.clawback)
    });
    assert_auth_failure("recover", || unsigned.recover(&a, &b, &recover_data(&h.e), &h.clawback));

    h.e.mock_all_auths();
    assert!(h.token.is_frozen(&a));
    assert!(!h.token.is_frozen(&b));
}

// Pins branch: ConfidentialToken entry points of the example / the
//   account is frozen / AccountFrozen #3601 until the freezer unfreezes it,
//   the `ConfidentialClawback` deployment obligation stated in contract.rs
#[test]
fn frozen_investor_is_immobile_until_unfrozen() {
    let h = setup(None);
    h.issue_to_treasury(1_000);
    let alice = h.investor();
    let frozen = contract_error(ComplianceError::AccountFrozen as u32);

    h.token.freeze(&h.treasury, &h.freezer);
    assert!(h.token.is_frozen(&h.treasury));
    assert_eq!(
        h.token
            .try_confidential_transfer(&h.treasury, &alice, &transfer_data(&h.e))
            .unwrap_err()
            .unwrap(),
        frozen
    );
    assert_eq!(h.token.try_merge(&h.treasury).unwrap_err().unwrap(), frozen);
    // A frozen account cannot be credited either.
    h.sac.mint(&alice, &10);
    assert_eq!(h.token.try_deposit(&alice, &h.treasury, &10).unwrap_err().unwrap(), frozen);

    h.token.unfreeze(&h.treasury, &h.freezer);
    assert!(!h.token.is_frozen(&h.treasury));
    h.token.confidential_transfer(&h.treasury, &alice, &transfer_data(&h.e));
    assert_eq!(
        h.token.confidential_balance(&alice).receiving_commitment,
        Grumpkin::generator(&h.e)
    );
}

// Pins branch: force_revoke_spender / operator holds `clawback` / the role
//   guard passes and the library is reached (DelegationNotFound #3504)
#[test]
fn clawback_role_reaches_force_revoke_spender() {
    let h = setup(None);
    let target = h.investor();
    let spender = h.investor();
    h.token.freeze(&target, &h.freezer);
    assert_eq!(
        h.token.try_force_revoke_spender(&target, &spender, &h.clawback).unwrap_err().unwrap(),
        contract_error(3504) // ConfidentialTokenError::DelegationNotFound
    );
}

// Pins branch: __constructor / auditor_id not in the registry /
//   AuditorNotRegistered #3301
#[test]
#[should_panic(expected = "Error(Contract, #3301)")] // AuditorError::AuditorNotRegistered
fn constructor_rejects_unregistered_auditor() {
    let e = Env::default();
    e.mock_all_auths();
    let sac = e.register_stellar_asset_contract_v2(Address::generate(&e));
    let allowlist = e.register(MockAllowlist, ());
    e.register(
        PermissionedTokenContract,
        (
            Address::generate(&e),
            sac.address(),
            e.register(MockVerifier, ()),
            e.register(MockAuditor, ()),
            ComplianceConfig { policy: Some(allowlist), sac_passthrough: false },
            AUDITOR_ID,
            None::<Address>,
        ),
    );
}

// Pins branch: __constructor / approver Some / both configurations are
//   stored exactly, the admin is set, holds none of the three roles and
//   cannot call a guarded entry point
#[test]
fn constructor_stores_the_approver_and_grants_no_role() {
    let e = Env::default();
    e.mock_all_auths();
    let approver = Address::generate(&e);
    let h = deploy(e, Some(approver.clone()));
    let unauthorized = Error::from_contract_error(AccessControlError::Unauthorized as u32);

    assert_eq!(
        h.token.permissioned_config(),
        Some(PermissionedConfig { auditor_id: AUDITOR_ID, approver: Some(approver) })
    );
    assert_eq!(
        h.token.compliance_config(),
        Some(ComplianceConfig {
            policy: Some(h.allowlist.address.clone()),
            sac_passthrough: false
        })
    );
    assert_eq!(h.token.get_admin(), Some(h.admin.clone()));
    for role in ["freezer", "config_manager", "clawback"] {
        assert_eq!(h.token.has_role(&h.admin, &Symbol::new(&h.e, role)), None, "{role}");
    }
    assert_eq!(h.token.try_freeze(&h.treasury, &h.admin).unwrap_err().unwrap(), unauthorized);
    assert_eq!(
        h.token.try_set_permissioned_config(&AUDITOR_ID, &None, &h.admin).unwrap_err().unwrap(),
        unauthorized
    );
}
