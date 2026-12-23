//! # Timelock Module
//!
//! This module provides functionality for time-delayed execution of operations,
//! enabling governance mechanisms where actions must wait for a minimum delay
//! before execution.
//!
//! The timelock enforces a delay between scheduling an operation and executing
//! it, giving stakeholders time to review and potentially cancel dangerous
//! operations.
//!
//! # Core Concepts
//!
//! - **Operations**: Calls to be executed on target contracts, with the deeper
//!   calls each may authorize as the timelock (see [`Operation`])
//! - **Scheduling**: Proposing an operation with a delay period
//! - **Execution**: Running the operation after the delay has passed
//! - **Cancellation**: Removing a scheduled operation before execution
//! - **Predecessors**: Dependencies between operations (operation B requires
//!   operation A to be done first)
//!
//! # Usage
//!
//! Implement the [`Timelock`] trait on a contract to expose a standard
//! timelock interface. The trait generates a `TimelockClient` that other
//! contracts can use for type-safe cross-contract calls.
//!
//! The contract is responsible for:
//! - Authorization checks (who can schedule/execute/cancel)
//! - Initialization of minimum delay
//!
//! # Self-Administration
//!
//! A timelock can be its own admin, so that changes to its configuration
//! (minimum delay, roles) are scheduled and delayed like any other operation.
//! A proposer schedules an operation that targets the timelock itself, and
//! once it is ready, the admin function is called directly. The contract's
//! `__check_auth` accepts that call only for a ready operation (see
//! [`set_execute_operation`] and `examples/timelock-controller`). Such an
//! operation is scheduled with an empty `auth_entries`, and its
//! `__check_auth` must approve nothing else (see the security warning on
//! [`Timelock`]).
//!
//! This does not work when the timelock is used with a governor through
//! [`crate::governor::timelock_control`]. There the governor must be the only
//! proposer: it keeps the governor's and the timelock's states in sync, and
//! any other proposer (e.g. one added to make self-administration work) can
//! run a queued proposal without waiting for the delay (see the "Timelock
//! Roles" section of [`crate::governor::timelock_control`]). Every change to
//! the timelock then has to go through a governance proposal, and the governor
//! executes proposals from inside the timelock's own `execute`, so the call
//! back into the timelock is rejected as re-entry. In that setup, keeping an
//! external admin (e.g. a multisig) is recommended if the timelock's
//! configuration may need to change later.
//!
//! # Upgrading a Deployed Timelock
//!
//! An operation is found by its ID, which is a hash of the whole [`Operation`]
//! (see [`hash_operation`]). Earlier versions of this module had no
//! `auth_entries` and hashed the fields one by one instead. A timelock upgraded
//! from such a version still reads its stored operations, but it computes a
//! different ID for the same call, so an operation scheduled before the
//! upgrade can no longer be executed. A standalone timelock can still cancel it
//! by its ID. A governor using the timelock through
//! [`crate::governor::timelock_control`] cannot: it cancels by recomputing the
//! ID with the new hash, which matches no pending operation, so its `cancel`
//! fails. A proposal still `Queued` at the upgrade can then be neither executed
//! nor cancelled.
//!
//! The `OperationScheduled` and `OperationExecuted` events now carry
//! `auth_entries`, and `schedule`, `execute` and `hash_operation` take an
//! [`Operation`]. Off-chain clients that read or call these need updating, and
//! so does a governor that uses the timelock: one built on an earlier version
//! calls these functions with the old arguments, so its `queue` and `cancel`
//! fail against the upgraded timelock. The governor and the timelock must be
//! upgraded together.
//!
//! Before upgrading, every pending operation must be executed or cancelled.
//!
//! On a standalone timelock, whatever still has to run is scheduled again after
//! the upgrade. An operation that is scheduled again gets a new ID. Operations
//! linked by `predecessor` therefore have to be scheduled again in dependency
//! order, each with the new ID of its predecessor. An operation that names the
//! old ID of a cancelled predecessor can never be executed. A predecessor
//! executed before the upgrade stays done under its old ID, so that ID can
//! still be used.
//!
//! With a governor, every `Queued` proposal must be executed or cancelled
//! through the governor. It should be executed where possible, because a
//! cancelled proposal can't be queued again and its vote is lost. If its calls
//! are still wanted, they have to be proposed and voted on again. Before the
//! upgrade, that also takes a different description, because the governor
//! rejects a proposal with the same actions and description as an existing one.
//!
//! # Examples
//!
//! - `examples/timelock-controller`: A standalone role-based timelock
//!   controller with proposer/executor/canceller roles and self-administration
//!   mechanism.
//! - `examples/fungible-governor-timelock`: A governor contract that integrates
//!   with a timelock, scheduling and executing governance proposals through the
//!   timelock delay mechanism.

