//! Timelock Controller Example Contract.
//!
//! This contract demonstrates a complete timelock controller implementation
//! with role-based access control.
//!
//! # Architecture
//!
//! ```text
//!                ┌─────────┐
//!                │  Admin  │
//!                └────┬────┘
//!                     │
//!          ┌──────────┼──────────┐
//!          │          │          │
//!          │    update_delay()   │
//!          │          │          │
//!     ┌────▼───┐      │     ┌────▼────┐
//!     │Proposer│      │     │Executor │
//!     └────┬───┘      │     └────┬────┘
//!          │          │          │
//! schedule_op()       │    execute_op()
//! cancel_op()         │          │
//!          │          │          │
//!          │          ▼          │
//!          │   ┌─────────────┐   │
//!          └──►│  Timelock   │◄──┘
//!              │ Controller  │◄─── (self-admin when Admin == contract)
//!              └──────┬──────┘
//!                     │
//!              invoke (as owner)
//!                     │
//!                     ▼
//!              ┌─────────────┐
//!              │   Target    │
//!              │  Contract   │
//!              └─────────────┘
//! ```
//!
//! # Roles
//!
//! - **Admin**: Can manage all roles and update the minimum delay. By default,
//!   the contract itself is the admin, meaning admin operations must go through
//!   the timelock process.
//! - **Proposer**: Can schedule operations. Proposers are also automatically
//!   granted the Canceller role.
//! - **Executor**: Can execute operations that are ready. If no executors are
//!   configured, anyone can execute ready operations.
//! - **Canceller**: Can cancel pending operations.
//!
//! # Usage Pattern
//!
//! The timelock controller is typically set as the **owner** of target
//! contracts. This ensures that all privileged operations on those
//! contracts must go through the timelock's proposal lifecycle, providing
//! transparency and allowing time for review before execution.
//!
//! ## Operations on Target Contracts
//!
//! When the timelock controller "owns" a target contract, the proposal
//! lifecycle is:
//!
//! 1. Proposer schedules operations targeting owner-protected functions on the
//!    target contract with a delay >= minimum delay
//! 2. The delay period allows stakeholders to review the proposed changes
//! 3. After the delay passes, executor (or anyone if no executors are
//!    configured) calls `execute_op` to invoke the target contract function
//! 4. Canceller can cancel pending operations before execution
//!
//! **Example**: If a token contract has `mint()` protected by owner
//! authorization, and the timelock is the owner, then minting new tokens
//! requires scheduling through the timelock, waiting for the delay, and then
//! executing.
//!
//! ## Self-Administration Operations
//!
//! When the contract is deployed with `admin` set to `None`, the contract
//! address itself becomes the admin (self-administration). For
//! self-administration operations (e.g., updating the minimum delay, granting
//! and revoking roles), the proposal lifecycle is:
//!
//! 1. Proposer schedules the operation targeting the timelock contract itself,
//!    with an empty `auth_entries` (an operation with entries cannot run this
//!    way, see below)
//! 2. After the delay passes, call the admin function directly (not via
//!    `execute_op`)
//! 3. The `CustomAccountInterface` implementation validates the operation is
//!    ready and marks it as executed by checking the executor's role and
//!    authorization
//!
//! This approach ensures administrative changes go through the timelock
//! process.
//!
//! **Note**: Self-administration requires special handling because Soroban does
//! not allow re-entrancy: a contract cannot call its own public functions
//! during execution (e.g., `execute_op` cannot internally call `update_delay`
//! on the same contract). To work around this, the `CustomAccountInterface`
//! implementation validates and marks operations as executed without performing
//! the cross-contract call, allowing admin functions to be called directly.
//! Because no cross-contract call is made, an operation's `auth_entries` would
//! never be applied on this path, so `__check_auth` rebuilds the operation
//! with an empty list: a self-administration operation scheduled with entries
//! is not found and has to be cancelled and scheduled again without them.
//!
//! ## Optional External Admin
//!
//! An optional external admin can be provided during deployment to aid with
//! initial configuration of roles after deployment without being subject to
//! delay. While it is set, the external admin is the only admin: the timelock
//! does not administer itself.
//!
//! After the initial configuration, the admin role should be transferred to the
//! timelock, so that all administrative actions go through timelocked
//! proposals:
//!
//! 1. The external admin calls `transfer_admin_role` with the timelock's own
//!    address as `new_admin`, and a `live_until_ledger` that leaves enough time
//!    for the next two steps, including the delay
//! 2. Proposer schedules `accept_admin_transfer` targeting the timelock
//!    contract itself
//! 3. After the delay passes, `accept_admin_transfer` is called directly, like
//!    any other self-administration operation
//!
//! **Warning**: The external admin should not call `renounce_admin` instead.
//! That leaves the timelock without any admin, permanently: the minimum delay
//! can no longer be changed, and roles can no longer be granted or revoked, not
//! even through a timelocked proposal.
//!
//! When this timelock is used with a governor through
//! `stellar_governance::governor::timelock_control`, the governor must be the
//! only proposer: it keeps the governor's and the timelock's states in sync,
//! and any other proposer (e.g. one added to make self-administration work)
//! can run a queued proposal without waiting for the delay (see "Timelock
//! Roles" in the `governor::timelock_control` module docs). In that setup the
//! timelock cannot administer itself: every change would have to go through the
//! governor, which runs proposals from inside the timelock's own `execute`, so
//! the call back into the timelock is rejected as re-entry. If the timelock's
//! configuration may need to change later, the external admin should be kept.

