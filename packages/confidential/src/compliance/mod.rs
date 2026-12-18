//! # Confidential Token Compliance Extension
//!
//! Deployer-configurable controls layered on top of the [`ConfidentialToken`]:
//! per-account freezing, SAC `authorized()` passthrough, a pluggable external
//! authorization policy, and opt-in seizure. See `docs/compliance.md` for the
//! specification.
//!
//! ## Surface
//!
//! 1. [`ComplianceHooks`] — a ready-made [`Hooks`] implementation that checks
//!    every token entry point against the active configuration. Wire it as
//!    `type Hooks = ComplianceHooks;` on a contract that implements
//!    [`ConfidentialToken`].
//! 2. [`ConfidentialCompliance`] — the admin-facing trait: freeze, unfreeze,
//!    and configuration rotation.
//! 3. [`ConfidentialClawback`] — the seizure trait, opt-in outside the
//!    permissioned profile. A deployment that does not implement it keeps
//!    freeze and policy checks but has no seizure capability.
//! 4. [`Policy`] — the cross-contract interface for an external allowlist /
//!    denylist / KYC / sanctions registry.
//! 5. Storage helpers in [`storage`].
//!
//! ## Permissioned profile
//!
//! A regulated deployment wires [`PermissionedHooks`] instead of
//! [`ComplianceHooks`] and implements [`ConfidentialClawback`] and
//! [`ConfidentialPermissioned`]. The profile adds a designated auditor every
//! account must bind to, an optional approver whose authorization deposits and
//! transfers additionally require, and the recovery of a frozen account's whole
//! balance into another account without revealing it. See
//! `docs/compliance.md#permissioned-profile`.
//!
//! Deployments that never write a configuration pay one instance-storage read
//! per operation: [`ComplianceHooks`] returns early when
//! [`storage::compliance_config`] is `None`.

pub mod storage;

#[cfg(test)]
mod test;

use soroban_sdk::{
    contractclient, contracterror, contractevent, contracttrait, panic_with_error, Address, Bytes,
    BytesN, Env,
};
pub use storage::{
    ClawbackData, ComplianceConfig, ComplianceStorageKey, PermissionedConfig, RecoverData,
    RecoverPayload,
};

use crate::{
    ConfidentialToken, Hooks, RegisterPayload, SetSpenderPayload, SpenderTransferPayload,
    TransferPayload, WithdrawPayload,
};

// ################## POLICY ##################

/// External authorization policy interface. A contract implementing this
/// trait serves as a pluggable allowlist, denylist, KYC, or sanctions
/// registry.
///
/// The token contract passes its own address as `token`, so one registry can
/// serve several tokens and apply per-token rules.
#[contractclient(name = "PolicyClient")]
pub trait Policy {
    /// Returns `true` if and only if `account` is authorized to interact with
    /// `token`.
    fn is_authorized(e: Env, account: Address, token: Address) -> bool;
}

// ################## COMPLIANCE TRAIT ##################

/// Admin-facing compliance interface layered on top of [`ConfidentialToken`]:
/// freeze, unfreeze, configuration rotation, and the matching read accessors.
///
/// ## Why the write methods have no default body
///
/// [`ConfidentialCompliance::freeze`], [`ConfidentialCompliance::unfreeze`],
/// and [`ConfidentialCompliance::set_compliance_config`] take an
/// `operator: Address` and have no default implementation. The choice of
/// access-control module belongs to the contract author, so the trait requires
/// an explicit override. The override:
///
/// 1. Authorizes the call — either with `operator.require_auth()` plus a check
///    that `operator` holds the required role, or with `#[only_owner]` /
///    `#[only_role]` on the override, in which case the macro performs the
///    check and `operator` is informational.
/// 2. Delegates to the matching helper in [`storage`].
#[contracttrait]
pub trait ConfidentialCompliance: ConfidentialToken {
    /// Marks `account` as frozen.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `account` - The address to freeze.
    /// * `operator` - The address that must authorize the call.
    ///
    /// # Errors
    ///
    /// * refer to [`storage::freeze`] errors.
    ///
    /// # Events
    ///
    /// * topics - `["frozen", account: Address]`
    /// * data - `[]`
    ///
    /// # Security Warning
    ///
    /// Implementations MUST authorize `operator` before calling
    /// [`storage::freeze`]. The trait-level docstring explains why the method
    /// has no default body.
    fn freeze(e: &Env, account: Address, operator: Address);

