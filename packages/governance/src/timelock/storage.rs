use soroban_sdk::{
    auth::InvokerContractAuthEntry, contracttype, panic_with_error, xdr::ToXdr, Address, BytesN,
    Env, Symbol, Val, Vec,
};

use crate::timelock::{
    emit_min_delay_changed, emit_operation_cancelled, emit_operation_executed,
    emit_operation_scheduled, TimelockError, DONE_LEDGER, TIMELOCK_EXTEND_AMOUNT,
    TIMELOCK_TTL_THRESHOLD, UNSET_LEDGER,
};

// ################## TYPES ##################

/// An operation to be executed by the timelock: one call, made after the
/// delay has passed, plus the deeper calls it may authorize.
///
/// When the operation is executed, the timelock calls `target.function(args)`.
/// In Soroban, a contract automatically approves the calls it makes itself, so
/// if `target` asks for the timelock's approval (calls `require_auth` on the
/// timelock's address), that check passes. But `target` may in turn call other
/// contracts that also ask for the timelock's approval, for example a token
/// transfer from the timelock. The timelock did not make those calls, so they
/// are not approved automatically. `auth_entries` lists them, so that the
/// timelock approves them in advance.
///
/// # Authorizing Deeper Calls
///
/// Some targets need the timelock's authorization one level down. A vault's
/// `deposit(assets, receiver, from, operator)` with `from` and `operator` set
/// to the timelock, for example, calls `token.transfer(timelock, vault,
/// assets)`. The token requires the timelock's authorization, but its direct
/// caller is the vault, not the timelock. Listing the transfer in
/// `auth_entries` lets it pass:
///
/// ```ignore
/// Operation {
///     target: vault.clone(),
///     function: Symbol::new(e, "deposit"),
///     args: (assets, timelock.clone(), timelock.clone(), timelock.clone()).into_val(e),
///     auth_entries: vec![
///         e,
///         InvokerContractAuthEntry::Contract(SubContractInvocation {
///             context: ContractContext {
///                 contract: token,
///                 fn_name: Symbol::new(e, "transfer"),
///                 args: (timelock.clone(), vault, assets).into_val(e),
///             },
///             sub_invocations: vec![e],
///         }),
///     ],
///     predecessor: BytesN::from_array(e, &[0u8; 32]),
///     salt,
/// }
/// ```
///
/// Right before calling `target`, the timelock passes `auth_entries` to
/// `Env::authorize_as_current_contract`. The host then applies them as
/// follows:
///
/// - An entry authorizes a deeper call only if the contract, the function name
///   and every argument are equal. A transfer of another amount, or to another
///   recipient, is not authorized.
/// - The arguments compared are the ones the called contract asks the timelock
///   to authorize. With `require_auth()` these are all the arguments of the
///   call. With `require_auth_for_args()` the contract chooses them and can
///   leave some of the call's arguments out, so one entry can match calls that
///   differ in the arguments left out.
/// - Each entry authorizes one call. A target that makes the same deeper call
///   twice needs the entry listed twice.
/// - Entries that no call uses are ignored.
/// - Every entry kind is accepted, including contract deployments with the
///   timelock as the deployer (`CreateContractHostFn` and
///   `CreateContractWithCtorHostFn`), for example through a factory.
///
/// The entries are part of the operation ID, so they are fixed when the
/// operation is scheduled, appear in the
/// [`crate::timelock::OperationScheduled`] event during the delay, and cannot
/// be changed by the executor. They can let `target` move the timelock's
/// assets, so they deserve the same scrutiny as the call itself.
///
/// The arguments of a deeper call must be known when the operation is
/// scheduled. A deeper call whose arguments are computed during execution
/// cannot be listed: for example the assets a vault's `mint(shares)` pulls at
/// the exchange rate of that moment, or an amount reduced by a transfer fee.
/// Such an operation needs an intermediate contract that authorizes the deeper
/// call itself.
///
/// # Self-Administration
///
/// An operation can also change the timelock's own settings, for example its
/// minimum delay. The timelock cannot run such an operation by calling
/// itself, because Soroban rejects a call back into a contract that is already
/// running (re-entry). Instead, the admin function (e.g. `update_delay`) is
/// called directly, from outside. The timelock is its own admin and the
/// function is admin-gated, so the host asks the timelock to approve the call
/// through its `__check_auth`. There, the timelock checks that a matching
/// operation is scheduled and ready, and marks it as executed (see
/// [`set_execute_operation`] and `examples/timelock-controller`).
///
/// This path never goes through [`execute_operation`], so `auth_entries` would
/// never be applied. Such an operation is therefore scheduled with an empty
/// list: `__check_auth` rebuilds the operation from the call it approves with
/// an empty list, so an operation scheduled with entries is not found.
///
/// # Which Calls to List
///
/// In Soroban, a call a contract makes itself is authorized by that contract
/// automatically. The timelock makes the call to `target`, so that call is
/// authorized without any entry, even when `target` calls `require_auth` on
/// the timelock's address. Only the calls further down that check the
/// timelock's authorization go into `auth_entries`. Contracts in between that
/// check nothing are not listed.
///
/// The call to `target` must not be listed. The host never uses an entry for
/// it, so the calls nested inside that entry are not authorized either, and
/// the execution fails. For example, take a vault whose `pull(from, amount)`
/// calls `from.require_auth()` and then `token.transfer(from, vault, amount)`:
///
/// ```text
/// timelock
///  └─ vault.pull(timelock, 100)                      authorized automatically
///      └─ token.transfer(timelock, vault, 100)       needs an entry
/// ```
///
/// The right list has a single entry, for `token.transfer(timelock, vault,
/// 100)`, with no `sub_invocations`. A list with an entry for
/// `vault.pull(timelock, 100)` and the transfer nested inside it fails,
/// because the `vault.pull` entry is never used.
///
/// `sub_invocations` is for a deeper call that itself makes another call
/// checking the timelock's authorization. With a router between the timelock
/// and the same vault, both `vault.pull` and `token.transfer` are deeper calls:
///
/// ```text
/// timelock
///  └─ router.route(...)                              checks nothing, not listed
///      └─ vault.pull(timelock, 100)                  needs an entry
///          └─ token.transfer(timelock, vault, 100)   needs an entry, nested in the one above
/// ```
///
/// Here the list has one entry, for `vault.pull(timelock, 100)`, with the
/// entry for `token.transfer(timelock, vault, 100)` in its `sub_invocations`.
///
/// See the security warning on [`crate::timelock::Timelock`] about
/// `__check_auth`.
#[contracttype]
#[derive(Clone, Eq, PartialEq)]
pub struct Operation {
    /// The contract address to call
    pub target: Address,
    /// The function name to invoke on the target contract
    pub function: Symbol,
    /// The serialized arguments to pass to the function
    pub args: Vec<Val>,
    /// The calls deeper in the call tree of `target` that the timelock
    /// authorizes. Empty when `target` needs no authorization from the
    /// timelock beyond the direct call.
    pub auth_entries: Vec<InvokerContractAuthEntry>,
    /// Hash of a predecessor operation that must be executed first.
    /// Use BytesN::<32>::from_array(&[0u8; 32]) for no predecessor.
    pub predecessor: BytesN<32>,
    /// A salt value for operation uniqueness.
    /// Allows scheduling the same operation multiple times with different IDs.
    pub salt: BytesN<32>,
}

