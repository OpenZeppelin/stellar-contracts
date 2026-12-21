<!-- markdownlint-disable MD024 -->

# Changelog

All notable changes to this project will be documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)

## Unreleased

### Added

- `governor::timelock_control`: delays the execution of passed proposals through a timelock
  contract. It provides the `GovernorTimelockControl` trait (`timelock()`), `set_timelock` /
  `get_timelock`, and the `queue`, `execute` and `cancel` helpers for the `Governor` methods.
  `queue` schedules a callback to the governor's `execute` in the timelock, `execute` accepts
  only calls from the timelock, and `cancel` cancels the timelock operation of a queued
  proposal along with the proposal. New `GovernorError` variants: `TimelockNotSet` (4224),
  `TimelockAlreadySet` (4225) and `UnauthorizedExecutor` (4226)
  ([#1026](https://github.com/OpenZeppelin/stellar-contracts/pull/1026)).
- `votes::migrate_checkpoint_chunk`: builds one chunk of a checkpoint history written by
  v0.8.x, for contracts upgraded from v0.8.x. The votes module docs also cover adding votes to a
  token that already has holders
  ([#1048](https://github.com/OpenZeppelin/stellar-contracts/issues/1048)).
- `GovernorError::UnauthorizedCanceller` (4227), for a caller that is not allowed to cancel a
  proposal
  ([#1026](https://github.com/OpenZeppelin/stellar-contracts/pull/1026)).

### Changed

- **Breaking:** the votes module stores checkpoints in chunks of `CHECKPOINTS_PER_CHUNK`
  instead of one entry per checkpoint, so that checkpoints added by other accounts no longer
  make prepared transactions fail. The `VotesStorageKey` variants `DelegateCheckpoint` and
  `TotalSupplyCheckpoint` are replaced by `DelegateCheckpointChunk` and
  `TotalSupplyCheckpointChunk`. Contracts upgraded from v0.8.x have to build the chunks with
  `votes::migrate_checkpoint_chunk` (see "Upgrading from v0.8.x" in the votes module docs)
  ([#994](https://github.com/OpenZeppelin/stellar-contracts/pull/994),
  [#1048](https://github.com/OpenZeppelin/stellar-contracts/issues/1048)).
- **Breaking:** `Governor::queue` and `governor::queue` take a `delay` (the number of ledgers to
  wait, counted from the ledger in which `queue` runs) instead of an absolute `eta`. The
  `ProposalQueued` event still carries `eta`, now computed as the queuing ledger plus `delay`.
  With an absolute `eta`, a `queue` transaction that landed in a later ledger than the one its
  client read came out below the timelock's minimum delay and failed
  ([#1026](https://github.com/OpenZeppelin/stellar-contracts/pull/1026)).
- The `fungible-governor-timelock` example uses `governor::timelock_control`. Its `queue` is
  restricted to accounts with the `queuer` role, and its constructor takes two new arguments,
  `admin` and `queuers`
  ([#1026](https://github.com/OpenZeppelin/stellar-contracts/pull/1026)).
- In the `fungible-governor` and `fungible-governor-timelock` examples, and in the
  `Governor::cancel` doc example, a `cancel` call from anyone other than the proposer now fails
  with `GovernorError::UnauthorizedCanceller` instead of an untyped `assert!` panic
  ([#1026](https://github.com/OpenZeppelin/stellar-contracts/pull/1026)).
- Bump `soroban-sdk` to 30.0.0 and `soroban-poseidon` to 30.0.0. Building contracts requires
  stellar-cli 30.0.0 or later. `stellar-confidential` is published separately from the other
  crates, once an `ultrahonk_soroban_verifier` release on soroban-sdk 30 is on crates.io
  ([#1021](https://github.com/OpenZeppelin/stellar-contracts/pull/1021)).

### Fixed

- Governor docs no longer refer to a `TimelockControl` extension and a `storage::get_timelock`
  function that did not exist. They also no longer suggest `timelock::cancel_operation` for
  cancelling a queued proposal's timelock operation: it acts on the storage of the contract
  that calls it, so called from the governor it never reaches the timelock
  ([#1026](https://github.com/OpenZeppelin/stellar-contracts/pull/1026)).
- Smart accounts: `do_check_auth` rejects a context after the first when none of its rule's signers is in the `AuthPayload`, so a rule that relies on its policies alone, such as a social recovery rule, authorizes only the root of the authorization entry. `social_recovery::enforce` also rejects a completion with an authenticated signer. A key can no longer retire an executable recovery attempt by declaring the completion as a sub-invocation that never runs ([#1025](https://github.com/OpenZeppelin/stellar-contracts/pull/1025)).