    /// Clears the frozen flag on `account`. A recovered account stays frozen
    /// for good (see [`ConfidentialPermissioned::recover`]).
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `account` - The address to unfreeze.
    /// * `operator` - The address that must authorize the call.
    ///
    /// # Errors
    ///
    /// * refer to [`storage::unfreeze`] errors.
    ///
    /// # Events
    ///
    /// * topics - `["unfrozen", account: Address]`
    /// * data - `[]`
    ///
    /// # Security Warning
    ///
    /// Implementations MUST authorize `operator` before calling
    /// [`storage::unfreeze`]. The trait-level docstring explains why the
    /// method has no default body.
    fn unfreeze(e: &Env, account: Address, operator: Address);

    /// Replaces the compliance configuration with `config`. The initial
    /// configuration is normally written from the contract's `__constructor`,
    /// which may call [`storage::set_compliance_config`] directly; later
    /// rotations go through this method.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `config` - The new [`ComplianceConfig`].
    /// * `operator` - The address that must authorize the call.
    ///
    /// # Errors
    ///
    /// * refer to [`storage::set_compliance_config`] errors.
    ///
    /// # Events
    ///
    /// * topics - `["compliance_config_changed"]`
    /// * data - `[policy: Option<Address>, sac_passthrough: bool]` (`policy` is
    ///   left out of the data when it is `None`)
    ///
    /// # Security Warning
    ///
    /// Implementations MUST authorize `operator` before calling
    /// [`storage::set_compliance_config`]. The trait-level docstring explains
    /// why the method has no default body.
    fn set_compliance_config(e: &Env, config: ComplianceConfig, operator: Address);

    /// Returns whether `account` is frozen, or `false` when compliance has not
    /// been configured.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `account` - The address to check.
    fn is_frozen(e: &Env, account: Address) -> bool {
        storage::is_frozen(e, &account)
    }

    /// Returns the active [`ComplianceConfig`], or `None` when compliance
    /// has not been configured.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    fn compliance_config(e: &Env) -> Option<ComplianceConfig> {
        storage::compliance_config(e)
    }
}

// ################## CLAWBACK TRAIT ##################

