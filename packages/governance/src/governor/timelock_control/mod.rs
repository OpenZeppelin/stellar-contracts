//! # Governor Timelock Control Module
//!
//! Delays the execution of passed proposals through a timelock contract (see
//! [`crate::timelock`]). See [`GovernorTimelockControl`].
//!
//! ## Flow
//!
//! 1. **Queue**: [`queue`] moves a `Succeeded` proposal to `Queued` and
//!    schedules a single timelock operation. The operation calls back into the
//!    governor's own `execute`, with the timelock as `executor`, and becomes
//!    ready `delay` ledgers after the queuing ledger.
//! 2. **Execute**: once the operation is ready, anyone with the right to run it
//!    on the timelock (see its executor role) does so. The timelock calls the
//!    governor's `execute`, which uses [`execute`]: only the timelock may
//!    execute, and the proposal must be `Queued`. The governor, not the
//!    timelock, then calls the proposal's targets.
//! 3. **Cancel**: [`cancel`] cancels the timelock operation of a `Queued`
//!    proposal and then the proposal itself.
//!
//! Each step changes the proposal in the governor and the operation in the
//! timelock within the same transaction. If either side fails, neither
//! changes.
//!
//! Because the governor calls the targets, the governor is the address that
//! targets see as the caller. Assets moved by proposals, and roles on target
//! contracts, belong to the governor, not to the timelock. This differs from
//! Solidity's `GovernorTimelockControl`, where the timelock calls the targets.
//! For the same reason, the governor applies the actions'
//! [`Action::auth_entries`](crate::governor::Action::auth_entries). The
//! timelock only passes them on, as part of the arguments of the operation.
//!
//! The timelock operation ID is not stored. [`cancel`] computes it again from
//! the proposal's parameters and the timelock address, which is set once with
//! [`set_timelock`].
//!
//! ## Usage
//!
//! A governor sets the timelock with [`set_timelock`] in its constructor,
//! implements [`GovernorTimelockControl`], and writes [`Governor::queue`],
//! [`Governor::execute`] and [`Governor::cancel`] with the helpers above. See
//! the [`fungible-governor-timelock` example](https://github.com/OpenZeppelin/stellar-contracts/tree/main/examples/fungible-governor-timelock)
//! for a complete contract.
//!
//! ## Timelock Roles
//!
//! The governor needs the following setup to work with the timelock:
//!
//! - [`GovernorSettings::proposals_need_queuing`](crate::governor::GovernorSettings::proposals_need_queuing)
//!   returns `true`.
//! - The governor holds the **proposer** and **canceller** roles on the
//!   timelock.
//! - The governor must be the timelock's **only** proposer and canceller. The
//!   timelock is meant to be used only through the governor, and its roles must
//!   be restricted with RBAC so that only the governor can schedule and cancel
//!   operations on it.
//! - Role setup is controlled by the timelock's admin, not by the governor, and
//!   the admin must be trusted. Only the admin can change the timelock's delay
//!   and roles: proposals can't call the timelock contract. When a proposal
//!   runs, the timelock calls the governor, which calls the targets, so the
//!   timelock is still running, and Soroban rejects calls into a contract that
//!   is already running. A proposal that targets the timelock stays `Queued`
//!   until it is cancelled.
//!
//! With other proposers or cancellers, the governor and the timelock are no
//! longer guaranteed to stay in sync, and the delay can be skipped:
//!
//! - Another proposer can schedule the governor's exact operation first (all
//!   its inputs are public once the proposal exists). The governor's `queue`
//!   then fails, and the proposal can never be queued.
//! - Another proposer can also schedule the same call to the governor's
//!   `execute` as a separate operation (under a different salt, for example),
//!   while the vote is still running, and let its delay pass early. Once the
//!   proposal is `Queued`, that operation executes it immediately: the call
//!   comes from the timelock and the proposal is `Queued`, so the governor's
//!   [`execute`] accepts it. The proposal still had to pass the vote, but it
//!   skips the delay that lets token holders react before it takes effect.
//! - If the timelock allows any address other than the governor to call
//!   `cancel`, the timelock and governor states can drift apart, and they're no
//!   longer guaranteed to stay in sync. An operation cancelled directly in the
//!   timelock leaves its proposal `Queued`, and the governor's [`cancel`] then
//!   fails in the timelock.
//!
//! ## Changing the Timelock
//!
//! The timelock address is set once and the library provides no function to
//! change it. See [`GovernorTimelockControl::timelock`] for what a change
//! involves.