mod storage;

#[cfg(test)]
mod test;

use soroban_sdk::{
    auth::InvokerContractAuthEntry, contracterror, contractevent, contracttrait, Address, BytesN,
    Env, Symbol, Val, Vec,
};

pub use crate::timelock::storage::{
    cancel_operation, execute_operation, get_min_delay, get_operation_ledger, get_operation_state,
    hash_operation, is_operation_done, is_operation_pending, is_operation_ready, operation_exists,
    schedule_operation, set_execute_operation, set_min_delay, Operation, OperationState,
    TimelockStorageKey,
};

/// Trait for timelock controller contracts.
///
/// The `Timelock` trait defines the interface for time-delayed execution of
/// operations, enabling governance mechanisms where actions must wait for a
/// minimum delay before execution. Implementing this trait generates a
/// `TimelockClient` that other contracts can use for type-safe cross-contract
/// calls.
///
/// # Methods Without Default Implementation
///
/// The following methods have no default implementation because they require
/// access-control logic that varies per contract:
///
/// - [`Timelock::schedule`]
/// - [`Timelock::execute`]
/// - [`Timelock::cancel`]
/// - [`Timelock::update_delay`]
///
/// # Security Warning
///
/// The timelock's address can authorize a call by making it directly, through
/// the [`Operation::auth_entries`] of an executed operation, or through its own
/// `__check_auth` if the contract implements one (is a custom account), as
/// `examples/timelock-controller` does for self-administration. Such a
/// `__check_auth` must approve only calls to the timelock contract itself
/// that match a scheduled operation that is ready, and must reject every other
/// call. If it approved anything else, for example a token transfer from the
/// timelock, whoever satisfies it could move the timelock's assets or act as
/// the timelock without waiting for the delay. It must also accept exactly one
/// call per authorization entry: the host passes every call listed in the
/// entry, including nested calls that are never made, and an operation approved
/// for such a call would be marked as executed without running. Deeper calls of
/// an operation are authorized through [`Operation::auth_entries`], never by
/// widening `__check_auth`.
#[contracttrait]
pub trait Timelock {
    /// Returns the minimum delay in ledgers required for operations.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    ///
    /// # Errors
    ///
    /// * [`TimelockError::MinDelayNotSet`] - If the minimum delay has not been
    ///   initialized.
    fn get_min_delay(e: &Env) -> u32 {
        storage::get_min_delay(e)
    }

    /// Computes the unique identifier of an operation (see [`hash_operation`]).
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `operation` - The operation to hash.
    fn hash_operation(e: &Env, operation: Operation) -> BytesN<32> {
        storage::hash_operation(e, &operation)
    }

    /// Returns the ledger sequence number at which an operation becomes ready.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `operation_id` - The unique identifier of the operation.
    fn get_operation_ledger(e: &Env, operation_id: BytesN<32>) -> u32 {
        storage::get_operation_ledger(e, &operation_id)
    }

    /// Returns the current state of an operation.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `operation_id` - The unique identifier of the operation.
    fn get_operation_state(e: &Env, operation_id: BytesN<32>) -> OperationState {
        storage::get_operation_state(e, &operation_id)
    }

    /// Schedules an operation for execution after a delay and returns the
    /// unique operation identifier.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `operation` - The operation to schedule. Its `predecessor` is
    ///   `BytesN::<32>::from_array(e, &[0u8; 32])` for no predecessor, and its
    ///   `salt` allows scheduling the same call multiple times with different
    ///   IDs.
    /// * `delay` - The delay in ledgers before the operation can be executed.
    /// * `proposer` - The address proposing the operation.
    ///
    /// # Errors
    ///
    /// * [`TimelockError::OperationAlreadyScheduled`] - If an operation with
    ///   the same ID is already scheduled.
    /// * [`TimelockError::InsufficientDelay`] - If `delay` is less than the
    ///   minimum required delay.
    /// * [`TimelockError::MinDelayNotSet`] - If the minimum delay has not been
    ///   initialized.
    ///
    /// # Events
    ///
    /// * topics - `["operation_scheduled", id: BytesN<32>, target: Address]`
    /// * data - `[function: Symbol, args: Vec<Val>, auth_entries:
    ///   Vec<InvokerContractAuthEntry>, predecessor: BytesN<32>, salt:
    ///   BytesN<32>, delay: u32]`
    ///
    /// # Notes
    ///
    /// * Authorization for `proposer` is required.
    /// * The implementer must verify that `proposer` has the appropriate role
    ///   and call [`schedule_operation`].
    ///
    /// # Example
    ///
    /// ```ignore
    /// fn schedule(e: &Env, operation: Operation, delay: u32, proposer: Address) -> BytesN<32> {
    ///     proposer.require_auth();
    ///     ensure_role(e, &PROPOSER_ROLE, &proposer);
    ///     schedule_operation(e, &operation, delay)
    /// }
    /// ```
    fn schedule(e: &Env, operation: Operation, delay: u32, proposer: Address) -> BytesN<32>;