/// Opt-in seizure interface. A deployment that wants freeze and policy checks
/// but no seizure capability does not implement this trait;
/// [`ConfidentialPermissioned`] requires it.
///
/// Both methods follow the [`ConfidentialCompliance`] pattern: no default
/// body, so the contract author supplies the access-control check. Both
/// require `account` to be frozen, and neither runs the [`Hooks`] callbacks: a
/// freeze-aware `Hooks` impl would reject the frozen accounts these methods
/// act on.
///
/// # Security Warning
///
/// **The freeze precondition is only meaningful when the deployment's `Hooks`
/// impl rejects operations from frozen accounts, and the trait bounds do not
/// require such an impl.** `ConfidentialClawback: ConfidentialCompliance`
/// obliges the deployment to implement `freeze` / `unfreeze` but places no
/// constraint on `<Self as ConfidentialToken>::Hooks`. A contract that wires
/// [`NoHooks`](crate::NoHooks) alongside this trait gets a
/// `freeze` that writes the flag and an `is_frozen` that returns `true`, so
/// the precondition passes while every token operation remains unrestricted
/// and the target can move its balance before the seizure executes. The only
/// signal to the caller is an `InvalidProof` error once the commitment has
/// moved.
///
/// Wiring [`ComplianceHooks`], or a custom [`Hooks`] impl that rejects frozen
/// accounts in `on_withdraw`, `on_transfer`, and the other balance-moving
/// callbacks, is a **deployment obligation** of this trait.
#[contracttrait]
pub trait ConfidentialClawback: ConfidentialCompliance {
    /// Reduces `account`'s confidential claim by `amount` and settles the
    /// corresponding underlying according to `destination`.
    ///
    /// With `destination = None`, no underlying is transferred: the pool is
    /// left over-collateralized by `amount` until the underlying's issuer
    /// extracts the surplus from this contract. `None` therefore requires an
    /// issuer that can extract it: a SAC whose issuer had
    /// `AUTH_CLAWBACK_ENABLED` set when this contract's balance entry was
    /// created, extracting with the SAC's own `clawback`, or an RWA token whose
    /// agent can `forced_transfer` from this contract.
    ///
    /// With `destination = Some(d)`, exactly `amount` is transferred to `d` in
    /// the same invocation and the pool remains equal to the sum of
    /// confidential claims. `Some(d)` needs only that the underlying lets this
    /// contract transfer to `d`, which for an RWA token includes its own
    /// compliance checks on `d`; for a SAC, a transfer to the issuer burns.
    ///
    /// The proof is producible only by the auditor `account` is bound to, and
    /// `destination` is bound into it, so a proof built for one destination
    /// cannot be submitted with another. `Some(d)` with `d` equal to this
    /// contract's own address is rejected; any other `d` is accepted without
    /// passing the freeze, policy, or SAC gates. The account's clawback nonce
    /// is bound into it as well and advances on every seizure and recovery,
    /// so a proof executes at most once and never after a recovery.
    ///
    /// `account` MUST be frozen: the freeze keeps `C_spend` and `C_receive`
    /// unchanged between proof construction and submission, which the proof's
    /// bindings rely on. The freeze only immobilizes the target if the
    /// deployment's [`Hooks`] impl rejects operations from frozen accounts —
    /// see the trait-level warning.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `account` - The confidential account whose claim is reduced.
    /// * `amount` - The amount to seize; must be strictly positive.
    /// * `destination` - The recipient of the seized underlying, or `None` to
    ///   leave the underlying in the pool.
    /// * `data` - XDR-encoded [`ClawbackData`].
    /// * `operator` - The address that must authorize the call.
    ///
    /// # Errors
    ///
    /// * refer to [`crate::storage::decode_data`] errors.
    /// * refer to [`storage::clawback`] errors.
    ///
    /// # Events
    ///
    /// * topics - `["clawback", account: Address]`
    /// * data - `[amount: i128, destination: Option<Address>]` (`destination`
    ///   is left out of the data when it is `None`)
    ///
    /// # Security Warning
    ///
    /// Implementations MUST authorize `operator` before calling
    /// [`storage::clawback`]. The [`ConfidentialCompliance`] trait-level
    /// docstring explains why the method has no default body.
    fn clawback(
        e: &Env,
        account: Address,
        amount: i128,
        destination: Option<Address>,
        data: Bytes,
        operator: Address,
    );

    /// Folds the `(account, spender)` delegation's escrowed allowance back
    /// into `account`'s spendable balance and deletes the delegation, without
    /// the owner's participation, so the escrowed value becomes reachable by
    /// [`ConfidentialClawback::clawback`].
    ///
    /// The fold is the same as the owner's
    /// [`revoke_spender`](crate::ConfidentialToken::revoke_spender);
    /// only the authorizing party differs.
    ///
    /// `account` MUST be frozen.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `account` - The delegating owner.
    /// * `spender` - The delegated spender.
    /// * `operator` - The address that must authorize the call.
    ///
    /// # Errors
    ///
    /// * refer to [`storage::force_revoke_spender`] errors.
    ///
    /// # Events
    ///
    /// * topics - `["revoke_spender", account: Address, spender: Address]`
    /// * data - `[a_tilde: BytesN<32>, allowance_salt: BytesN<32>]`
    ///
    /// # Security Warning
    ///
    /// Implementations MUST authorize `operator` before calling
    /// [`storage::force_revoke_spender`]. The [`ConfidentialCompliance`]
    /// trait-level docstring explains why the method has no default body.
    fn force_revoke_spender(e: &Env, account: Address, spender: Address, operator: Address);

    /// Returns the number of seizures and recoveries executed against
    /// `account`, which the auditor binds into the next clawback proof and
    /// which the approval of the next recovery from it carries.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `account` - The confidential account to query.
    fn clawback_nonce(e: &Env, account: Address) -> u32 {
        storage::clawback_nonce(e, &account)
    }
}