// `InvokerContractAuthEntry` does not implement `Debug`, so `Debug` can't be
// derived. Only the number of auth entries is shown.
impl core::fmt::Debug for Operation {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Operation")
            .field("target", &self.target)
            .field("function", &self.function)
            .field("args", &self.args)
            .field("auth_entries", &self.auth_entries.len())
            .field("predecessor", &self.predecessor)
            .field("salt", &self.salt)
            .finish()
    }
}

/// The state of an operation in the timelock system.
#[contracttype]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum OperationState {
    /// Operation has not been scheduled
    Unset,
    /// Operation is scheduled but the delay period has not passed
    Waiting,
    /// Operation is ready to be executed (delay has passed)
    Ready,
    /// Operation has been executed
    Done,
}

/// Storage keys for the timelock module.
#[derive(Clone)]
#[contracttype]
pub enum TimelockStorageKey {
    /// Minimum delay in ledgers for operations
    MinDelay,
    /// Maps operation ID to the ledger sequence number when it will be in a
    /// [`OperationState::Ready`] state (Note: value is 0 for
    /// [`OperationState::Unset`], 1 for [`OperationState::Done`]).
    OperationLedger(BytesN<32>),
}

// ################## QUERY STATE ##################

/// Returns the minimum delay in ledgers required for operations.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
///
/// # Returns
///
/// The minimum delay in ledgers.
///
/// # Errors
///
/// * [`TimelockError::MinDelayNotSet`] - If the minimum delay has not been set.
pub fn get_min_delay(e: &Env) -> u32 {
    e.storage()
        .instance()
        .get(&TimelockStorageKey::MinDelay)
        .unwrap_or_else(|| panic_with_error!(e, TimelockError::MinDelayNotSet))
}

