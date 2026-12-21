use soroban_sdk::{contracttype, panic_with_error, Address, Env, Vec};

use crate::votes::{
    emit_delegate_changed, emit_delegate_votes_changed, VotesError, CHECKPOINTS_PER_CHUNK,
    VOTES_EXTEND_AMOUNT, VOTES_TTL_THRESHOLD,
};

// ################## ENUMS ##################

/// Represents the direction of a checkpoint delta operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CheckpointOp {
    /// Add the delta to the previous value (e.g., minting, receiving votes).
    Add,
    /// Subtract the delta from the previous value (e.g., burning, losing
    /// votes).
    Sub,
}

// ################## TYPES ##################

/// A checkpoint recording voting power at a specific ledger sequence number.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Checkpoint {
    /// The ledger sequence number when this checkpoint was created
    pub ledger: u32,
    /// The voting power at this ledger sequence number
    pub votes: u128,
}

/// Selects the checkpoint timeline to operate on.
///
/// Each variant maps to a different set of storage keys so that
/// per-account voting-power history and aggregate total supply history
/// are kept separate.
#[derive(Clone, Debug, Eq, PartialEq)]
#[contracttype]
pub enum CheckpointType {
    /// The global total supply checkpoint.
    TotalSupply,
    /// A per-account (delegate) voting-power checkpoint.
    Account(Address),
}

/// Storage keys for the votes module.
///
/// Only delegated voting power counts as votes (i.e., only delegatees can
/// vote), so the storage design tracks delegates and their checkpointed
/// voting power separately from the raw voting units held by each account.
///
/// Checkpoints are stored in chunks of [`CHECKPOINTS_PER_CHUNK`] slots:
/// checkpoint `i` lives in chunk `i / CHECKPOINTS_PER_CHUNK` at position
/// `i % CHECKPOINTS_PER_CHUNK`. Every chunk holds all its slots from the
/// start, and the slots after the latest checkpoint hold an empty placeholder.
#[derive(Clone)]
#[contracttype]
pub enum VotesStorageKey {
    /// Maps account to its delegate
    Delegatee(Address),
    /// Number of checkpoints for a delegate
    NumCheckpoints(Address),
    /// Chunk of checkpoints for a delegate, at chunk index
    DelegateCheckpointChunk(Address, u32),
    /// Number of total supply checkpoints
    NumTotalSupplyCheckpoints,
    /// Chunk of total supply checkpoints, at chunk index
    TotalSupplyCheckpointChunk(u32),
    /// Voting units held by an account (tracked separately from delegation)
    VotingUnits(Address),
}

// ################## QUERY STATE ##################

/// Gets a checkpoint at a specific index for the given checkpoint type.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `checkpoint_type` - Type of the checkpoint (per-account or total supply).
/// * `index` - Index of the checkpoint.
///
/// # Errors
///
/// [`VotesError::CheckpointNotFound`] - If no checkpoint exists
/// at the given index.
pub fn get_checkpoint(e: &Env, checkpoint_type: &CheckpointType, index: u32) -> Checkpoint {
    if index >= get_num_checkpoints(e, checkpoint_type) {
        panic_with_error!(e, VotesError::CheckpointNotFound);
    }
    get_existing_checkpoint(e, checkpoint_type, index)
}

/// Returns the current voting power (delegated votes) of an account.
///
/// This is the total voting power delegated to this account by others
/// (and itself if self-delegated). Returns `0` if no voting power has been
/// delegated to this account, or if the account does not exist in the
/// contract.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `account` - The address to query voting power for.
pub fn get_votes(e: &Env, account: &Address) -> u128 {
    let cp_type = CheckpointType::Account(account.clone());
    let num = get_num_checkpoints(e, &cp_type);
    if num == 0 {
        return 0;
    }
    get_existing_checkpoint(e, &cp_type, num - 1).votes
}