// ################## PERMISSIONED TRAIT ##################

/// Admin and read surface of the permissioned profile
/// (`docs/compliance.md#permissioned-profile`).
///
/// The configuration written here is enforced only by [`PermissionedHooks`], so
/// the contract's [`ConfidentialToken::Hooks`] must implement
/// [`PermissionedHooksType`].
///
/// The trait requires the clawback extension, [`ConfidentialClawback`]: every
/// recovery approval carries the source's
/// [`ConfidentialClawback::clawback_nonce`].
///
/// The implementor supplies the body of the admin entry point and thereby
/// the access-control model, as for [`ConfidentialCompliance`].
#[contracttrait]
pub trait ConfidentialPermissioned:
    ConfidentialClawback + ConfidentialToken<Hooks: PermissionedHooksType>
{
    /// Sets the designated auditor and the approver. The designated auditor is
    /// fixed by the first call.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `auditor_id` - The only auditor id accounts may be bound to.
    /// * `approver` - The address whose authorization deposits, transfers and
    ///   recoveries additionally require, or `None` to disable the approval
    ///   gate and recovery.
    /// * `operator` - The address authorizing this call.
    ///
    /// # Errors
    ///
    /// * refer to [`storage::set_permissioned_config`] errors.
    ///
    /// # Events
    ///
    /// * topics - `["permissioned_config_changed"]`
    /// * data - `[auditor_id: u32, approver: Option<Address>]`
    ///
    /// # Notes
    ///
    /// A contract approver is authorized automatically whenever it invokes
    /// the token itself, without its `__check_auth` running. It must expose
    /// no path through which a third party can make it call the token, and
    /// any such path of its own must check the full approval arguments
    /// (`docs/compliance.md#approval-gate`).
    ///
    /// # Security Warning
    ///
    /// Implementations MUST authorize `operator` before calling
    /// [`storage::set_permissioned_config`]. The method has no default body
    /// because the trait does not prescribe an access-control model.
    fn set_permissioned_config(
        e: &Env,
        auditor_id: u32,
        approver: Option<Address>,
        operator: Address,
    );

    /// Returns the active [`PermissionedConfig`], or `None` when the profile
    /// has not been configured.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    fn permissioned_config(e: &Env) -> Option<PermissionedConfig> {
        storage::permissioned_config(e)
    }

    /// Returns the number of credits settled into `account` while an approver
    /// was set, which the approval of the next credit into it carries.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `account` - The confidential account to query.
    fn credit_sequence(e: &Env, account: Address) -> u32 {
        storage::credit_sequence(e, &account)
    }

    /// Moves the whole committed balance of the frozen `from` to `to`, whose
    /// owner opens it as an incoming transfer. The amount is not among the
    /// public inputs.
    ///
    /// Recovers a holder that lost its spending key into an account
    /// registered under a new one. The approver must authorize the arguments
    /// of [`storage::recover_approval_args`]; deployments without an approver
    /// cannot recover.
    /// Escrowed allowances stay with `from`'s delegations: revoke them with
    /// [`ConfidentialClawback::force_revoke_spender`] first.
    ///
    /// `from` stays frozen for good, as [`ConfidentialCompliance::unfreeze`]
    /// reverts for it, so a recovery of an account whose owner still holds
    /// its key retires that address for this token.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `from` - The frozen account whose balance moves.
    /// * `to` - The registered account credited with it.
    /// * `data` - XDR-encoded [`RecoverData`].
    /// * `operator` - The address authorizing this call.
    ///
    /// # Errors
    ///
    /// * refer to [`crate::storage::decode_data`] errors.
    /// * refer to [`storage::recover`] errors.
    ///
    /// # Events
    ///
    /// * topics - `["recovered", from: Address, to: Address]`
    /// * data - `[r_e_point, v_tilde, sigma, v_tilde_aud_r, r_tilde_aud_r]`
    ///
    /// # Security Warning
    ///
    /// Implementations MUST authorize `operator` itself before calling
    /// [`storage::recover`], which rejects an approver equal to `operator`
    /// (`docs/compliance.md#recovery`). With `#[only_owner]`, `operator` is
    /// unauthenticated and the owner recovers alone if it is the approver.
    /// The method has no default body because the trait does not prescribe an
    /// access-control model.
    fn recover(e: &Env, from: Address, to: Address, data: Bytes, operator: Address);
}

