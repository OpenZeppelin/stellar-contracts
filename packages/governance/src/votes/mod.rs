//! # Votes Module
//!
//! This module provides utilities for tracking voting power per account with
//! historical checkpoints. It supports delegation (an account can delegate its
//! voting power to another account) and provides historical vote queries at any
//! past ledger sequence number.
//!
//! # Core Concepts
//!
//! - **Voting Units**: The base unit of voting power, typically 1:1 with token
//!   balance
//! - **Delegation**: Accounts can delegate their voting power to another
//!   account (delegatee). **Only delegated voting power counts as votes** while
//!   undelegated voting units are not counted. Self-delegation is required for
//!   an account to use its own voting power. There is no explicit "undelegate"
//!   operation — to reclaim voting power, an account delegates to itself.
//! - **Checkpoints**: Historical snapshots of voting power at specific ledger
//!   sequence numbers
//!
//! # Checkpoint Storage and Transaction Footprints
//!
//! A Soroban transaction fails if it touches a storage key not recorded at its
//! simulation, or writes more bytes than recorded. Any account can add a
//! checkpoint to a delegate's history (for example by sending tokens to an
//! account that delegates to it), at most one per ledger, so adding
//! checkpoints must keep both stable.
//!
//! Checkpoints are therefore stored in fixed-size chunks of
//! [`CHECKPOINTS_PER_CHUNK`], where unused slots hold an empty placeholder.
//! Adding a checkpoint changes a chunk's contents, but not its key or its size.
//! Checkpoints added by third parties can therefore make a prepared transaction
//! fail only if a new chunk is started between its simulation and its
//! execution, at most once every [`CHECKPOINTS_PER_CHUNK`] ledgers per history.
//!
//! For writes (transfers, delegations, mints and burns), clients can rule this
//! out for gaps of up to [`CHECKPOINTS_PER_CHUNK`] ledgers. For each history
//! written, they declare the chunk after the one written to, and add room for
//! starting it: one chunk's size in write bytes, plus the instructions and
//! resource fee for creating a new chunk.
//!
//! This does not always work for historical reads ([`get_votes_at_checkpoint`]
//! and [`get_total_supply_at_checkpoint`]): once a new chunk is started, the
//! lookup can search through older chunks it did not read at simulation. Such
//! a read can then fail, and can be simulated and submitted again.
//!
//! A delegation by an account without voting units touches no history. If the
//! account receives tokens between the simulation and the execution, the
//! delegation has to update the histories of the old and new delegates, which
//! were not declared, and fails. It can then be simulated and submitted again.
//!
//! The sender or recipient of a transfer, mint or burn can also make it fail,
//! by changing their delegate between its simulation and its execution. The new
//! delegate's history is then written instead of the declared one, and
//! declaring the next chunk does not prevent this. A contract that sends tokens
//! to user-chosen addresses inside a shared call (for example, an auction
//! refunding the previous bidder) can be blocked this way, and should let
//! recipients withdraw their tokens instead.
//!
//! # Adding Votes to a Deployed Token
//!
//! Voting units are tracked only from the balance changes reported through
//! [`transfer_voting_units`], so balances that existed before votes was added
//! carry no voting units. Transfers and burns of those balances fail with
//! [`VotesError::InsufficientVotingUnits`], and [`get_total_supply`] leaves
//! them out. Votes therefore has to be part of the token from its first mint.
//! A token that adds it by upgrade has to seed every existing balance in its
//! migration, by calling [`transfer_voting_units`] with `from` set to `None`
//! for each holder, before any balance changes. No transfer, mint or burn can
//! run until every existing holder is seeded: a mint or an incoming transfer
//! already credits the holder's voting units, so seeding the full balance
//! afterwards would count those tokens twice.
//!
//! # Upgrading from v0.8.x
//!
//! v0.8.x stored each checkpoint in its own entry. The current version stores
//! them in chunks, and keeps the checkpoint counts under the same keys. After
//! the upgrade, reading or extending a history fails with
//! [`VotesError::CheckpointNotFound`] until its chunks are built with
//! [`migrate_checkpoint_chunk`]. Nothing returns a wrong value in the
//! meantime.
//!
//! A long history cannot be converted in one transaction, because a
//! transaction can only read and write a limited number of entries. The
//! migration is therefore done one chunk at a time, in this order:
//!
//! 1. The last chunk of the total supply history, in the same transaction as
//!    the upgrade. Every mint and burn extends this history, so they fail until
//!    it is migrated.
//! 2. The last chunk of each delegate's history. Transfers, delegations and
//!    [`get_votes`] only need the last chunk.
//! 3. The older chunks. Historical lookups ([`get_votes_at_checkpoint`] and
//!    [`get_total_supply_at_checkpoint`], which the governor uses for proposal
//!    thresholds, quorum and votes) can read any chunk.
//!
//! A history with `n` checkpoints has chunks `0` to `last`, where `last` is
//! `(n - 1) / CHECKPOINTS_PER_CHUNK`. A delegate's `n` is returned by
//! [`num_checkpoints`]. The total supply's `n` is stored in instance storage
//! under [`VotesStorageKey::NumTotalSupplyCheckpoints`]. The delegates are the
//! addresses in past [`DelegateVotesChanged`] events.
//!
//! # Usage
//!
//! This module is to be integrated into a token contract and is responsible
//! for:
//! - Overriding the transfer method to call `transfer_voting_units` on every
//!   balance change (mint/burn/transfer), as shown in the example below
//! - Exposing delegation functionality to users
//!
//! # Example
//!
//! ```ignore
//! use stellar_governance::votes::{
//!     delegate, get_votes, get_votes_at_checkpoint, transfer_voting_units,
//! };
//!
//! // Override the token contract's transfer to update voting units:
//! pub fn transfer(e: &Env, from: Address, to: Address, amount: i128) {
//!     // ... perform transfer logic ...
//!     transfer_voting_units(e, Some(&from), Some(&to), amount as u128);
//! }
//!
//! // Expose delegation:
//! pub fn delegate(e: &Env, account: Address, delegatee: Address) {
//!     votes::delegate(e, &account, &delegatee);
//! }
//! ```