use soroban_sdk::{
    auth::{Context, ContractContext, CustomAccountInterface},
    contract, contracterror, contractimpl, contracttype,
    crypto::Hash,
    panic_with_error, symbol_short, Address, BytesN, Env, IntoVal, Symbol, Val, Vec,
};
use stellar_access::access_control::{
    ensure_role, get_role_member_count, grant_role_no_auth, set_admin, AccessControl,
};
use stellar_governance::timelock::{
    cancel_operation, execute_operation, schedule_operation, set_execute_operation,
    set_min_delay as timelock_set_min_delay, Operation, OperationState, Timelock, TimelockError,
};
use stellar_macros::{only_admin, only_role};

#[contracterror]
#[repr(u32)]
enum TimelockControllerError {
    Mismatch = 0,
}

// Role constants
const PROPOSER_ROLE: Symbol = symbol_short!("proposer");
const EXECUTOR_ROLE: Symbol = symbol_short!("executor");
const CANCELLER_ROLE: Symbol = symbol_short!("canceller");

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct OperationMeta {
    pub predecessor: BytesN<32>,
    pub salt: BytesN<32>,
    pub executor: Option<Address>,
}

#[contract]
pub struct TimelockController;

#[contractimpl]
impl CustomAccountInterface for TimelockController {
    type Error = TimelockError;
    type Signature = Vec<OperationMeta>;

    /// Custom authorization check for self-administration operations.
    ///
    /// This enables the timelock contract to execute operations on itself when
    /// the admin is set to the contract's own address. Unlike external
    /// operations which use `execute_op`, self-administration operations are
    /// executed by calling the admin function directly (e.g., `update_delay`,
    /// `grant_role`).
    ///
    /// The `__check_auth` implementation validates that:
    /// - The operation targets the timelock contract itself (any other call,
    ///   e.g. a token transfer from the timelock, is rejected: deeper calls of
    ///   an operation are authorized through its `auth_entries` instead)
    /// - The operation was properly scheduled and is ready for execution
    /// - The predecessor and salt match the scheduled operation
    /// - The executor (if any) has role and has authorized the invocation
    ///
    /// Exactly one call is accepted per authorization entry. The host passes
    /// every call listed in the entry, including nested calls that are never
    /// made, so accepting more would mark an operation as executed without
    /// running it. A valid entry never has a nested call, because Soroban
    /// rejects a call back into the timelock as re-entry. Several operations
    /// can still run in one transaction, each with its own entry.
    ///
    /// The caller must construct an `OperationMeta` signature containing the
    /// `predecessor` and `salt` values that were used when scheduling the
    /// operation, allowing this function to validate and mark the operation as
    /// executed. The operation is rebuilt with an empty `auth_entries`, so only
    /// self-administration operations scheduled without entries pass.
    fn __check_auth(
        e: Env,
        _signature_payload: Hash<32>,
        context_meta: Vec<OperationMeta>,
        auth_contexts: Vec<Context>,
    ) -> Result<(), Self::Error> {
        // Approving a call marks its operation as executed, so only the call
        // being made may be approved. The host also passes the nested calls
        // listed in the authorization entry, whether or not they are ever made.
        if auth_contexts.len() != 1 || context_meta.len() != 1 {
            panic_with_error!(&e, TimelockControllerError::Mismatch);
        }
        let meta = context_meta.get_unchecked(0);

        match auth_contexts.get_unchecked(0) {
            Context::Contract(ContractContext { contract, fn_name, args }) => {
                // Allow only for self-administration
                if contract != e.current_contract_address() {
                    panic_with_error!(&e, TimelockError::Unauthorized)
                }

                // If no accounts have EXECUTOR_ROLE, anyone can execute a
                // ready operation
                if get_role_member_count(&e, &EXECUTOR_ROLE) != 0 {
                    // Check the role and the authorization of the executor
                    let args_for_auth = (
                        // adding an additional symbol argument so that
                        // intention for the authorizer is more explicit
                        Symbol::new(&e, "execute_op"),
                        contract.clone(),
                        fn_name.clone(),
                        args.clone(),
                        meta.predecessor.clone(),
                        meta.salt.clone(),
                    )
                        .into_val(&e);

                    let executor = meta.executor.expect("Executor must be present");

                    ensure_role(&e, &EXECUTOR_ROLE, &executor);
                    executor.require_auth_for_args(args_for_auth);
                }

                let op = Operation {
                    target: contract,
                    function: fn_name,
                    args,
                    auth_entries: Vec::new(&e),
                    predecessor: meta.predecessor,
                    salt: meta.salt,
                };
                set_execute_operation(&e, &op);
            }
            _ => panic_with_error!(&e, TimelockError::Unauthorized),
        }
        Ok(())
    }
}