// ################## HOOKS IMPL ##################

/// [`Hooks`] implementation that checks every token callback against the
/// active [`ComplianceConfig`]. Wire it as `type Hooks = ComplianceHooks;` on
/// a contract that implements [`ConfidentialToken`].
///
/// When a configuration is present, each checked address passes up to three
/// gates:
///
/// 1. Freeze: fails with [`ComplianceError::AccountFrozen`] if the address is
///    frozen.
/// 2. Policy: when `config.policy = Some(p)`, calls `p.is_authorized` and fails
///    with [`ComplianceError::NotAuthorizedByPolicy`] on `false`.
/// 3. SAC: when `config.sac_passthrough = true`, calls the underlying SAC's
///    `authorized` view (a Stellar Asset Contract interface, not SEP-41; see
///    [`storage::check_sac`]) and fails with
///    [`ComplianceError::NotAuthorizedBySac`] on `false`.
///
/// Which parties pass which gates:
///
/// * [`on_deposit`](Hooks::on_deposit), [`on_withdraw`](Hooks::on_withdraw),
///   [`on_transfer`](Hooks::on_transfer): `from` and `to` pass all three gates.
///   [`on_merge`](Hooks::on_merge): `account` passes all three.
/// * [`on_register`](Hooks::on_register): `account` skips the freeze gate
///   (registration predates the account entry) but passes policy and SAC. The
///   caller-selected `auditor_id` is not restricted; deployments that must
///   limit which auditors an account may bind to override `on_register` with a
///   custom gate (see `docs/compliance.md#restrict-auditor-selection`).
/// * [`on_spender_transfer`](Hooks::on_spender_transfer): `from` and `to` pass
///   all three gates; `spender` passes only the policy gate.
/// * [`on_set_spender`](Hooks::on_set_spender): the delegating `account` passes
///   all three gates; `spender` passes only the policy gate, so a delegation to
///   a policy-denied spender fails at grant time rather than at spend time.
/// * [`on_revoke_spender`](Hooks::on_revoke_spender): `account` passes all
///   three gates; `spender` passes none. Blocking revocation once the spender
///   becomes non-compliant would trap the owner in the delegation.
///
/// The spender skips the freeze and SAC gates everywhere: both concern fund
/// ownership, and a spender holds no funds, as in the fungible and rwa
/// allowance models.
///
/// Deployments that need additional behaviour (audit mirroring, rate
/// limiting, or alternative deposit semantics — see
/// `docs/compliance.md#customizing-the-hooks-trait`) can write a custom `Hooks`
/// impl that calls the same primitives.
pub struct ComplianceHooks;

impl Hooks for ComplianceHooks {
    fn on_register(e: &Env, account: &Address, _auditor_id: u32, _payload: &RegisterPayload) {
        let Some(config) = storage::compliance_config(e) else {
            return;
        };
        storage::check_policy(e, account, &config);
        storage::check_sac(e, account, &config);
    }

    fn on_deposit(e: &Env, from: &Address, to: &Address, _amount: i128) {
        let Some(config) = storage::compliance_config(e) else {
            return;
        };
        storage::gate_account(e, from, &config);
        storage::gate_account(e, to, &config);
    }

    fn on_merge(e: &Env, account: &Address) {
        let Some(config) = storage::compliance_config(e) else {
            return;
        };
        storage::gate_account(e, account, &config);
    }

    fn on_withdraw(
        e: &Env,
        from: &Address,
        to: &Address,
        _amount: i128,
        _payload: &WithdrawPayload,
    ) {
        let Some(config) = storage::compliance_config(e) else {
            return;
        };
        storage::gate_account(e, from, &config);
        storage::gate_account(e, to, &config);
    }

    fn on_transfer(e: &Env, from: &Address, to: &Address, _payload: &TransferPayload) {
        let Some(config) = storage::compliance_config(e) else {
            return;
        };
        storage::gate_account(e, from, &config);
        storage::gate_account(e, to, &config);
    }