/// Returns the voting power (delegated votes) of an account at a specific
/// past ledger sequence number.
///
/// Returns `0` if no voting power had been delegated to this account at the
/// given ledger, or if the account does not exist in the contract.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `account` - The address to query voting power for.
/// * `ledger` - The ledger sequence number to query (must be in the past).
///
/// # Errors
///
/// * [`VotesError::FutureLookup`] - If `ledger` >= current ledger sequence
///   number.
pub fn get_votes_at_checkpoint(e: &Env, account: &Address, ledger: u32) -> u128 {
    if ledger >= e.ledger().sequence() {
        panic_with_error!(e, VotesError::FutureLookup);
    }

    let cp_type = CheckpointType::Account(account.clone());
    let num = get_num_checkpoints(e, &cp_type);

    lookup_checkpoint_at(e, ledger, num, &cp_type)
}

/// Returns the current total supply of voting units.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
pub fn get_total_supply(e: &Env) -> u128 {
    let cp_type = CheckpointType::TotalSupply;
    let num = get_num_checkpoints(e, &cp_type);
    if num == 0 {
        return 0;
    }
    get_existing_checkpoint(e, &cp_type, num - 1).votes
}

/// Returns the total supply of voting units at a specific past ledger
/// sequence number.
///
/// Returns `0` if there were no voting units at the given ledger.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `ledger` - The ledger sequence number to query (must be in the past).
///
/// # Errors
///
/// * [`VotesError::FutureLookup`] - If `ledger` >= current ledger sequence
///   number.
pub fn get_total_supply_at_checkpoint(e: &Env, ledger: u32) -> u128 {
    if ledger >= e.ledger().sequence() {
        panic_with_error!(e, VotesError::FutureLookup);
    }

    let cp_type = CheckpointType::TotalSupply;
    let num = get_num_checkpoints(e, &cp_type);

    lookup_checkpoint_at(e, ledger, num, &cp_type)
}

/// Returns the delegate for an account.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `account` - The address to query the delegate for.
///
/// # Returns
///
/// * `Some(Address)` - The delegate address (may be the account itself if
///   self-delegated).
/// * `None` - If the account has never delegated. An account whose delegate is
///   `None` has no active voting power; it must call [`delegate`] (even to
///   itself) before its votes are counted.
pub fn get_delegate(e: &Env, account: &Address) -> Option<Address> {
    let key = VotesStorageKey::Delegatee(account.clone());
    if let Some(delegatee) = e.storage().persistent().get::<_, Address>(&key) {
        e.storage().persistent().extend_ttl(&key, VOTES_TTL_THRESHOLD, VOTES_EXTEND_AMOUNT);
        Some(delegatee)
    } else {
        None
    }
}

/// Returns the number of checkpoints for an account.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `account` - The address to query checkpoints for.
pub fn num_checkpoints(e: &Env, account: &Address) -> u32 {
    get_num_checkpoints(e, &CheckpointType::Account(account.clone()))
}

/// Returns the voting units held by an account.
///
/// Voting units represent the underlying balance that can be delegated.
/// This is tracked separately from the delegated voting power.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `account` - The address to query voting units for.
pub fn get_voting_units(e: &Env, account: &Address) -> u128 {
    let key = VotesStorageKey::VotingUnits(account.clone());
    if let Some(units) = e.storage().persistent().get::<_, u128>(&key) {
        e.storage().persistent().extend_ttl(&key, VOTES_TTL_THRESHOLD, VOTES_EXTEND_AMOUNT);
        units
    } else {
        0
    }
}

// ################## CHANGE STATE ##################

/// Delegates voting power from `account` to `delegatee`.
///
/// To reclaim voting power (i.e. "undelegate"), call this with `delegatee`
/// set to `account` (self-delegation). There is no separate undelegate
/// operation.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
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
/// # Errors
///
/// * [`VotesError::SameDelegate`] - If `delegatee` is already the current
///   delegate for `account`.
///
/// # Notes
///
/// Authorization for `account` is required.
pub fn delegate(e: &Env, account: &Address, delegatee: &Address) {
    account.require_auth();
    let old_delegate = get_delegate(e, account);

    if old_delegate.as_ref() == Some(delegatee) {
        panic_with_error!(e, VotesError::SameDelegate);
    }

    e.storage().persistent().set(&VotesStorageKey::Delegatee(account.clone()), delegatee);

    emit_delegate_changed(e, account, old_delegate.clone(), delegatee);

    let voting_units = get_voting_units(e, account);
    move_delegate_votes(e, old_delegate.as_ref(), Some(delegatee), voting_units);
}