#[contractimpl]
impl TimelockController {
    /// Initializes the timelock controller.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to Soroban environment.
    /// * `min_delay` - Initial minimum delay in ledgers for operations.
    /// * `proposers` - Accounts to be granted proposer and canceller roles.
    /// * `executors` - Accounts to be granted executor role.
    /// * `admin` - Optional account to be granted admin role for initial setup.
    ///   If provided, this admin can configure roles without delay but should
    ///   transfer the role to the timelock after setup to enforce timelock
    ///   governance. If `None`, the contract itself is the admin.
    ///
    /// # Notes
    ///
    /// - There is a single admin: the contract administers itself only when no
    ///   external admin is provided, or once the external admin has transferred
    ///   the role to it.
    /// - Proposers are automatically granted the canceller role.
    /// - An external admin should not renounce the role, as this permanently
    ///   freezes the minimum delay and the roles. See "Optional External Admin"
    ///   in the module docs for how to transfer it to the timelock.
    pub fn __constructor(
        e: &Env,
        min_delay: u32,
        proposers: Vec<Address>,
        executors: Vec<Address>,
        admin: Option<Address>,
    ) {
        let admin_addr = match admin {
            Some(admin_addr) => admin_addr,
            _ => e.current_contract_address(),
        };
        set_admin(e, &admin_addr);

        // Grant to all initial proposers a canceller role
        for proposer in proposers.iter() {
            grant_role_no_auth(e, &proposer, &PROPOSER_ROLE, &admin_addr);
            grant_role_no_auth(e, &proposer, &CANCELLER_ROLE, &admin_addr);
        }

        for executor in executors.iter() {
            grant_role_no_auth(e, &executor, &EXECUTOR_ROLE, &admin_addr);
        }

        timelock_set_min_delay(e, min_delay);
    }
}

#[contractimpl(contracttrait)]
impl Timelock for TimelockController {
    #[only_role(proposer, "proposer")]
    fn schedule(e: &Env, operation: Operation, delay: u32, proposer: Address) -> BytesN<32> {
        schedule_operation(e, &operation, delay)
    }

    fn execute(e: &Env, operation: Operation, executor: Option<Address>) -> Val {
        if get_role_member_count(e, &EXECUTOR_ROLE) != 0 {
            let executor = executor.expect("to be present");
            ensure_role(e, &EXECUTOR_ROLE, &executor);
            executor.require_auth();
        }

        execute_operation(e, &operation)
    }

    #[only_role(canceller, "canceller")]
    fn cancel(e: &Env, operation_id: BytesN<32>, canceller: Address) {
        cancel_operation(e, &operation_id);
    }

    #[only_admin]
    fn update_delay(e: &Env, new_delay: u32, _operator: Address) {
        timelock_set_min_delay(e, new_delay);
    }
}

// Implement AccessControl trait to expose role management functions
#[contractimpl(contracttrait)]
impl AccessControl for TimelockController {}
