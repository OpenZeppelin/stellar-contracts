//! # Governor Timelock Control Storage Module
//!
//! The storage key for the timelock address, its setter and getter, and the
//! helpers that queue, execute and cancel proposals through the timelock.

use soroban_sdk::{
    contracttype, panic_with_error, Address, BytesN, Env, IntoVal, Symbol, Val, Vec,
};

use crate::{
    governor::{
        get_proposal_core, hash_proposal, storage as governor_storage, GovernorError, ProposalState,
    },
    timelock::{Operation, TimelockClient},
};

// ################## STORAGE KEYS ##################

/// Storage keys for the governor's timelock extension.
#[derive(Clone)]
#[contracttype]
pub enum GovernorTimelockStorageKey {
    /// The timelock contract the governor schedules proposals through.
    Timelock,
}

// ################## QUERY STATE ##################

/// Returns the address of the timelock contract.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
///
/// # Errors
///
/// * [`GovernorError::TimelockNotSet`] - Occurs if the timelock contract has
///   not been set.
pub fn get_timelock(e: &Env) -> Address {
    e.storage()
        .instance()
        .get(&GovernorTimelockStorageKey::Timelock)
        .unwrap_or_else(|| panic_with_error!(e, GovernorError::TimelockNotSet))
}

// ################## CHANGE STATE ##################

/// Sets the address of the timelock contract.
///
/// This function can only be called **once**. It is expected to be called
/// during the constructor of the governor contract. Subsequent calls will
/// fail with [`GovernorError::TimelockAlreadySet`]. See
/// [`crate::governor::GovernorTimelockControl::timelock`] for why no update
/// function is provided, and what changing the timelock involves.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `timelock` - The address of the timelock contract.
///
/// # Errors
///
/// * [`GovernorError::TimelockAlreadySet`] - Occurs if the timelock contract
///   has already been set.
///
/// # Security Warning
///
/// ⚠️ SECURITY RISK: This function has NO AUTHORIZATION CONTROLS ⚠️
///
/// It is the responsibility of the implementer to establish appropriate
/// access controls to ensure that only authorized accounts can call this
/// function.
pub fn set_timelock(e: &Env, timelock: &Address) {
    let key = GovernorTimelockStorageKey::Timelock;
    if e.storage().instance().has(&key) {
        panic_with_error!(e, GovernorError::TimelockAlreadySet);
    }
    e.storage().instance().set(&key, timelock);
}

/// Queues a succeeded proposal and schedules it in the timelock. Returns the
/// proposal ID.
///
/// First, the proposal moves from `Succeeded` to `Queued` through
/// [`crate::governor::queue`]. Then a single timelock operation is scheduled
/// that calls back into this governor's `execute` with the proposal's
/// parameters and the timelock's address as `executor`. The operation uses a
/// zero predecessor and `description_hash` as salt, and is scheduled with
/// `delay`. Both the timelock and the governor count the delay from the ledger
/// in which `queue` runs, so the operation becomes ready at the `eta` the
/// governor emits. The timelock rejects a delay below its minimum delay.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `targets` - The addresses of contracts to call.
/// * `functions` - The function names to invoke on each target.
/// * `args` - The arguments for each function call.
/// * `description_hash` - The hash of the proposal description.
/// * `delay` - The number of ledgers to wait before the proposal becomes
///   executable, counted from the ledger in which `queue` runs.
/// * `state` - The proposal's current state, as returned by
///   [`GovernorQueries::proposal_state`](crate::governor::GovernorQueries::proposal_state).
///
/// # Errors
///
/// * [`GovernorError::TimelockNotSet`] - Occurs if the timelock contract has
///   not been set.
/// * refer to [`crate::governor::queue`] errors.
/// * refer to the timelock's `schedule` errors (e.g.
///   [`crate::timelock::TimelockError::InsufficientDelay`] or
///   [`crate::timelock::TimelockError::OperationAlreadyScheduled`]), and to its
///   access-control errors if the governor does not hold the proposer role.
///
/// # Events
///
/// * topics - `["proposal_queued", proposal_id: BytesN<32>]`
/// * data - `[eta: u32]`
///
/// The timelock emits its own event for the scheduled operation.
///
/// # Security Warning
///
/// ⚠️ SECURITY RISK: This function has NO AUTHORIZATION CONTROLS ⚠️
///
/// It is the responsibility of the implementer to establish appropriate
/// access controls to ensure that only authorized accounts can call this
/// function.
///
/// Whoever can call this function chooses the timelock delay.
/// There is no upper bound: with open queueing, anyone can queue a passed
/// proposal with an arbitrarily long delay and keep it from executing.
/// Restricting `queue` (e.g. checking `operator` against a role) to trusted
/// accounts prevents this.
///
/// The `state` argument is trusted as given. It must come from
/// [`GovernorQueries::proposal_state`](crate::governor::GovernorQueries::proposal_state);
/// passing any other value (e.g. a hardcoded `Succeeded`) bypasses the
/// outcome of the vote.
pub fn queue(
    e: &Env,
    targets: Vec<Address>,
    functions: Vec<Symbol>,
    args: Vec<Vec<Val>>,
    description_hash: &BytesN<32>,
    delay: u32,
    state: ProposalState,
) -> BytesN<32> {
    let timelock = get_timelock(e);
    let operation = callback_operation(e, &targets, &functions, &args, description_hash, &timelock);

    let proposal_id =
        governor_storage::queue(e, targets, functions, args, description_hash, delay, state);

    TimelockClient::new(e, &timelock).schedule(
        &operation.target,
        &operation.function,
        &operation.args,
        &operation.predecessor,
        &operation.salt,
        &delay,
        &e.current_contract_address(),
    );

    proposal_id
}