/// Returns the ledger sequence number at which an operation becomes ready.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `operation_id` - The unique identifier of the operation.
///
/// # Returns
///
/// - `UNSET_LEDGER` for unset operations
/// - `DONE_LEDGER` for done operations
/// - Ledger sequence number when the operation becomes ready for scheduled
///   operations
pub fn get_operation_ledger(e: &Env, operation_id: &BytesN<32>) -> u32 {
    let key = TimelockStorageKey::OperationLedger(operation_id.clone());
    if let Some(ready_ledger) = e.storage().persistent().get::<_, u32>(&key) {
        e.storage().persistent().extend_ttl(&key, TIMELOCK_TTL_THRESHOLD, TIMELOCK_EXTEND_AMOUNT);
        ready_ledger
    } else {
        UNSET_LEDGER
    }
}

/// Returns the current state of an operation.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `operation_id` - The unique identifier of the operation.
///
/// # Returns
///
/// The current [`OperationState`] of the operation.
pub fn get_operation_state(e: &Env, operation_id: &BytesN<32>) -> OperationState {
    let ready_ledger = get_operation_ledger(e, operation_id);
    let current_ledger = e.ledger().sequence();

    match ready_ledger {
        UNSET_LEDGER => OperationState::Unset,
        DONE_LEDGER => OperationState::Done,
        ready if ready > current_ledger => OperationState::Waiting,
        _ => OperationState::Ready,
    }
}

/// Returns whether an operation has been scheduled (in any state except Unset).
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `operation_id` - The unique identifier of the operation.
pub fn operation_exists(e: &Env, operation_id: &BytesN<32>) -> bool {
    get_operation_state(e, operation_id) != OperationState::Unset
}

/// Returns whether an operation is pending (Waiting or Ready).
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `operation_id` - The unique identifier of the operation.
pub fn is_operation_pending(e: &Env, operation_id: &BytesN<32>) -> bool {
    let state = get_operation_state(e, operation_id);
    state == OperationState::Waiting || state == OperationState::Ready
}

/// Returns whether an operation is ready for execution.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `operation_id` - The unique identifier of the operation.
pub fn is_operation_ready(e: &Env, operation_id: &BytesN<32>) -> bool {
    get_operation_state(e, operation_id) == OperationState::Ready
}

/// Returns whether an operation has been executed.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `operation_id` - The unique identifier of the operation.
pub fn is_operation_done(e: &Env, operation_id: &BytesN<32>) -> bool {
    get_operation_state(e, operation_id) == OperationState::Done
}