    /// Executes a scheduled operation that is ready and returns the result of
    /// the target contract invocation.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `operation` - The operation to execute, exactly as it was scheduled.
    /// * `executor` - The address executing the operation, or `None` if open
    ///   execution is allowed.
    ///
    /// # Errors
    ///
    /// * [`TimelockError::InvalidOperationState`] - If the operation is not in
    ///   the `Ready` state.
    /// * [`TimelockError::UnexecutedPredecessor`] - If the predecessor
    ///   operation has not been executed.
    ///
    /// # Events
    ///
    /// * topics - `["operation_executed", id: BytesN<32>, target: Address]`
    /// * data - `[function: Symbol, args: Vec<Val>, auth_entries:
    ///   Vec<InvokerContractAuthEntry>, predecessor: BytesN<32>, salt:
    ///   BytesN<32>]`
    ///
    /// # Notes
    ///
    /// * Authorization for `executor` is optional (open execution is allowed
    ///   when `executor` is `None`).
    /// * The implementer must call [`execute_operation`].
    ///
    /// # Example
    ///
    /// ```ignore
    /// fn execute(e: &Env, operation: Operation, executor: Option<Address>) -> Val {
    ///     if let Some(ref exec) = executor {
    ///         exec.require_auth();
    ///         ensure_role(e, &EXECUTOR_ROLE, exec);
    ///     }
    ///     execute_operation(e, &operation)
    /// }
    /// ```
    fn execute(e: &Env, operation: Operation, executor: Option<Address>) -> Val;

    /// Cancels a pending operation.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `operation_id` - The unique identifier of the operation to cancel.
    /// * `canceller` - The address cancelling the operation.
    ///
    /// # Errors
    ///
    /// * [`TimelockError::InvalidOperationState`] - If the operation is not in
    ///   a pending state (it was never scheduled, or it was already executed or
    ///   cancelled).
    ///
    /// # Events
    ///
    /// * topics - `["operation_cancelled", id: BytesN<32>]`
    /// * data - `[]`
    ///
    /// # Notes
    ///
    /// * Authorization for `canceller` is required.
    /// * The implementer must verify that `canceller` has the appropriate role
    ///   and call [`cancel_operation`].
    ///
    /// # Example
    ///
    /// ```ignore
    /// fn cancel(e: &Env, operation_id: BytesN<32>, canceller: Address) {
    ///     canceller.require_auth();
    ///     ensure_role(e, &CANCELLER_ROLE, &canceller);
    ///     cancel_operation(e, &operation_id);
    /// }
    /// ```
    fn cancel(e: &Env, operation_id: BytesN<32>, canceller: Address);

    /// Updates the minimum delay for future operations.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `new_delay` - The new minimum delay in ledgers.
    /// * `operator` - The address updating the delay.
    ///
    /// # Events
    ///
    /// * topics - `["min_delay_changed"]`
    /// * data - `[old_delay: u32, new_delay: u32]`
    ///
    /// # Notes
    ///
    /// * The implementer must verify that `operator` has administrative
    ///   privileges and call [`set_min_delay`].
    fn update_delay(e: &Env, new_delay: u32, operator: Address);
}

// ################## ERRORS ##################

/// Errors that can occur in timelock operations.
#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum TimelockError {
    /// The operation is already scheduled
    OperationAlreadyScheduled = 4000,
    /// The delay is less than the minimum required delay
    InsufficientDelay = 4001,
    /// The operation is not in the expected state
    InvalidOperationState = 4002,
    /// A predecessor operation has not been executed yet
    UnexecutedPredecessor = 4003,
    /// The caller is not authorized to perform this action
    Unauthorized = 4004,
    /// The minimum delay has not been set
    MinDelayNotSet = 4005,
    /// The operation has not been scheduled
    OperationNotScheduled = 4006,
}

// ################## CONSTANTS ##################

const DAY_IN_LEDGERS: u32 = 17280;