pub mod storage;

#[cfg(test)]
mod test;

use soroban_sdk::{contracttrait, Address, Env};

pub use crate::governor::timelock_control::storage::{
    cancel, execute, get_timelock, queue, set_timelock, GovernorTimelockStorageKey,
};
use crate::governor::Governor;

/// A governor whose proposals are delayed through a timelock contract.
///
/// The proposal lifecycle stays in [`Governor`]: a contract implementing
/// this trait writes [`Governor::queue`], [`Governor::execute`] and
/// [`Governor::cancel`] with the helpers [`queue`], [`execute`] and
/// [`cancel`]. See the [module
/// documentation](crate::governor::timelock_control) for the flow and the
/// required timelock setup.
#[contracttrait]
pub trait GovernorTimelockControl: Governor {
    /// Returns the address of the timelock contract.
    ///
    /// By design, the library's [`set_timelock`] can be called only once, and
    /// no function for updating the timelock afterwards is provided. The
    /// timelock decides when passed proposals execute, so changing it is a
    /// critical operation, and it should not be one import away. For the rare
    /// deployment that does need to switch timelocks, a custom setter without
    /// the one-time check can be added to the contract, restricted to a role
    /// (e.g. held by an admin account or a multisig):
    ///
    /// ```ignore
    /// use stellar_governance::governor::GovernorTimelockStorageKey;
    /// use stellar_macros::only_role;
    ///
    /// #[contractimpl]
    /// impl MyGovernor {
    ///     #[only_role(caller, "timelock_manager")]
    ///     pub fn update_timelock(e: &Env, timelock: Address, caller: Address) {
    ///         e.storage().instance().set(&GovernorTimelockStorageKey::Timelock, &timelock);
    ///     }
    /// }
    /// ```
    ///
    /// Restricting the setter to the governor's own address instead
    /// (`e.current_contract_address().require_auth()`) makes it impossible to
    /// call. A passed proposal runs inside the governor's own `execute`, and
    /// Soroban rejects a contract calling itself. A direct call cannot be
    /// authorized either, because the governor has no `__check_auth`.
    ///
    /// Switching the timelock strands every proposal that is `Queued` at that
    /// moment, permanently:
    ///
    /// - Its operation in the old timelock can no longer execute it, because
    ///   the old timelock is no longer the allowed executor.
    /// - It cannot be cancelled either. [`cancel`] sends the operation ID to
    ///   the new timelock, which has no such operation and fails.
    ///
    /// A switch is therefore only safe while no proposal is `Queued`. Queued
    /// proposals can be found off-chain, from either side:
    ///
    /// - Governor: proposals with a `ProposalQueued` event and no later
    ///   `ProposalExecuted` or `ProposalCancelled` event, confirmed with
    ///   [`GovernorQueries::proposal_state`](crate::governor::GovernorQueries::proposal_state)
    ///   returning `Queued`.
    /// - Timelock: operations with an `OperationScheduled` event whose target
    ///   is the governor and no later `OperationExecuted` or
    ///   `OperationCancelled` event, confirmed with the timelock's
    ///   `get_operation_state` returning `Waiting` or `Ready`.
    ///
    /// Many RPC nodes keep events only for a limited time, so a complete
    /// history may need an indexer or an RPC node that keeps full history.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    ///
    /// # Errors
    ///
    /// * [`crate::governor::GovernorError::TimelockNotSet`] - Occurs if the
    ///   timelock contract has not been set.
    fn timelock(e: &Env) -> Address {
        storage::get_timelock(e)
    }
}