/// Transfers voting units between accounts.
///
/// This function should be called by the token contract whenever tokens
/// are transferred, minted, or burned. It updates the voting power of
/// the delegates accordingly.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `from` - The source account (`None` for minting).
/// * `to` - The destination account (`None` for burning).
/// * `amount` - The amount of voting units to transfer.
///
/// # Events
///
/// * topics - `["delegate_votes_changed", delegate: Address]`
/// * data - `[previous_votes: u128, new_votes: u128]`
///
/// # Notes
///
/// This function does not perform authorization - it should be called
/// from within the token contract's transfer/mint/burn logic.
pub fn transfer_voting_units(e: &Env, from: Option<&Address>, to: Option<&Address>, amount: u128) {
    if amount == 0 {
        return;
    }

    // Look up delegates first so we can make a single move_delegate_votes call
    let from_delegate = from.and_then(|addr| get_delegate(e, addr));
    let to_delegate = to.and_then(|addr| get_delegate(e, addr));

    if let Some(from_addr) = from {
        let from_units = get_voting_units(e, from_addr);
        let Some(new_from_units) = from_units.checked_sub(amount) else {
            panic_with_error!(e, VotesError::InsufficientVotingUnits);
        };
        set_voting_units(e, from_addr, new_from_units);
    } else {
        // Minting: increase total supply
        push_checkpoint(e, &CheckpointType::TotalSupply, CheckpointOp::Add, amount);
    }

    if let Some(to_addr) = to {
        let to_units = get_voting_units(e, to_addr);
        let Some(new_to_units) = to_units.checked_add(amount) else {
            panic_with_error!(e, VotesError::MathOverflow);
        };
        set_voting_units(e, to_addr, new_to_units);
    } else {
        // Burning: decrease total supply
        push_checkpoint(e, &CheckpointType::TotalSupply, CheckpointOp::Sub, amount);
    }

    move_delegate_votes(e, from_delegate.as_ref(), to_delegate.as_ref(), amount);
}

// ################## MIGRATION ##################

/// Storage keys of the v0.8.x votes module, which stored each checkpoint in
/// its own entry.
///
/// The key of a `#[contracttype]` enum is built from the variant name and its
/// fields, not from the enum name, so these produce the same keys as the
/// v0.8.x `VotesStorageKey` variants.
#[contracttype]
enum LegacyVotesStorageKey {
    DelegateCheckpoint(Address, u32),
    TotalSupplyCheckpoint(u32),
}