    fn on_spender_transfer(
        e: &Env,
        spender: &Address,
        from: &Address,
        to: &Address,
        _payload: &SpenderTransferPayload,
    ) {
        let Some(config) = storage::compliance_config(e) else {
            return;
        };
        storage::gate_account(e, from, &config);
        storage::gate_account(e, to, &config);
        storage::check_policy(e, spender, &config);
    }

    fn on_set_spender(
        e: &Env,
        account: &Address,
        spender: &Address,
        _live_until_ledger: u32,
        _payload: &SetSpenderPayload,
    ) {
        let Some(config) = storage::compliance_config(e) else {
            return;
        };
        storage::gate_account(e, account, &config);
        storage::check_policy(e, spender, &config);
    }

    fn on_revoke_spender(e: &Env, account: &Address, _spender: &Address) {
        let Some(config) = storage::compliance_config(e) else {
            return;
        };
        storage::gate_account(e, account, &config);
    }
}

/// [`Hooks`] implementation of the permissioned profile
/// (`docs/compliance.md#permissioned-profile`). Wire it as
/// `type Hooks = PermissionedHooks;` on a contract that implements
/// [`ConfidentialToken`] and [`ConfidentialPermissioned`].
///
/// It differs from [`ComplianceHooks`] in four ways:
///
/// 1. **Fails closed.** Every callback reverts unless both the
///    [`ComplianceConfig`] and the [`PermissionedConfig`] are set and the
///    former keeps an eligibility gate (a policy or SAC passthrough).
///    Passthrough is an effective gate only over a credit asset whose issuer
///    sets `AUTH_REQUIRED`, which the hooks do not check
///    (`docs/compliance.md#permissioned-profile`).
/// 2. **Designated auditor.** `on_register` accepts only the designated auditor
///    id. Because the hooks fail closed and the id is fixed, every account
///    registered under them is bound to it; the other callbacks do not check
///    the binding again. A deployment that switches to these hooks after
///    accounts registered must freeze those bound to another auditor first
///    (`docs/compliance.md#designated-auditor`).
/// 3. **Approval gate.** When an approver is configured, `on_deposit`,
///    `on_transfer` and `on_spender_transfer` additionally require its
///    authorization over the parties, the operation's payload and the
///    recipient's credit sequence, which the credit then advances (see
///    [`storage::require_approval`] and [`storage::advance_credit_sequence`]).
///    `on_withdraw` credits no confidential account and requires none, so
///    holders can exit while the approver is unavailable.
/// 4. **Spender.** The spender of a delegated flow passes the freeze, policy
///    and SAC gates, not the policy gate alone: a frozen or unauthorized party
///    must not direct regulated value. `on_revoke_spender` still gates only the
///    owner.
///
/// The hooks enforce no balance or volume rule themselves; such rules are the
/// approver's (`docs/compliance.md#approval-gate`).
pub struct PermissionedHooks;

impl Hooks for PermissionedHooks {
    fn on_register(e: &Env, account: &Address, auditor_id: u32, _payload: &RegisterPayload) {
        let (config, permissioned) = storage::permissioned_context(e);
        if auditor_id != permissioned.auditor_id {
            panic_with_error!(e, ComplianceError::AuditorNotAllowed);
        }
        storage::check_policy(e, account, &config);
        storage::check_sac(e, account, &config);
    }

    fn on_deposit(e: &Env, from: &Address, to: &Address, amount: i128) {
        let (config, permissioned) = storage::permissioned_context(e);
        storage::gate_account(e, from, &config);
        storage::gate_account(e, to, &config);
        storage::require_approval(
            e,
            &permissioned,
            &[from, to],
            storage::deposit_approval_args(e, from, to, amount),
        );
        storage::advance_credit_sequence(e, &permissioned, to);
    }

    fn on_merge(e: &Env, account: &Address) {
        let (config, _) = storage::permissioned_context(e);
        storage::gate_account(e, account, &config);
    }