// ################## CHANGE STATE ##################

/// Sets the minimum delay required for operations.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `min_delay` - The new minimum delay in ledgers.
///
/// # Events
///
/// * topics - `["min_delay_changed"]`
/// * data - `[old_delay: u32, new_delay: u32]`
///
/// # Security Warning
///
/// **IMPORTANT**: This function does not perform authorization checks.
/// The caller must ensure proper authorization before calling this function.
pub fn set_min_delay(e: &Env, min_delay: u32) {
    let old_delay =
        e.storage().instance().get::<_, u32>(&TimelockStorageKey::MinDelay).unwrap_or(0);
    e.storage().instance().set(&TimelockStorageKey::MinDelay, &min_delay);
    emit_min_delay_changed(e, old_delay, min_delay);
}

/// Schedules an operation for execution after a delay.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `operation` - The operation to schedule.
/// * `delay` - The delay in ledgers before the operation can be executed.
///
/// # Returns
///
/// The unique identifier (hash) of the scheduled operation.
///
/// # Errors
///
/// * [`TimelockError::OperationAlreadyScheduled`] - If the operation is already
///   scheduled.
/// * [`TimelockError::InsufficientDelay`] - If the delay is less than the
///   minimum delay.
/// * [`TimelockError::MinDelayNotSet`] - If the minimum delay has not been
///   initialized.
///
/// # Events
///
/// * topics - `["operation_scheduled", id: BytesN<32>, target: Address]`
/// * data - `[function: Symbol, args: Vec<Val>, auth_entries:
///   Vec<InvokerContractAuthEntry>, predecessor: BytesN<32>, salt: BytesN<32>,
///   delay: u32]`
///
/// # Security Warning
///
/// **IMPORTANT**: This function does not perform authorization checks.
/// The caller must ensure proper authorization before calling this function.
pub fn schedule_operation(e: &Env, operation: &Operation, delay: u32) -> BytesN<32> {
    let id = hash_operation(e, operation);

    if operation_exists(e, &id) {
        panic_with_error!(e, TimelockError::OperationAlreadyScheduled);
    }

    // Get minimum delay (will panic if not set)
    let min_delay = get_min_delay(e);

    if delay < min_delay {
        panic_with_error!(e, TimelockError::InsufficientDelay);
    }

    let current_ledger = e.ledger().sequence();
    let ready_ledger = current_ledger.saturating_add(delay);

    let key = TimelockStorageKey::OperationLedger(id.clone());
    e.storage().persistent().set(&key, &ready_ledger);

    emit_operation_scheduled(e, &id, operation, delay);

    id
}

/// Executes a scheduled operation by invoking the target contract.
///
/// This is a wrapper around [`set_execute_operation`] that also performs the
/// cross-contract invocation. Right before the call, the operation's
/// `auth_entries` are passed to `Env::authorize_as_current_contract`, so the
/// deeper calls they list are authorized as the timelock (see [`Operation`]).
/// For self-administration scenarios where the target is the timelock contract
/// itself, use [`set_execute_operation`] directly instead.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `operation` - The operation to execute.
///
/// # Returns
///
/// The return value from the invoked contract function.
///
/// # Errors
///
/// * [`TimelockError::InvalidOperationState`] - If the operation is not ready
///   for execution.
/// * [`TimelockError::UnexecutedPredecessor`] - If the predecessor operation
///   has not been executed.
///
/// # Events
///
/// * topics - `["operation_executed", id: BytesN<32>, target: Address]`
/// * data - `[function: Symbol, args: Vec<Val>, auth_entries:
///   Vec<InvokerContractAuthEntry>, predecessor: BytesN<32>, salt: BytesN<32>]`
///
/// # Security Warning
///
/// **IMPORTANT**: This function does not perform authorization checks.
/// The caller must ensure proper authorization before calling this function.
pub fn execute_operation(e: &Env, operation: &Operation) -> Val {
    set_execute_operation(e, operation);

    // The entries apply only to the next contract call, so nothing may be
    // called between authorizing them and invoking the target.
    if !operation.auth_entries.is_empty() {
        e.authorize_as_current_contract(operation.auth_entries.clone());
    }
    e.invoke_contract::<Val>(&operation.target, &operation.function, operation.args.clone())
}