/// Executes a queued proposal on behalf of the timelock. Returns the
/// proposal ID.
///
/// Only the stored timelock can execute: `executor` must be its address, and
/// `executor` must authorize the call. When the timelock runs the operation
/// scheduled by [`queue`], it is the direct caller of the governor, so this
/// authorization needs no signature. The proposal must be `Queued`, whatever
/// [`GovernorSettings::proposals_need_queuing`](crate::governor::GovernorSettings::proposals_need_queuing)
/// returns; a contract using this helper is expected to return `true` there.
///
/// The authorization check relies on the timelock not authorizing calls to
/// the governor that it did not make itself. The timelock controller
/// example only authorizes calls to its own functions.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `targets` - The addresses of contracts to call.
/// * `functions` - The function names to invoke on each target.
/// * `args` - The arguments for each function call.
/// * `description_hash` - The hash of the proposal description.
/// * `executor` - The address executing the proposal. Must be the timelock.
/// * `state` - The proposal's current state, as returned by
///   [`GovernorQueries::proposal_state`](crate::governor::GovernorQueries::proposal_state).
///
/// # Errors
///
/// * [`GovernorError::TimelockNotSet`] - Occurs if the timelock contract has
///   not been set.
/// * [`GovernorError::UnauthorizedExecutor`] - Occurs if `executor` is not the
///   timelock contract.
/// * refer to [`crate::governor::execute`] errors.
///
/// # Events
///
/// * topics - `["proposal_executed", proposal_id: BytesN<32>]`
/// * data - `[]`
///
/// # Notes
///
/// * Authorization for `executor` is required. The function calling this helper
///   must not authorize `executor` again.
///
/// # Security Warning
///
/// The `state` argument is trusted as given. It must come from
/// [`GovernorQueries::proposal_state`](crate::governor::GovernorQueries::proposal_state);
/// passing any other value (e.g. a hardcoded `Queued`) bypasses the outcome
/// of the vote.
pub fn execute(
    e: &Env,
    targets: Vec<Address>,
    functions: Vec<Symbol>,
    args: Vec<Vec<Val>>,
    description_hash: &BytesN<32>,
    executor: &Address,
    state: ProposalState,
) -> BytesN<32> {
    // Without this check, anyone could pass their own address, authorize it,
    // and execute a queued proposal before its delay.
    if *executor != get_timelock(e) {
        panic_with_error!(e, GovernorError::UnauthorizedExecutor);
    }
    // Without this one, anyone could pass the timelock's address.
    executor.require_auth();

    // Queueing is required here regardless of `proposals_need_queuing`, so the
    // timelock can only execute proposals that went through `queue`.
    governor_storage::execute(e, targets, functions, args, description_hash, true, state)
}