    fn on_withdraw(
        e: &Env,
        from: &Address,
        to: &Address,
        _amount: i128,
        _payload: &WithdrawPayload,
    ) {
        let (config, _) = storage::permissioned_context(e);
        storage::gate_account(e, from, &config);
        storage::gate_account(e, to, &config);
    }

    fn on_transfer(e: &Env, from: &Address, to: &Address, payload: &TransferPayload) {
        let (config, permissioned) = storage::permissioned_context(e);
        storage::gate_account(e, from, &config);
        storage::gate_account(e, to, &config);
        storage::require_approval(
            e,
            &permissioned,
            &[from, to],
            storage::transfer_approval_args(e, from, to, payload),
        );
        storage::advance_credit_sequence(e, &permissioned, to);
    }

    fn on_spender_transfer(
        e: &Env,
        spender: &Address,
        from: &Address,
        to: &Address,
        payload: &SpenderTransferPayload,
    ) {
        let (config, permissioned) = storage::permissioned_context(e);
        storage::gate_account(e, from, &config);
        storage::gate_account(e, to, &config);
        storage::gate_account(e, spender, &config);
        storage::require_approval(
            e,
            &permissioned,
            &[spender, from, to],
            storage::spender_transfer_approval_args(e, spender, from, to, payload),
        );
        storage::advance_credit_sequence(e, &permissioned, to);
    }

    fn on_set_spender(
        e: &Env,
        account: &Address,
        spender: &Address,
        _live_until_ledger: u32,
        _payload: &SetSpenderPayload,
    ) {
        let (config, _) = storage::permissioned_context(e);
        storage::gate_account(e, account, &config);
        storage::gate_account(e, spender, &config);
    }

    fn on_revoke_spender(e: &Env, account: &Address, _spender: &Address) {
        let (config, _) = storage::permissioned_context(e);
        storage::gate_account(e, account, &config);
    }
}

/// Marker for the [`Hooks`] implementations that enforce the permissioned
/// profile. [`ConfidentialPermissioned`] requires it of the contract's
/// [`ConfidentialToken::Hooks`].
///
/// A custom [`Hooks`] type implements it only when it keeps every check of
/// [`PermissionedHooks`]. The bound constrains the wired type, not the calls:
/// an overridden [`ConfidentialToken`] entry point must still invoke
/// `Self::Hooks`.
pub trait PermissionedHooksType {}

impl PermissionedHooksType for PermissionedHooks {}

// ################## ERRORS ##################

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum ComplianceError {
    /// Indicates an admin operation was invoked before
    /// [`storage::set_compliance_config`] established a configuration.
    NotConfigured = 3600,
    /// Indicates the target account is frozen.
    AccountFrozen = 3601,
    /// Indicates the configured policy returned `false` for the target
    /// account.
    NotAuthorizedByPolicy = 3602,
    /// Indicates the underlying SAC's `authorized()` view returned `false`
    /// for the target account (only reachable when `sac_passthrough` is
    /// enabled).
    NotAuthorizedBySac = 3603,
    /// Indicates the clawback target is not frozen.
    AccountNotFrozen = 3604,
    /// Indicates the seize amount is not strictly positive.
    InvalidClawbackAmount = 3605,
    /// Indicates `destination` names this contract's own address.
    InvalidClawbackDestination = 3606,
    /// Indicates a hook or entry point of the permissioned profile ran before
    /// [`storage::set_permissioned_config`] established a
    /// [`PermissionedConfig`].
    PermissionedNotConfigured = 3607,
    /// Indicates a registration named an auditor other than the designated
    /// one.
    AuditorNotAllowed = 3608,
    /// Indicates an attempt to change the designated auditor.
    AuditorAlreadySet = 3609,
    /// Indicates the approver is this contract's own address.
    InvalidApprover = 3610,
    /// Indicates the approver is a party to the operation it would approve.
    ApproverIsParty = 3611,
    /// Indicates a compliance configuration of a permissioned deployment has
    /// neither a policy nor SAC passthrough.
    EligibilityRequired = 3612,
    /// Indicates a recovery in a deployment that has no approver.
    RecoveryRequiresApprover = 3613,
    /// Indicates an attempt to unfreeze a recovered account.
    AccountRecovered = 3614,
}

