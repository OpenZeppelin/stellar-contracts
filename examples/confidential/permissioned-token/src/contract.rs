//! # Permissioned Confidential Token Example
//!
//! A [`ConfidentialToken`] wired with the permissioned profile of the
//! compliance extension
//! (`packages/confidential/docs/compliance.md#permissioned-profile`).
//! `type Hooks = PermissionedHooks` rejects every operation until the
//! deployment is configured, restricts accounts to the designated auditor,
//! runs the freeze, policy, and SAC gates on the parties of every operation
//! (with two exceptions: registration skips the freeze gate and
//! `revoke_spender` does not gate the spender), and — when an approver is
//! configured — requires its authorization for deposits and transfers. The
//! contract implements [`ConfidentialCompliance`], [`ConfidentialClawback`] and
//! [`ConfidentialPermissioned`] on top. `recover`, which moves a frozen
//! account's whole balance into a new account with the amount kept out of the
//! public inputs, requires an approver.
//!
//! Wiring [`PermissionedHooks`] is what satisfies the deployment obligation of
//! [`ConfidentialClawback`]: a frozen account cannot move its balance between
//! the construction and the submission of a clawback proof.
//!
//! Admin authority follows the separation of duties in
//! `packages/confidential/docs/compliance.md#admin-authority`, with one
//! `access_control` role per duty:
//!
//! | Role | Entry points |
//! |:---|:---|
//! | `freezer` | `freeze`, `unfreeze` |
//! | `config_manager` | `set_compliance_config`, `set_permissioned_config` |
//! | `clawback` | `clawback`, `force_revoke_spender`, `recover` |
//!
//! The constructor grants none of them; the admin grants each role after
//! deployment. The approver is not a role: it is the address set through
//! `set_permissioned_config`, and it must not be the sender, recipient, or
//! spender of an operation it approves, nor the operator of a `recover`.
//!
//! `clawback` takes a proof whose witness includes the auditor's secret key.
//! Do not use it on a public network before the verifier accepts
//! zero-knowledge proofs (`packages/confidential/README.md`).
use soroban_sdk::{contract, contractimpl, Address, Bytes, Env, Symbol, Vec};
use stellar_access::access_control::{self as access_control, AccessControl};
use stellar_confidential::{
    compliance::{
        storage as compliance, ClawbackData, ComplianceConfig, ConfidentialClawback,
        ConfidentialCompliance, ConfidentialPermissioned, PermissionedConfig, PermissionedHooks,
        RecoverData,
    },
    storage as confidential, ConfidentialAccount, ConfidentialToken, SpenderDelegation,
};
use stellar_macros::only_role;

#[contract]
pub struct PermissionedTokenContract;

#[contractimpl]
impl PermissionedTokenContract {
    /// Binds the token to its underlying asset and registries, sets the
    /// access-control admin, and writes both configurations.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `admin` - The access-control admin, which grants the `freezer`,
    ///   `config_manager`, and `clawback` roles.
    /// * `underlying_asset` - The SEP-41 token backing confidential balances.
    /// * `verifier` - The confidential verifier registry.
    /// * `auditor` - The confidential auditor registry.
    /// * `compliance` - The initial compliance configuration. It must keep an
    ///   eligibility gate: a policy, SAC passthrough, or both. Passthrough is
    ///   an effective gate only over a credit asset whose issuer sets
    ///   `AUTH_REQUIRED`, which the constructor does not check.
    /// * `auditor_id` - The designated auditor every account binds to. It
    ///   cannot be changed afterwards.
    /// * `approver` - The address whose authorization deposits, transfers and
    ///   recoveries additionally require, or `None`.
    ///
    /// # Errors
    ///
    /// * refer to [`compliance::set_permissioned_config`] errors.
    #[allow(clippy::too_many_arguments)]
    pub fn __constructor(
        e: &Env,
        admin: Address,
        underlying_asset: Address,
        verifier: Address,
        auditor: Address,
        compliance: ComplianceConfig,
        auditor_id: u32,
        approver: Option<Address>,
    ) {
        confidential::set_underlying_asset(e, &underlying_asset);
        confidential::set_verifier(e, &verifier);
        confidential::set_auditor(e, &auditor);
        confidential::set_address_as_field_element(e);
        access_control::set_admin(e, &admin);
        compliance::set_compliance_config(e, &compliance);
        compliance::set_permissioned_config(e, auditor_id, &approver);
    }
}

#[contractimpl(contracttrait)]
impl ConfidentialToken for PermissionedTokenContract {
    type Hooks = PermissionedHooks;
}

#[contractimpl(contracttrait)]
impl ConfidentialCompliance for PermissionedTokenContract {
    #[only_role(operator, "freezer")]
    fn freeze(e: &Env, account: Address, operator: Address) {
        compliance::freeze(e, &account);
    }

    #[only_role(operator, "freezer")]
    fn unfreeze(e: &Env, account: Address, operator: Address) {
        compliance::unfreeze(e, &account);
    }

    #[only_role(operator, "config_manager")]
    fn set_compliance_config(e: &Env, config: ComplianceConfig, operator: Address) {
        compliance::set_compliance_config(e, &config);
    }
}

#[contractimpl(contracttrait)]
impl ConfidentialPermissioned for PermissionedTokenContract {
    #[only_role(operator, "config_manager")]
    fn set_permissioned_config(
        e: &Env,
        auditor_id: u32,
        approver: Option<Address>,
        operator: Address,
    ) {
        compliance::set_permissioned_config(e, auditor_id, &approver);
    }

    #[only_role(operator, "clawback")]
    fn recover(e: &Env, from: Address, to: Address, data: Bytes, operator: Address) {
        let decoded: RecoverData = confidential::decode_data(e, &data);
        compliance::recover(e, &from, &to, &decoded.payload, &decoded.proof, &operator);
    }
}

#[contractimpl(contracttrait)]
impl ConfidentialClawback for PermissionedTokenContract {
    #[only_role(operator, "clawback")]
    fn clawback(
        e: &Env,
        account: Address,
        amount: i128,
        destination: Option<Address>,
        data: Bytes,
        operator: Address,
    ) {
        let decoded: ClawbackData = confidential::decode_data(e, &data);
        compliance::clawback(e, &account, amount, &destination, &decoded.proof);
    }

    #[only_role(operator, "clawback")]
    fn force_revoke_spender(e: &Env, account: Address, spender: Address, operator: Address) {
        compliance::force_revoke_spender(e, &account, &spender);
    }
}

#[contractimpl(contracttrait)]
impl AccessControl for PermissionedTokenContract {}
