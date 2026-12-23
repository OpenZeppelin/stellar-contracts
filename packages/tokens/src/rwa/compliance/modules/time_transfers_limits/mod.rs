//! Time-windowed transfer-limits compliance module — Stellar port of T-REX
//! [`TimeTransfersLimitsModule.sol`][trex-src].
//!
//! Enforces cumulative transfer limits within configurable time windows.
//! Each sender identity's outgoing volume is accumulated per window; a
//! transfer is rejected when it alone exceeds a window's cap or when it
//! would push the running counter past it. Counters reset once their
//! window elapses.
//!
//! [trex-src]: https://github.com/TokenySolutions/T-REX/blob/main/contracts/compliance/modular/modules/TimeTransfersLimitsModule.sol

pub mod storage;

#[cfg(test)]
mod test;

use soroban_sdk::{contractevent, contracttrait, Address, Env, Vec};
pub use storage::{TransferCounter, TransferLimit};

use crate::rwa::compliance::modules::ComplianceModule;

/// Time Transfers Limits Compliance Module Trait
///
/// The `TimeTransfersLimits` trait extends the [`ComplianceModule`] trait
/// to cap the volume an investor can send within rolling time windows. Up
/// to [`MAX_LIMITS`] windows can be configured per token (for example, a
/// daily and a monthly cap); a transfer must satisfy every configured
/// window to pass.
///
/// Counters are tracked per identity (not per wallet), resolved through
/// the token's Identity Registry Storage on every hook call: spreading
/// transfers across wallets controlled by the same on-chain identity does
/// not raise the effective cap. Each counter starts with the first
/// transfer after its window elapsed and resets once the window passes.
///
/// Counters follow the identity, not the wallet. A wallet re-registered
/// under a different identity (remove and re-add in the registry, allowed
/// only at zero balance) accrues subsequent transfers against the new
/// identity's windows, while consumed allowances stay with the old
/// identity. An identity replacement for the same investor should
/// therefore wait out open transfer windows, since counters are not
/// migrated. The same applies to rebinding the module to a new registry
/// that maps holders to different identities; see
/// [`crate::rwa::compliance::modules::storage::set_irs_address`].
///
/// Only outgoing transfers are counted and checked. Mints and burns are
/// exempt, as are privileged (forced and recovery) transfers: neither a
/// seizure nor a wallet migration is investor trading activity, so they
/// neither consume the window allowance nor get rejected by it. The upstream
/// Solidity module also exempts token agents from the check; this port has no
/// agent concept, so deployments needing further exemptions should layer them
/// in their contract's [`ComplianceModule::on_transfer`] implementation.
///
/// A contract that holds tokens on behalf of many users, such as a vault, a
/// pool or an escrow, is registered under a single identity, so every
/// transfer it sends counts against that one identity's windows. For a
/// vault over the token, this means all shareholders share one quota per
/// window: once it is used up, every withdrawal and redemption is rejected
/// with
/// [`crate::rwa::compliance::modules::ComplianceModuleError::TransferLimitExceeded`]
/// until the window resets. No funds are lost, and the vault's
/// `max_withdraw` and `max_redeem` do not reflect the remaining quota. This
/// is intended: the module limits what each identity sends, and the vault is
/// the sender.
///
/// The quota can also be used up on purpose. A shareholder holding at least
/// a window's limit can redeem that amount as soon as the vault's window
/// restarts, then deposit it again, which only uses the shareholder's own
/// identity's quota. Repeated every window, this blocks the exits of all
/// other shareholders for as long as it continues. Issuers that put a vault
/// over a token with this module should take this into account.
///
/// Exempting the vault does not turn the shared quota into a per-shareholder
/// one. [`ComplianceModule::on_transfer`] only sees the vault as the sender
/// and the receiver chosen by the shareholder, never the owner of the
/// redeemed shares, and vault shares move between holders without passing
/// through compliance. An exemption therefore removes the limit for every
/// exit through the vault. A per-shareholder limit on vault exits has to be
/// enforced outside the compliance module, for example in the vault's own
/// `withdraw` and `redeem`.
///
/// The module **maintains its own state**: it accumulates sender volume on
/// every standard transfer. The module must be registered on
/// [`crate::rwa::compliance::ComplianceHook::Transferred`], which both
/// enforces the windows (by panicking) and updates the counters.
///
/// This trait is designed to be used in conjunction with the
/// [`ComplianceModule`] trait.
#[contracttrait]
pub trait TimeTransfersLimits: ComplianceModule {
    /// Configures the Identity Registry Storage contract for `token`.
    ///
    /// Must be the registry that the token's identity verifier reads, and
    /// must be updated when that registry changes, see
    /// [`crate::rwa::compliance::modules::storage::set_irs_address`].
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `token` - The token whose IRS is being configured.
    /// * `irs` - The Identity Registry Storage contract address.
    /// * `operator` - The address authorized to perform this operation.
    ///
    /// # Notes
    ///
    /// No default implementation is provided because this is a privileged
    /// operation that requires custom access control. Access control should be
    /// enforced on `operator` before calling
    /// [`crate::rwa::compliance::modules::storage::set_irs_address`] for the
    /// implementation.
    fn set_identity_registry_storage(e: &Env, token: Address, irs: Address, operator: Address);