/// Builds one chunk of a checkpoint history written by v0.8.x.
///
/// v0.8.x stored each checkpoint in its own entry, while the current version
/// stores them in chunks of [`CHECKPOINTS_PER_CHUNK`]. The checkpoint counts
/// are stored under the same keys in both versions. After an upgrade from
/// v0.8.x, every chunk of a history therefore has to be built with this
/// function before it is read. Reading or extending a history whose chunk is
/// missing fails with [`VotesError::CheckpointNotFound`].
///
/// Chunk `chunk_index` holds checkpoints `chunk_index * CHECKPOINTS_PER_CHUNK`
/// up to the next [`CHECKPOINTS_PER_CHUNK`], or up to the latest checkpoint
/// for the last chunk. The function does nothing if the chunk already exists,
/// so it can be called again safely.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `checkpoint_type` - The history to migrate (total supply or one delegate).
/// * `chunk_index` - The index of the chunk to build.
///
/// # Errors
///
/// * [`VotesError::CheckpointNotFound`] - If the history has no checkpoint in
///   the chunk, or if one of its v0.8.x entries is missing.
///
/// # Notes
///
/// This function does not perform authorization. It is meant to be called
/// from a contract's access-controlled migration function.
///
/// The v0.8.x entries are left in place: removing them would count against
/// the transaction's limit of written entries, and they're never read again.
pub fn migrate_checkpoint_chunk(e: &Env, checkpoint_type: &CheckpointType, chunk_index: u32) {
    let key = chunk_storage_key(checkpoint_type, chunk_index);
    if e.storage().persistent().has(&key) {
        return;
    }

    let num = get_num_checkpoints(e, checkpoint_type);
    let Some(first) = chunk_index.checked_mul(CHECKPOINTS_PER_CHUNK).filter(|first| *first < num)
    else {
        panic_with_error!(e, VotesError::CheckpointNotFound);
    };
    let end = num.min(first + CHECKPOINTS_PER_CHUNK);

    let mut chunk = Vec::new(e);
    for index in first..end {
        let legacy_key = match checkpoint_type {
            CheckpointType::TotalSupply => LegacyVotesStorageKey::TotalSupplyCheckpoint(index),
            CheckpointType::Account(account) => {
                LegacyVotesStorageKey::DelegateCheckpoint(account.clone(), index)
            }
        };
        let Some(checkpoint) = e.storage().persistent().get::<_, Checkpoint>(&legacy_key) else {
            panic_with_error!(e, VotesError::CheckpointNotFound);
        };
        chunk.push_back(checkpoint);
    }
    while chunk.len() < CHECKPOINTS_PER_CHUNK {
        chunk.push_back(Checkpoint { ledger: 0, votes: 0 });
    }
    e.storage().persistent().set(&key, &chunk);
}

// ################## INTERNAL HELPERS ##################

/// Sets the voting units for an account.
///
/// Zero is stored rather than removing the entry: removing writes no bytes,
/// so a transfer of a full balance would otherwise write more bytes than
/// simulated if a third party sent the account tokens in between.
fn set_voting_units(e: &Env, account: &Address, units: u128) {
    let key = VotesStorageKey::VotingUnits(account.clone());
    e.storage().persistent().set(&key, &units);
}

/// Moves delegated votes from one delegate to another.
fn move_delegate_votes(e: &Env, from: Option<&Address>, to: Option<&Address>, amount: u128) {
    if amount == 0 {
        return;
    }

    if from == to {
        return;
    }

    if let Some(from_addr) = from {
        let cp_type = CheckpointType::Account(from_addr.clone());
        let (old_votes, new_votes) = push_checkpoint(e, &cp_type, CheckpointOp::Sub, amount);
        emit_delegate_votes_changed(e, from_addr, old_votes, new_votes);
    }

    if let Some(to_addr) = to {
        let cp_type = CheckpointType::Account(to_addr.clone());
        let (old_votes, new_votes) = push_checkpoint(e, &cp_type, CheckpointOp::Add, amount);
        emit_delegate_votes_changed(e, to_addr, old_votes, new_votes);
    }
}

/// Finds the votes recorded at `ledger` by searching over chunks.
///
/// Which chunks are read depends on `ledger`, on the number of chunks and on
/// the first checkpoint of each chunk, but not on the number of checkpoints in
/// the latest chunk. For a past `ledger`, checkpoints appended to the latest
/// chunk after a transaction was simulated are all after `ledger`, so they do
/// not change the keys it reads. This keeps prepared transactions within their
/// footprint unless a new chunk is started in between.
///
/// When a new chunk is started in between, the latest-chunk check misses and
/// the binary search covers one more chunk, so its midpoints can move to
/// chunks that were not read at simulation. Declaring the next chunk in the
/// footprint does not always prevent this.
fn lookup_checkpoint_at(e: &Env, ledger: u32, num: u32, checkpoint_type: &CheckpointType) -> u128 {
    if num == 0 {
        return 0;
    }

    // Check the latest chunk first: most lookups end here.
    let last_chunk_index = (num - 1) / CHECKPOINTS_PER_CHUNK;
    let latest = get_chunk(e, checkpoint_type, last_chunk_index);
    let filled = (num - 1) % CHECKPOINTS_PER_CHUNK + 1;
    if let Some(votes) = votes_in_chunk_at(&latest, filled, ledger) {
        return votes;
    }
    if last_chunk_index == 0 {
        return 0;
    }

    // Check if ledger is before the first checkpoint
    let mut found = get_chunk(e, checkpoint_type, 0);
    if !chunk_starts_at_or_before(&found, ledger) {
        return 0;
    }

    // Binary search for the last chunk that starts at or before `ledger`.
    // The latest chunk is already ruled out.
    let mut low: u32 = 0;
    let mut high: u32 = last_chunk_index - 1;

    while low < high {
        let mid = low + (high - low).div_ceil(2);
        let chunk = get_chunk(e, checkpoint_type, mid);
        if chunk_starts_at_or_before(&chunk, ledger) {
            low = mid;
            found = chunk;
        } else {
            high = mid - 1;
        }
    }

    votes_in_chunk_at(&found, CHECKPOINTS_PER_CHUNK, ledger)
        .expect("the chunk was selected because it starts at or before `ledger`")
}