mod storage;

#[cfg(test)]
mod test;

use soroban_sdk::{contracterror, contractevent, contracttrait, Address, Env};

pub use crate::votes::storage::{
    delegate, get_checkpoint, get_delegate, get_total_supply, get_total_supply_at_checkpoint,
    get_votes, get_votes_at_checkpoint, get_voting_units, migrate_checkpoint_chunk,
    num_checkpoints, transfer_voting_units, Checkpoint, CheckpointType, VotesStorageKey,
};

/// Trait for contracts that support vote tracking with delegation.
///
/// This trait defines the interface for vote tracking functionality.
/// Contracts implementing this trait can be used in governance systems
/// that require historical vote queries and delegation.
///
/// # Implementation Notes
///
/// The implementing contract must:
/// - Call `transfer_voting_units` on every balance change
/// - Expose `delegate` functionality to users
#[contracttrait]
pub trait Votes {
    /// Returns the current voting power (delegated votes) of an account.
    ///
    /// Returns `0` if the account has no delegated voting power or does not
    /// exist in the contract.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `account` - The address to query voting power for.
    fn get_votes(e: &Env, account: Address) -> u128 {
        storage::get_votes(e, &account)
    }

    /// Returns the voting power (delegated votes) of an account at a specific
    /// past ledger sequence number.
    ///
    /// Returns `0` if the account had no delegated voting power at the given
    /// ledger or does not exist in the contract.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `account` - The address to query voting power for.
    /// * `ledger` - The ledger sequence number to query (must be in the past).
    ///
    /// # Errors
    ///
    /// * [`VotesError::FutureLookup`] - If `ledger` >= current ledger sequence
    ///   number.
    fn get_votes_at_checkpoint(e: &Env, account: Address, ledger: u32) -> u128 {
        storage::get_votes_at_checkpoint(e, &account, ledger)
    }