/// TTL threshold for extending storage entries (in ledgers)
pub const TIMELOCK_EXTEND_AMOUNT: u32 = 30 * DAY_IN_LEDGERS;

/// TTL extension amount for storage entries (in ledgers)
pub const TIMELOCK_TTL_THRESHOLD: u32 = TIMELOCK_EXTEND_AMOUNT - DAY_IN_LEDGERS;

/// Sentinel value for an operation that has not been scheduled.
pub const UNSET_LEDGER: u32 = 0;

/// Sentinel value used to mark an operation as done.
/// Using 1 instead of 0 to distinguish from unset operations.
pub const DONE_LEDGER: u32 = 1;

// ################## EVENTS ##################

/// Event emitted when the minimum delay is changed.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MinDelayChanged {
    pub old_delay: u32,
    pub new_delay: u32,
}

/// Emits an event when the minimum delay is changed.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `old_delay` - The previous minimum delay value.
/// * `new_delay` - The new minimum delay value.
pub fn emit_min_delay_changed(e: &Env, old_delay: u32, new_delay: u32) {
    MinDelayChanged { old_delay, new_delay }.publish(e);
}

/// Event emitted when an operation is scheduled.
#[contractevent]
#[derive(Clone, Eq, PartialEq)]
pub struct OperationScheduled {
    #[topic]
    pub id: BytesN<32>,
    #[topic]
    pub target: Address,
    pub function: Symbol,
    pub args: Vec<Val>,
    pub auth_entries: Vec<InvokerContractAuthEntry>,
    pub predecessor: BytesN<32>,
    pub salt: BytesN<32>,
    pub delay: u32,
}

// `InvokerContractAuthEntry` does not implement `Debug`, so `Debug` can't be
// derived. Only the number of auth entries is shown.
impl core::fmt::Debug for OperationScheduled {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("OperationScheduled")
            .field("id", &self.id)
            .field("target", &self.target)
            .field("function", &self.function)
            .field("args", &self.args)
            .field("auth_entries", &self.auth_entries.len())
            .field("predecessor", &self.predecessor)
            .field("salt", &self.salt)
            .field("delay", &self.delay)
            .finish()
    }
}

/// Emits an event when an operation is scheduled.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `id` - The unique identifier of the operation.
/// * `operation` - The scheduled operation.
/// * `delay` - The delay in ledgers.
pub fn emit_operation_scheduled(e: &Env, id: &BytesN<32>, operation: &Operation, delay: u32) {
    OperationScheduled {
        id: id.clone(),
        target: operation.target.clone(),
        function: operation.function.clone(),
        args: operation.args.clone(),
        auth_entries: operation.auth_entries.clone(),
        predecessor: operation.predecessor.clone(),
        salt: operation.salt.clone(),
        delay,
    }
    .publish(e);
}

/// Event emitted when an operation is executed.
#[contractevent]
#[derive(Clone, Eq, PartialEq)]
pub struct OperationExecuted {
    #[topic]
    pub id: BytesN<32>,
    #[topic]
    pub target: Address,
    pub function: Symbol,
    pub args: Vec<Val>,
    pub auth_entries: Vec<InvokerContractAuthEntry>,
    pub predecessor: BytesN<32>,
    pub salt: BytesN<32>,
}

// `InvokerContractAuthEntry` does not implement `Debug`, so `Debug` can't be
// derived. Only the number of auth entries is shown.
impl core::fmt::Debug for OperationExecuted {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("OperationExecuted")
            .field("id", &self.id)
            .field("target", &self.target)
            .field("function", &self.function)
            .field("args", &self.args)
            .field("auth_entries", &self.auth_entries.len())
            .field("predecessor", &self.predecessor)
            .field("salt", &self.salt)
            .finish()
    }
}

/// Emits an event when an operation is executed.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `id` - The unique identifier of the operation.
/// * `operation` - The executed operation.
pub fn emit_operation_executed(e: &Env, id: &BytesN<32>, operation: &Operation) {
    OperationExecuted {
        id: id.clone(),
        target: operation.target.clone(),
        function: operation.function.clone(),
        args: operation.args.clone(),
        auth_entries: operation.auth_entries.clone(),
        predecessor: operation.predecessor.clone(),
        salt: operation.salt.clone(),
    }
    .publish(e);
}

/// Event emitted when an operation is cancelled.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OperationCancelled {
    #[topic]
    pub id: BytesN<32>,
}

/// Emits an event when an operation is cancelled.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `id` - The unique identifier of the operation.
pub fn emit_operation_cancelled(e: &Env, id: &BytesN<32>) {
    OperationCancelled { id: id.clone() }.publish(e);
}