/// Cancels a proposal, and its timelock operation if it is queued. Returns
/// the proposal ID.
///
/// If the proposal is `Queued`, the ID of its timelock operation is computed
/// again from the proposal's parameters (by the timelock itself, through its
/// `hash_operation`), and the operation is cancelled in the timelock. Then
/// the proposal is cancelled through [`crate::governor::cancel`]. A proposal
/// that is not queued has no timelock operation, so only the second step
/// runs.
///
/// The state of the operation in the timelock is not checked. If the
/// timelock allows any address other than the governor to call `cancel`, the
/// timelock and governor states can drift apart, and they're no longer
/// guaranteed to stay in sync. For example, if the operation was already
/// cancelled directly in the timelock, this function fails and the proposal
/// stays `Queued`. The timelock should only be used through the governor.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `targets` - The addresses of contracts to call.
/// * `functions` - The function names to invoke on each target.
/// * `args` - The arguments for each function call.
/// * `description_hash` - The hash of the proposal description.
///
/// # Errors
///
/// * [`GovernorError::ProposalNotFound`] - Occurs if the proposal does not
///   exist.
/// * [`GovernorError::TimelockNotSet`] - Occurs if the proposal is queued and
///   the timelock contract has not been set.
/// * refer to [`crate::governor::cancel`] errors.
/// * refer to the timelock's `cancel` errors (e.g.
///   [`crate::timelock::TimelockError::InvalidOperationState`] if the operation
///   is no longer pending), and to its access-control errors if the governor
///   does not hold the canceller role.
///
/// # Events
///
/// * topics - `["proposal_cancelled", proposal_id: BytesN<32>]`
/// * data - `[]`
///
/// The timelock emits its own event for the cancelled operation.
///
/// # Security Warning
///
/// ⚠️ SECURITY RISK: This function has NO AUTHORIZATION CONTROLS ⚠️
///
/// It is the responsibility of the implementer to establish appropriate
/// access controls to ensure that only authorized accounts can call this
/// function.
pub fn cancel(
    e: &Env,
    targets: Vec<Address>,
    functions: Vec<Symbol>,
    args: Vec<Vec<Val>>,
    description_hash: &BytesN<32>,
) -> BytesN<32> {
    let proposal_id = hash_proposal(e, &targets, &functions, &args, description_hash);

    // `Queued` is always stored, so the stored state is enough here.
    if get_proposal_core(e, &proposal_id).state == ProposalState::Queued {
        let timelock = get_timelock(e);
        let operation =
            callback_operation(e, &targets, &functions, &args, description_hash, &timelock);
        let client = TimelockClient::new(e, &timelock);
        let operation_id = client.hash_operation(
            &operation.target,
            &operation.function,
            &operation.args,
            &operation.predecessor,
            &operation.salt,
        );
        client.cancel(&operation_id, &e.current_contract_address());
    }

    governor_storage::cancel(e, targets, functions, args, description_hash)
}

// ################## LOW-LEVEL HELPERS ##################

/// Builds the timelock operation that calls back into this governor's
/// `execute` for a proposal.
///
/// [`queue`] schedules this operation and [`cancel`] recomputes its ID from
/// it, so the two always agree on the operation.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `targets` - The addresses of contracts to call.
/// * `functions` - The function names to invoke on each target.
/// * `args` - The arguments for each function call.
/// * `description_hash` - The hash of the proposal description.
/// * `timelock` - The address of the timelock contract, passed as `executor`.
fn callback_operation(
    e: &Env,
    targets: &Vec<Address>,
    functions: &Vec<Symbol>,
    args: &Vec<Vec<Val>>,
    description_hash: &BytesN<32>,
    timelock: &Address,
) -> Operation {
    Operation {
        target: e.current_contract_address(),
        function: Symbol::new(e, "execute"),
        args: (
            targets.clone(),
            functions.clone(),
            args.clone(),
            description_hash.clone(),
            timelock.clone(),
        )
            .into_val(e),
        predecessor: BytesN::from_array(e, &[0u8; 32]),
        salt: description_hash.clone(),
    }
}