// ################## CONSTANTS ##################

const DAY_IN_LEDGERS: u32 = 17280;
pub const FROZEN_EXTEND_AMOUNT: u32 = 30 * DAY_IN_LEDGERS;
pub const FROZEN_TTL_THRESHOLD: u32 = FROZEN_EXTEND_AMOUNT - DAY_IN_LEDGERS;
pub const CLAWBACK_NONCE_EXTEND_AMOUNT: u32 = 30 * DAY_IN_LEDGERS;
pub const CLAWBACK_NONCE_TTL_THRESHOLD: u32 = CLAWBACK_NONCE_EXTEND_AMOUNT - DAY_IN_LEDGERS;
pub const CREDIT_SEQUENCE_EXTEND_AMOUNT: u32 = 30 * DAY_IN_LEDGERS;
pub const CREDIT_SEQUENCE_TTL_THRESHOLD: u32 = CREDIT_SEQUENCE_EXTEND_AMOUNT - DAY_IN_LEDGERS;

// ################## EVENTS ##################

/// Event emitted when an account is frozen.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Frozen {
    #[topic]
    pub account: Address,
}

/// Emits a [`Frozen`] event.
pub fn emit_frozen(e: &Env, account: &Address) {
    Frozen { account: account.clone() }.publish(e);
}

/// Event emitted when an account is unfrozen.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Unfrozen {
    #[topic]
    pub account: Address,
}

/// Emits an [`Unfrozen`] event.
pub fn emit_unfrozen(e: &Env, account: &Address) {
    Unfrozen { account: account.clone() }.publish(e);
}

/// Event emitted when a confidential claim is reduced by a compliance
/// seizure. `destination` is `None` when no underlying moved, and `Some(d)`
/// when exactly `amount` was transferred to `d` in the same invocation.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Clawback {
    #[topic]
    pub account: Address,
    pub amount: i128,
    pub destination: Option<Address>,
}

/// Emits a [`Clawback`] event.
pub fn emit_clawback(e: &Env, account: &Address, amount: i128, destination: &Option<Address>) {
    Clawback { account: account.clone(), amount, destination: destination.clone() }.publish(e);
}

/// Event emitted when the compliance configuration is set or rotated.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ComplianceConfigChanged {
    pub policy: Option<Address>,
    pub sac_passthrough: bool,
}

/// Emits a [`ComplianceConfigChanged`] event.
pub fn emit_compliance_config_changed(e: &Env, policy: &Option<Address>, sac_passthrough: bool) {
    ComplianceConfigChanged { policy: policy.clone(), sac_passthrough }.publish(e);
}

/// Event emitted when the permissioned profile configuration is set or changed.
/// `approver` is `None` when the approval gate is disabled.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PermissionedConfigChanged {
    pub auditor_id: u32,
    pub approver: Option<Address>,
}

/// Emits a [`PermissionedConfigChanged`] event.
pub fn emit_permissioned_config_changed(e: &Env, auditor_id: u32, approver: &Option<Address>) {
    PermissionedConfigChanged { auditor_id, approver: approver.clone() }.publish(e);
}

/// Event emitted when a frozen account's balance is recovered into another
/// account. The recipient and its auditor read the data as that of an
/// incoming `Transfer`.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Recovered {
    #[topic]
    pub from: Address,
    #[topic]
    pub to: Address,
    pub r_e_point: BytesN<64>,
    pub v_tilde: BytesN<32>,
    pub sigma: BytesN<32>,
    pub v_tilde_aud_r: BytesN<32>,
    pub r_tilde_aud_r: BytesN<32>,
}

/// Emits a [`Recovered`] event.
pub fn emit_recovered(e: &Env, from: &Address, to: &Address, payload: &RecoverPayload) {
    Recovered {
        from: from.clone(),
        to: to.clone(),
        r_e_point: payload.r_e_point.clone(),
        v_tilde: payload.v_tilde.clone(),
        sigma: payload.sigma.clone(),
        v_tilde_aud_r: payload.v_tilde_aud_r.clone(),
        r_tilde_aud_r: payload.r_tilde_aud_r.clone(),
    }
    .publish(e);
}