    /// Adds or updates a time-window limit for `token`. A limit with the
    /// same window duration replaces the existing entry; a new window is
    /// appended.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `token` - The token whose limits are updated.
    /// * `limit` - The window duration (in ledgers) and the volume cap.
    /// * `operator` - The address authorized to perform this operation.
    ///
    /// # Errors
    ///
    /// * [`crate::rwa::compliance::modules::ComplianceModuleError::InvalidAmount`] -
    ///   When the limit value is negative.
    /// * [`crate::rwa::compliance::modules::ComplianceModuleError::LimitBoundExceeded`] -
    ///   When appending a new window would exceed [`MAX_LIMITS`].
    ///
    /// # Events
    ///
    /// * topics - `["time_transfer_limit_set", token: Address]`
    /// * data - `[limit_duration: u32, limit_value: i128]`
    ///
    /// # Notes
    ///
    /// No default implementation is provided because this is a privileged
    /// operation that requires custom access control. Access control should be
    /// enforced on `operator` before calling
    /// [`storage::set_time_transfer_limit`] for the implementation.
    fn set_time_transfer_limit(e: &Env, token: Address, limit: TransferLimit, operator: Address);

    /// Adds or updates multiple time-window limits for `token` in a single
    /// call.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `token` - The token whose limits are updated.
    /// * `limits` - The limits to add or update.
    /// * `operator` - The address authorized to perform this operation.
    ///
    /// # Errors
    ///
    /// * refer to [`TimeTransfersLimits::set_time_transfer_limit`] errors.
    ///
    /// # Events
    ///
    /// For each limit:
    /// * topics - `["time_transfer_limit_set", token: Address]`
    /// * data - `[limit_duration: u32, limit_value: i128]`
    ///
    /// # Notes
    ///
    /// No default implementation is provided because this is a privileged
    /// operation that requires custom access control. Access control should be
    /// enforced on `operator` before calling
    /// [`storage::batch_set_time_transfer_limit`] for the implementation.
    fn batch_set_time_transfer_limit(
        e: &Env,
        token: Address,
        limits: Vec<TransferLimit>,
        operator: Address,
    );

    /// Removes the time-window limit with duration `limit_duration` for
    /// `token`.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `token` - The token whose limits are updated.
    /// * `limit_duration` - The window duration (in ledgers) to remove.
    /// * `operator` - The address authorized to perform this operation.
    ///
    /// # Errors
    ///
    /// * [`crate::rwa::compliance::modules::ComplianceModuleError::LimitNotFound`] -
    ///   When no limit exists for `limit_duration`.
    ///
    /// # Events
    ///
    /// * topics - `["time_transfer_limit_removed", token: Address]`
    /// * data - `[limit_duration: u32]`
    ///
    /// # Notes
    ///
    /// No default implementation is provided because this is a privileged
    /// operation that requires custom access control. Access control should be
    /// enforced on `operator` before calling
    /// [`storage::remove_time_transfer_limit`] for the implementation.
    fn remove_time_transfer_limit(e: &Env, token: Address, limit_duration: u32, operator: Address);

    /// Removes multiple time-window limits for `token` in a single call.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `token` - The token whose limits are updated.
    /// * `limit_durations` - The window durations (in ledgers) to remove.
    /// * `operator` - The address authorized to perform this operation.
    ///
    /// # Errors
    ///
    /// * refer to [`TimeTransfersLimits::remove_time_transfer_limit`] errors.
    ///
    /// # Events
    ///
    /// For each removed limit:
    /// * topics - `["time_transfer_limit_removed", token: Address]`
    /// * data - `[limit_duration: u32]`
    ///
    /// # Notes
    ///
    /// No default implementation is provided because this is a privileged
    /// operation that requires custom access control. Access control should be
    /// enforced on `operator` before calling
    /// [`storage::batch_remove_time_transfer_limit`] for the implementation.
    fn batch_remove_time_transfer_limit(
        e: &Env,
        token: Address,
        limit_durations: Vec<u32>,
        operator: Address,
    );

    /// Returns the time-window limits configured for `token`.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `token` - The token whose limits are queried.
    fn get_time_transfer_limits(e: &Env, token: Address) -> Vec<TransferLimit> {
        storage::get_time_transfer_limits(e, &token)
    }

    /// Returns the transfer counter tracked for `identity` within the
    /// `limit_duration` window under `token`.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `token` - The token whose counter is queried.
    /// * `identity` - The identity address.
    /// * `limit_duration` - The window duration in ledgers.
    fn get_transfer_counter(
        e: &Env,
        token: Address,
        identity: Address,
        limit_duration: u32,
    ) -> TransferCounter {
        storage::get_transfer_counter(e, &token, &identity, limit_duration)
    }
}

// ################## CONSTANTS ##################

/// Maximum number of time-window limits that can be configured per token.
/// Every transfer iterates all configured windows, so the bound keeps the
/// per-transfer cost predictable.
pub const MAX_LIMITS: u32 = 8;

// ################## EVENTS ##################

/// Emitted when a time-window limit is added or updated.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TimeTransferLimitSet {
    #[topic]
    pub token: Address,
    pub limit_duration: u32,
    pub limit_value: i128,
}

/// Emits a [`TimeTransferLimitSet`] event.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `token` - The token whose limits changed.
/// * `limit_duration` - The window duration in ledgers.
/// * `limit_value` - The volume cap for the window.
pub fn emit_time_transfer_limit_set(
    e: &Env,
    token: &Address,
    limit_duration: u32,
    limit_value: i128,
) {
    TimeTransferLimitSet { token: token.clone(), limit_duration, limit_value }.publish(e);
}

/// Emitted when a time-window limit is removed.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TimeTransferLimitRemoved {
    #[topic]
    pub token: Address,
    pub limit_duration: u32,
}

/// Emits a [`TimeTransferLimitRemoved`] event.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `token` - The token whose limits changed.
/// * `limit_duration` - The window duration in ledgers that was removed.
pub fn emit_time_transfer_limit_removed(e: &Env, token: &Address, limit_duration: u32) {
    TimeTransferLimitRemoved { token: token.clone(), limit_duration }.publish(e);
}