    /// Returns the current total supply of voting units.
    ///
    /// This tracks all voting units in circulation (regardless of delegation
    /// status), not just delegated votes.
    ///
    /// Returns `0` if no voting units exist.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    fn get_total_supply(e: &Env) -> u128 {
        storage::get_total_supply(e)
    }

    /// Returns the total supply of voting units at a specific past ledger
    /// sequence number.
    ///
    /// This tracks all voting units in circulation (regardless of delegation
    /// status), not just delegated votes.
    ///
    /// Returns `0` if there were no voting units at the given ledger.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `ledger` - The ledger sequence number to query (must be in the past).
    ///
    /// # Errors
    ///
    /// * [`VotesError::FutureLookup`] - If `ledger` >= current ledger sequence
    ///   number.
    fn get_total_supply_at_checkpoint(e: &Env, ledger: u32) -> u128 {
        storage::get_total_supply_at_checkpoint(e, ledger)
    }

    /// Returns the current delegate for an account.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `account` - The address to query the delegate for.
    ///
    /// # Returns
    ///
    /// * `Some(Address)` - The delegate address (may be the account itself if
    ///   self-delegated).
    /// * `None` - If the account has never delegated. An account whose delegate
    ///   is `None` has **no active voting power**; it must call
    ///   [`Votes::delegate`] (even to itself) before its votes are counted.
    fn get_delegate(e: &Env, account: Address) -> Option<Address> {
        storage::get_delegate(e, &account)
    }

    /// Delegates voting power from `account` to `delegatee`.
    ///
    /// To reclaim voting power (i.e. "undelegate"), call this with
    /// `delegatee` set to `account` (self-delegation). There is no
    /// separate undelegate operation.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `account` - The account delegating its voting power.
    /// * `delegatee` - The account receiving the delegated voting power.
    ///
    /// # Events
    ///
    /// * topics - `["delegate_changed", delegator: Address]`
    /// * data - `[from_delegate: Option<Address>, to_delegate: Address]`
    ///   (`from_delegate` is left out of the data when it is `None`)
    ///
    /// * topics - `["delegate_votes_changed", delegate: Address]`
    /// * data - `[previous_votes: u128, new_votes: u128]`
    ///
    /// # Notes
    ///
    /// Authorization for `account` is required.
    fn delegate(e: &Env, account: Address, delegatee: Address) {
        storage::delegate(e, &account, &delegatee);
    }
}
// ################## ERRORS ##################

/// Errors that can occur in votes operations.
#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum VotesError {
    /// The ledger is in the future
    FutureLookup = 4100,
    /// Arithmetic overflow occurred
    MathOverflow = 4101,
    /// Attempting to transfer more voting units than available
    InsufficientVotingUnits = 4102,
    /// Attempting to delegate to the same delegate that is already set
    SameDelegate = 4103,
    /// A checkpoint that was expected to exist was not found in storage
    CheckpointNotFound = 4104,
}

// ################## CONSTANTS ##################

const DAY_IN_LEDGERS: u32 = 17280;

/// TTL extension amount for storage entries (in ledgers)
pub const VOTES_EXTEND_AMOUNT: u32 = 30 * DAY_IN_LEDGERS;

/// TTL threshold for extending storage entries (in ledgers)
pub const VOTES_TTL_THRESHOLD: u32 = VOTES_EXTEND_AMOUNT - DAY_IN_LEDGERS;

/// Number of checkpoints stored in a single storage entry.
///
/// Checkpoints are grouped into chunks so that the storage keys a
/// transaction touches change only when a new chunk is started, not every
/// time a checkpoint is added. Every write stores a full chunk, so a larger
/// chunk makes writes more expensive, and a smaller one starts new chunks more
/// often. See the module documentation for why this matters.
pub const CHECKPOINTS_PER_CHUNK: u32 = 10;

// ################## EVENTS ##################

/// Event emitted when an account changes its delegate.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DelegateChanged {
    /// The account that changed its delegate
    #[topic]
    pub delegator: Address,
    /// The previous delegate (if any)
    pub from_delegate: Option<Address>,
    /// The new delegate
    pub to_delegate: Address,
}

/// Emits an event when an account changes its delegate.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `delegator` - The account that changed its delegate.
/// * `from_delegate` - The previous delegate (if any).
/// * `to_delegate` - The new delegate.
pub fn emit_delegate_changed(
    e: &Env,
    delegator: &Address,
    from_delegate: Option<Address>,
    to_delegate: &Address,
) {
    DelegateChanged {
        delegator: delegator.clone(),
        from_delegate,
        to_delegate: to_delegate.clone(),
    }
    .publish(e);
}

/// Event emitted when a delegate's voting power changes.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DelegateVotesChanged {
    /// The delegate whose voting power changed
    #[topic]
    pub delegate: Address,
    /// The previous voting power
    pub previous_votes: u128,
    /// The new voting power
    pub new_votes: u128,
}

/// Emits an event when a delegate's voting power changes.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `delegate` - The delegate whose voting power changed.
/// * `previous_votes` - The previous voting power.
/// * `new_votes` - The new voting power.
pub fn emit_delegate_votes_changed(
    e: &Env,
    delegate: &Address,
    previous_votes: u128,
    new_votes: u128,
) {
    DelegateVotesChanged { delegate: delegate.clone(), previous_votes, new_votes }.publish(e);
}