/// Returns the votes of the last checkpoint among the first `filled` slots of
/// `chunk` recorded at or before `ledger`, or `None` if every one of them is
/// after `ledger`.
fn votes_in_chunk_at(chunk: &Vec<Checkpoint>, filled: u32, ledger: u32) -> Option<u128> {
    for i in (0..filled).rev() {
        let checkpoint = chunk.get_unchecked(i);
        if checkpoint.ledger <= ledger {
            return Some(checkpoint.votes);
        }
    }
    None
}

/// Returns `true` if the first checkpoint in `chunk` was recorded at or
/// before `ledger`.
fn chunk_starts_at_or_before(chunk: &Vec<Checkpoint>, ledger: u32) -> bool {
    chunk.first().is_some_and(|checkpoint| checkpoint.ledger <= ledger)
}

/// Applies a [`CheckpointOp`] to compute the new votes value from the
/// previous value and a delta.
fn apply_checkpoint_op(e: &Env, previous: u128, op: CheckpointOp, delta: u128) -> u128 {
    match op {
        CheckpointOp::Add => previous
            .checked_add(delta)
            .unwrap_or_else(|| panic_with_error!(e, VotesError::MathOverflow)),
        CheckpointOp::Sub => previous
            .checked_sub(delta)
            .unwrap_or_else(|| panic_with_error!(e, VotesError::MathOverflow)),
    }
}

/// Returns the storage key for the checkpoint chunk at the given chunk index.
fn chunk_storage_key(checkpoint_type: &CheckpointType, chunk_index: u32) -> VotesStorageKey {
    match checkpoint_type {
        CheckpointType::TotalSupply => VotesStorageKey::TotalSupplyCheckpointChunk(chunk_index),
        CheckpointType::Account(account) => {
            VotesStorageKey::DelegateCheckpointChunk(account.clone(), chunk_index)
        }
    }
}

/// Returns the checkpoint chunk at the given chunk index.
///
/// # Errors
///
/// * [`VotesError::CheckpointNotFound`] - If no chunk exists at the given
///   index.
fn get_chunk(e: &Env, checkpoint_type: &CheckpointType, chunk_index: u32) -> Vec<Checkpoint> {
    let key = chunk_storage_key(checkpoint_type, chunk_index);
    let Some(chunk) = e.storage().persistent().get::<_, Vec<Checkpoint>>(&key) else {
        panic_with_error!(e, VotesError::CheckpointNotFound);
    };
    e.storage().persistent().extend_ttl(&key, VOTES_TTL_THRESHOLD, VOTES_EXTEND_AMOUNT);
    chunk
}

/// Returns the checkpoint at `index`, which must be lower than the number of
/// checkpoints.
fn get_existing_checkpoint(e: &Env, checkpoint_type: &CheckpointType, index: u32) -> Checkpoint {
    get_chunk(e, checkpoint_type, index / CHECKPOINTS_PER_CHUNK)
        .get_unchecked(index % CHECKPOINTS_PER_CHUNK)
}