/// Validates and marks an operation as executed without invoking the target.
///
/// This function performs all the validation and state updates for executing
/// an operation, but does not perform the cross-contract invocation. It is
/// used by [`execute_operation`] and can be called directly for
/// self-administration scenarios where the timelock contract needs to execute
/// operations on itself.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `operation` - The operation to validate and mark as executed.
///
/// # Errors
///
/// * [`TimelockError::InvalidOperationState`] - If the operation is not ready
///   for execution.
/// * [`TimelockError::UnexecutedPredecessor`] - If the predecessor operation
///   has not been executed.
///
/// # Events
///
/// * topics - `["operation_executed", id: BytesN<32>, target: Address]`
/// * data - `[function: Symbol, args: Vec<Val>, auth_entries:
///   Vec<InvokerContractAuthEntry>, predecessor: BytesN<32>, salt: BytesN<32>]`
///
/// # Security Warning
///
/// **IMPORTANT**: This function does not perform authorization checks.
/// The caller must ensure proper authorization before calling this function.
pub fn set_execute_operation(e: &Env, operation: &Operation) {
    let id = hash_operation(e, operation);

    if !is_operation_ready(e, &id) {
        panic_with_error!(e, TimelockError::InvalidOperationState);
    }

    // Check predecessor is done (if specified)
    let no_predecessor = BytesN::<32>::from_array(e, &[0u8; 32]);
    if operation.predecessor != no_predecessor && !is_operation_done(e, &operation.predecessor) {
        panic_with_error!(e, TimelockError::UnexecutedPredecessor);
    }

    let key = TimelockStorageKey::OperationLedger(id.clone());
    e.storage().persistent().set(&key, &DONE_LEDGER);

    emit_operation_executed(e, &id, operation);
}

/// Cancels a scheduled operation.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `operation_id` - The unique identifier of the operation to cancel.
///
/// # Errors
///
/// * [`TimelockError::InvalidOperationState`] - If the operation is not pending
///   (must be Waiting or Ready).
///
/// # Events
///
/// * topics - `["operation_cancelled", id: BytesN<32>]`
/// * data - `[]`
///
/// # Security Warning
///
/// **IMPORTANT**: This function does not perform authorization checks.
/// The caller must ensure proper authorization before calling this function.
pub fn cancel_operation(e: &Env, operation_id: &BytesN<32>) {
    if !is_operation_pending(e, operation_id) {
        panic_with_error!(e, TimelockError::InvalidOperationState);
    }

    let key = TimelockStorageKey::OperationLedger(operation_id.clone());
    e.storage().persistent().remove(&key);

    emit_operation_cancelled(e, operation_id);
}

// ################## HASHING ##################

/// Computes the unique identifier for an operation.
///
/// The ID is `keccak256(operation.to_xdr())`: the Keccak-256 hash of the XDR
/// encoding of the whole [`Operation`], so it covers every field, including
/// `auth_entries`. Off-chain, it is reproduced by encoding the `Operation`
/// struct as an `ScVal` map (its XDR form) and hashing those bytes. The same
/// operation always produces the same ID, so scheduling it twice requires a
/// different `salt`.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `operation` - The operation to hash.
///
/// # Returns
///
/// A 32-byte hash uniquely identifying the operation.
pub fn hash_operation(e: &Env, operation: &Operation) -> BytesN<32> {
    e.crypto().keccak256(&operation.clone().to_xdr(e)).into()
}