/// Returns a new chunk holding `checkpoint` in its first slot and the empty
/// placeholder in all the others.
fn new_chunk(e: &Env, checkpoint: Checkpoint) -> Vec<Checkpoint> {
    let mut chunk = Vec::new(e);
    chunk.push_back(checkpoint);
    for _ in 1..CHECKPOINTS_PER_CHUNK {
        chunk.push_back(Checkpoint { ledger: 0, votes: 0 });
    }
    chunk
}

/// Returns the number of checkpoints for the given checkpoint type.
fn get_num_checkpoints(e: &Env, checkpoint_type: &CheckpointType) -> u32 {
    match checkpoint_type {
        CheckpointType::TotalSupply => {
            let key = VotesStorageKey::NumTotalSupplyCheckpoints;
            e.storage().instance().get(&key).unwrap_or(0)
        }
        CheckpointType::Account(account) => {
            let key = VotesStorageKey::NumCheckpoints(account.clone());
            if let Some(checkpoints) = e.storage().persistent().get::<_, u32>(&key) {
                e.storage().persistent().extend_ttl(&key, VOTES_TTL_THRESHOLD, VOTES_EXTEND_AMOUNT);
                checkpoints
            } else {
                0
            }
        }
    }
}

/// Pushes a new checkpoint or updates the last one if same ledger sequence
/// number. Returns (previous_votes, new_votes).
///
/// Every chunk holds all its slots from the start, so writing a chunk always
/// writes the same number of bytes, however many checkpoints it holds. The
/// checkpoint count is written on both paths for the same reason. Third
/// parties adding checkpoints therefore change neither the keys a prepared
/// transaction writes nor the number of bytes, unless a new chunk is started
/// in between.
fn push_checkpoint(
    e: &Env,
    checkpoint_type: &CheckpointType,
    op: CheckpointOp,
    delta: u128,
) -> (u128, u128) {
    let num = get_num_checkpoints(e, checkpoint_type);
    let ledger = e.ledger().sequence();

    // The chunk holding the latest checkpoint, if there is one
    let latest = (num > 0).then(|| {
        let chunk = get_chunk(e, checkpoint_type, (num - 1) / CHECKPOINTS_PER_CHUNK);
        let last_checkpoint = chunk.get_unchecked((num - 1) % CHECKPOINTS_PER_CHUNK);
        (chunk, last_checkpoint)
    });

    let previous_votes = latest.as_ref().map_or(0, |(_, cp)| cp.votes);
    let votes = apply_checkpoint_op(e, previous_votes, op, delta);
    let checkpoint = Checkpoint { ledger, votes };

    let new_num = match latest {
        // Same ledger sequence number: update the latest checkpoint in place
        Some((mut chunk, last_checkpoint)) if last_checkpoint.ledger == ledger => {
            chunk.set((num - 1) % CHECKPOINTS_PER_CHUNK, checkpoint);
            let key = chunk_storage_key(checkpoint_type, (num - 1) / CHECKPOINTS_PER_CHUNK);
            e.storage().persistent().set(&key, &chunk);
            num
        }
        // Otherwise add checkpoint `num`, starting a new chunk if the latest
        // one is full
        latest => {
            let chunk = match latest {
                Some((mut chunk, _)) if !num.is_multiple_of(CHECKPOINTS_PER_CHUNK) => {
                    chunk.set(num % CHECKPOINTS_PER_CHUNK, checkpoint);
                    chunk
                }
                _ => new_chunk(e, checkpoint),
            };
            let key = chunk_storage_key(checkpoint_type, num / CHECKPOINTS_PER_CHUNK);
            e.storage().persistent().set(&key, &chunk);
            num + 1
        }
    };

    // Written even when unchanged, so both paths write the same entries
    match checkpoint_type {
        CheckpointType::TotalSupply => {
            let num_key = VotesStorageKey::NumTotalSupplyCheckpoints;
            e.storage().instance().set(&num_key, &new_num);
        }
        CheckpointType::Account(account) => {
            let num_key = VotesStorageKey::NumCheckpoints(account.clone());
            e.storage().persistent().set(&num_key, &new_num);
        }
    }

    (previous_votes, votes)
}
