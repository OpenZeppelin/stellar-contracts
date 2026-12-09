<!-- markdownlint-disable MD024 -->

# Changelog

All notable changes to this project will be documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Release candidates
have no section of their own: their changes are listed under the final release.

The sections up to 0.8.0 were written afterwards, from the release notes and the git history.
They summarize each release and mark its main breaking changes; they are not a migration guide,
and the comparison of two tags remains the complete record. They do not list every new variant
of a public enum, which can break an exhaustive match.

## Unreleased

### Added

- `stellar-finance` crate with a `vesting` module: a vesting contract that holds SEP-41 tokens and
  releases them to its `Ownable` owner on one fixed schedule (start, cliff, end). Schedules are
  customized by overriding `vesting_curve` (linear by default). Examples in
  `examples/vesting-wallet/linear` and `examples/vesting-wallet/monthly-steps`; errors in the new
  7000–7999 range (#990)
- Smart Accounts: `social_recovery` policy that lets a quorum of guardians restore access to a smart
  account after a delay, with an example policy contract (#993)
- Smart Accounts: `recipient_guard` policy that limits a context rule to token transfers to an
  allowlist of up to 20 `MuxedAddress` recipients, with an example in
  `examples/multisig-smart-account/recipient-guard-policy` (#1008)
- Smart Accounts: `testutils` feature of `stellar-accounts` that lets policy authors install a
  policy and run the real `__check_auth` with selected Ed25519 signers (#998)
- Confidential Token: opt-in permissioned compliance profile (`PermissionedHooks`): eligibility and
  freeze are enforced on-chain, every account registered under the profile is bound to the
  designated auditor (an existing deployment that switches to these hooks must first freeze the
  accounts registered with another auditor), and a configured approver can be required to authorize
  every credit; `withdraw` checks both accounts but needs no approver. The profile adds
  `ConfidentialPermissioned::recover` for a frozen account, with its circuit and verification key.
  No `ConfidentialToken` entry point changes. `set_compliance_config` reverts with
  `EligibilityRequired` when it would leave a permissioned deployment without an eligibility gate
  (#976, #1011)

### Changed

- **Breaking:** Confidential Token: the eight `Hooks` callbacks lose their default bodies, so a
  custom `Hooks` implementation must define all of them; `NoHooks` is the no-op implementation
  (#976)
- **Breaking:** Governor is split into three traits, `GovernorSettings`, `GovernorQueries` and
  `Governor`, and the proposal lifecycle reads its settings and outcome through `Self::`, so
  overridden settings (threshold, voting delay, voting period) and outcome rule are enforced. Adds
  the read-only `proposal_succeeded`. The generated `Client`, `Args` and `Spec` types split the same
  way (`GovernorSettings*`, `GovernorQueries*`, `Governor*`). The default `proposal_state` evaluates
  `quorum` only once voting has ended, so a check that must run on every vote moves out of a
  `quorum` override. `storage::propose` takes the `ProposalSettings`, and `storage::cast_vote`,
  `storage::queue` and `storage::execute` take the proposal state, which the caller computes;
  `storage::check_proposal_state` is removed, `get_proposal_state` takes `succeeded: bool` instead
  of the quorum, `GovernorStorageKey` is replaced by `GovernorSettingsStorageKey` and
  `ProposalStorageKey`, and items moved out of `governor::storage` are reached as `governor::<item>`
  (#973)
- **Breaking:** Votes: checkpoints are stored in chunks of `CHECKPOINTS_PER_CHUNK` (10), so the
  storage keys a prepared `cast_vote` or `propose` touches change only when a new chunk is started,
  not with every new checkpoint. `VotesStorageKey::DelegateCheckpoint` and `TotalSupplyCheckpoint`
  are replaced by `DelegateCheckpointChunk` and `TotalSupplyCheckpointChunk`; deployed contracts
  need a storage migration that writes every chunk with all its slots (unused ones zeroed) and keeps
  the checkpoint counts. `get_checkpoint` also reads the checkpoint count, and an update in the same
  ledger writes it, which hand-built footprints must include. A voting-units entry that falls to
  zero is kept with the value `0` instead of being removed (#994)
- **Breaking:** Smart Accounts: the spending-limit policy tracks its window in a fixed ring of at
  most 25 buckets instead of one entry per transfer. `SpendingLimitData` changes fields,
  `SpendingEntry`, `MAX_HISTORY_ENTRIES` and `HistoryCapacityExceeded` (error code 3224) are
  removed, and `get_spent_in_period` is added. Spent amounts leave the window at bucket boundaries,
  so an amount can count for longer than `period_ledgers`. Entries written by earlier versions do
  not decode; see the migration guide in `packages/accounts/README.md` (#1006)
- **Breaking:** Smart Accounts: policy enforcement events omit call and constructor arguments
  (`EnforcedContext`, where both contract-creation contexts are reported as `CreateContract` and an
  external reference is identified by its owner and the SHA-256 of its tag), threshold events carry
  signer registry IDs instead of full signers, and `context_rule_id` moves into the topics; event
  decoders must be updated (#896)
- **Breaking:** RWA document manager: `BUCKET_SIZE` drops from 50 to 25 and `MAX_BUCKETS` rises from
  100 to 200, so `get_documents` stays within the network limit on events plus return value. A
  contract that stored more than 25 documents must rewrite its buckets before any document function
  runs on the new code: until the rewrite is complete, reads return the wrong documents and writes
  corrupt the buckets. The batched migration is in the documentation of `BUCKET_SIZE` in
  [`doc_manager/mod.rs`](packages/tokens/src/rwa/extensions/doc_manager/mod.rs) (#981)
- Fungible `Compose`: `TotalSupply` is optional next to `RWA`, `Vault` and `Capped` (#986)
- **Breaking:** Fee Abstraction: `collect_fee_and_invoke` rejects a target call whose top-level
  arguments include the forwarder's own address, through the new `validate_target_args` and
  `InvalidTargetArgs` (error code 5007) (#1010)
- **Breaking:** Examples: the multisig smart account takes its default context rule name as a
  constructor argument, and the factory's `predict_address` and `deploy` take it too, as part of the
  predicted account address; `predict_address` validates the default rule as `deploy` does (#910)

### Fixed

- Smart Accounts: the weighted-threshold policy validates the threshold against the weights of the
  context rule's signers only in `install`, `set_threshold` and `set_signer_weight` (#1002)
- Smart Accounts: the spending-limit policy checks its totals for overflow in `enforce` and reverts
  with `SpendingLimitError::MathOverflow` (error code 3228) (#1009)
- RWA: the max-balance module resolves a recovered wallet's identity when tokens are burned from it
  (#1000)
- RWA: the initial-lockup module prunes expired locks on both wallets before merging them on
  recovery (#971)
- Vault: `max_deposit` returns the largest deposit that mints no more than `max_mint` shares, and
  `0` when no positive deposit fits; it used to report amounts that mint zero shares (#965)
- **Breaking:** Non-fungible: revoking a token approval (`approve` with `live_until_ledger = 0`)
  emits the address whose approval was removed, and emits nothing when the token has no stored
  approval. `approve_for_all` is unchanged (#978)
- Non-fungible royalties: `royalty_info` no longer overflows for large sale prices (#980)
- Confidential Token: `set_spender` rejects a `live_until_ledger` in the past or beyond the maximum
  with `InvalidLiveUntilLedger` (error code 3515) (#963)
- **Breaking:** Confidential Token: folded blindings are witnessed as two 128-bit limbs, so an
  account can still prove after a proofless fold; the withdraw, transfer, `set_spender` and clawback
  verification keys are regenerated, so provers and the verification keys a deployment has
  registered must switch to the new circuits together (#1001)
- `examples/rwa/sign-claim` builds outside the workspace (#969)

## 0.8.0 (2026-10-20)

### Added

- `stellar-confidential` crate (Confidential Token): confidential balances and transfers for an
  underlying SEP-41 token. Balances are Pedersen commitments on the Grumpkin curve, every operation
  that opens or re-randomizes a commitment carries an UltraHonk proof verified cross-contract
  (`deposit`, `merge` and `revoke_spender` need none), and auditors recover amounts through
  per-transfer ECDH. The crate ships the token, an auditor key registry, a verification key
  registry, and a compliance extension (freezing, SAC `authorized()` passthrough, external
  authorization policy, clawback). Noir circuits with pinned verification keys live in
  `packages/confidential/circuits`, and `examples/confidential` has a compliant token, an
  allowlist policy and a factory (#712, #715, #727, #728, #730, #731, #732, #733, #734, #735,
  #820, #853, #854, #855, #872, #922, #941, #943)
- Fungible and non-fungible: `Compose<(...)>` selects the contract type by listing the extensions a
  token is made of; unsupported lists fail to compile, with a diagnostic for an incompatible pair
  and for a missing or duplicate `TotalSupply` (#795, #821)
- Fungible: `Capped` is a contract type that checks the cap on every mint routed through it,
  including `deposit` and `mint` on a capped vault (#885, #913)
- Fungible: Allowlist and Blocklist can be combined (#881)
- Non-fungible: Votes works with Enumerable and Consecutive (#878), and Consecutive works with
  Royalties (#879)
- RWA: seven compliance modules ported from T-REX — country allow and country restrict (#724), max
  balance and supply limit (#726, #799), time-windowed transfer limits (#745), transfer allow
  (#747), initial lockup period (#748) — each with an example under `examples/rwa/`
- RWA: batch operations (#841) and muxed address support (#857)
- Smart Accounts: smart account factory example (#867)
- **Breaking:** Smart Accounts: contract-creation contexts distinguish a deployment from a WASM hash
  from one through an external executable reference, with the new
  `ContextRuleType::CreateContractExternalRef` variant, which exhaustive matches on the enum must
  handle (#866)
- Contract Utils: Grumpkin curve arithmetic (#729); `Wad` gains `ln`, `exp` and `powf` (#693);
  `I256` `mul_div` recovers from phantom overflow (#851)

### Changed

- **Breaking:** Smart Accounts: signers commit to
  `sha256(AuthDigestPreimage { account, signature_payload, context_rule_ids }.to_xdr())`, so the
  signed digest binds the smart account address, and `Delegated` signers authorize `__check_auth`
  with the preimage struct. `authenticate` takes the `AuthDigestPreimage` instead of the digest.
  Off-chain signing flows must be updated; see the migration guide in `packages/accounts/README.md`
  (#868)
- **Breaking:** fungible tokens track the total supply only with the `TotalSupply` extension (`RWA`,
  `Vault` and `Capped` require it). `total_supply` moves from `FungibleToken` to the new
  `FungibleTotalSupply` trait, which a contract implements to keep the entry point and which
  `RWAToken` requires. The counter moved out of instance storage: a token upgraded from v0.7.x that
  keeps tracking the supply must migrate it with `migrate_total_supply` (see
  `examples/upgradeable/v2`) (#795, #933)
- **Breaking:** mint through the selected contract type,
  `<Self as FungibleToken>::ContractType::mint(...)`. Calling a primitive such as `Base::mint` or
  `Base::burn` directly still compiles but skips the contract type's bookkeeping (supply counter,
  cap, voting units, enumeration). The non-fungible primitives are renamed: `sequential_mint`
  becomes `mint`, `mint` with a token id and `Enumerable::non_sequential_mint` become
  `mint_with_id`, and `Consecutive::batch_mint` becomes `mint_range`; the token royalty functions
  (`set_token_royalty`, `remove_token_royalty`, `royalty_info`) move to the `RoyaltySupport` trait,
  which callers bring into scope and a custom royalties contract type implements (#879, #911)
- **Breaking:** RWA compliance: the `CanTransfer` and `CanCreate` hooks are removed, and a module
  registered under them must be registered again under `Transferred` or `Created`. `Transferred`,
  `Created` and `Destroyed` both enforce the rule (by panicking) and update module state; module
  hooks receive `AccountSnapshot`s, and the transfer hooks a `TransferKind`, so token, compliance
  contract and modules are upgraded together. `RWA::validate_transfer` takes `AccountSnapshot`s and
  a `FromVerification` argument and no longer calls the compliance contract, so a custom transfer
  must call the `transferred` hook after it, as `RWA::transfer` does (#748, #801, #841)
- **Breaking:** RWA batch operations add required trait methods: an `RWAToken` implementation must
  define and authorize `batch_forced_transfer`, `batch_mint`, `batch_burn`,
  `batch_set_address_frozen`, `batch_freeze_partial_tokens` and `batch_unfreeze_partial_tokens`, and
  an `IdentityRegistryStorage` implementation `batch_add_identity` (#841)
- **Breaking:** a number of `#[contracterror]` variants are renumbered, so that error codes are
  unique across all packages, and each package owns a disjoint range (see
  [`ARCHITECTURE.md`](ARCHITECTURE.md#error-codes)). Clients and tests that match on numeric codes
  must be updated (#928)
- **Breaking:** non-fungible `get_approved` panics with `NonExistentToken` for a nonexistent token
  instead of returning `None` (#935, #944)
- **Breaking:** RWA compliance modules: a module can be registered to more than one token. The
  storage functions `get_compliance_address` and `set_compliance_address` take the token, the trait
  method `set_compliance_address` takes `token` and `operator`, and the binding is stored per token,
  so it must be set again after an upgrade. The `verify_required_hooks`, `hooks_verified` and
  `module_name` helpers are removed (#723, #726)
- **Breaking:** RWA: `RWA::transfer` takes `to` as a `MuxedAddress`, and the `transfer` event of a
  transfer to a muxed destination carries `to_muxed_id` next to the amount (#857)
- **Breaking:** RWA: `mint` is rejected while the contract is paused (`EnforcedPause`) or the
  recipient is frozen (`AddressFrozen`) (#717)
- **Breaking:** RWA identity registry storage: `modify_identity` and its `IdentityModified` event
  are removed. The token binder keeps the bound tokens in one list of at most 75 (10,000 before),
  `get_token_by_index` and `get_token_index` are removed, and existing bindings need a storage
  migration (#803, #924)
- **Breaking:** Contract Utils: `Wad::pow` and `checked_pow` are renamed `powi` and `checked_powi`
  (#693)
- Smart Accounts: spending-limit history is capped at the reachable ledger entry limit (#848)
- **Breaking:** Vault: a non-zero deposit that mints zero shares and a non-zero redemption that
  returns zero assets are rejected; the virtual supply is bounded and reported in `max_deposit` and
  `max_mint` (#883, #895, #915, #921)
- Fee Abstraction: `Eager` consumes the whole approval and requires a balance-conserving fee token
  (#873, #919)
- **Breaking:** `soroban-sdk` 28.0.0. The `experimental_spec_shaking_v2` feature of the SDK is no
  longer requested, and release WASM is built with `stellar contract build` (#749, #816, #866)

### Fixed

- Non-fungible: `approve_for_all` rejects a `live_until_ledger` beyond the maximum (#695)
- RWA: the identity verifier emits `IdentityRegistryStorageSet` when its registry is set, and the
  claim issuer checks the maximum number of registries of a signing key before applying a change
  (#696)
- RWA: forced transfers enforce identity verification on the recipient (#714)
- RWA: account recovery no longer releases tokens locked by the initial-lockup module (#801), the
  max-balance module finds the deleted account on the recovery path (#760), and a zero-balance
  recovery carries the freeze status over (#871)
- RWA: an identity cannot be removed while its wallet holds a balance in a token bound to the
  registry (#803), and the identity of a recovery target cannot be removed while the recovered
  wallet still holds a balance in such a token; a recovery still pending from v0.7.x has no link to
  its old wallet and is not covered (#924)
- RWA: mint lockups are pruned eagerly (#810), and the transfer-allow module refreshes the allowlist
  entries of both parties on standard and delegated transfers (#812)
- Smart Accounts: the spending-limit policy does not check a zero-value transfer against the limit,
  and records no history entry and emits no `SpendingLimitEnforced` event for it (#759)
- Governor: a voting period of `0` is rejected (#835)
- Contract Utils: checked fixed-point helpers no longer revert on an intermediate `I256` overflow
  (#740), and the `exp` boundaries no longer abort the `checked_*` variants (#808);
  `Wad::checked_div_int` returns `None` for `i128::MIN / -1` instead of panicking (#754)
- SAC admin generic: the amount argument index for `mint` and `clawback` is corrected (#811)
- Fee Abstraction: removing a fee token extends the TTL of the token entries it moves (#917)

### Security

- Smart Accounts: `do_check_auth` rejects a `Delegated` signer that is the contract of a context
  being authorized (`DelegatedSignerIsContextContract`), and `add_context_rule`, `add_signer` and
  `batch_add_signer` reject the smart account as its own `Delegated` signer (`SelfDelegatedSigner`).
  A custom `__check_auth` that calls `authenticate` directly is protected only if it calls
  `validate_no_delegated_context_contract` first, as described under 0.7.3
  ([GHSA-jpg9-m7w4-c7wc](https://github.com/OpenZeppelin/stellar-contracts/security/advisories/GHSA-jpg9-m7w4-c7wc))

## 0.7.3 (2026-10-20)

### Security

- `stellar-accounts`: fixes
  [GHSA-jpg9-m7w4-c7wc](https://github.com/OpenZeppelin/stellar-contracts/security/advisories/GHSA-jpg9-m7w4-c7wc):
  a `Signer::Delegated` signer could authorize a smart account without any signature, when the
  delegated address was the contract requesting the account's authorization or when delegation
  looped back to the account. All users of `stellar-accounts` < 0.7.3 should upgrade and redeploy
  or upgrade their smart account contracts. The check runs in the account that authorizes back,
  so an account is protected only when the accounts it delegates to are upgraded as well.
  - `do_check_auth` rejects a `Delegated(addr)` signer when `addr` is the contract of any context
    being authorized, via the new public `validate_no_delegated_context_contract`
    (`SmartAccountError::DelegatedSignerIsContextContract`, error code 3017).
  - `add_context_rule`, `add_signer` and `batch_add_signer` reject a `Delegated` signer pointing to
    the smart account itself, via the new public `validate_no_self_delegation`
    (`SmartAccountError::SelfDelegatedSigner`, error code 3018).

### Changed

- A contract listed as a `Delegated` signer can no longer authorize the account just by calling
  `require_auth()` on it; it now fails with error code 3017. The delegate must authenticate against
  the operation digest through its own `__check_auth`.
- **Breaking:** a custom `__check_auth` that calls `authenticate` directly, instead of
  `do_check_auth`, must call `validate_no_delegated_context_contract` first.

## 0.7.2 (2026-06-09)

### Changed

- `soroban-sdk` 26.1.0, which fixes
  [stellar/rs-soroban-sdk#1875](https://github.com/stellar/rs-soroban-sdk/issues/1875) affecting the
  use of `soroban_sdk::auth::Context` in `stellar-accounts`

## 0.7.1 (2026-04-10)

### Added

- Governance: public `Timelock` trait for timelock controllers. The `fungible-governor-timelock`
  example records timelock operation IDs and cancels the corresponding timelock operation when a
  proposal is cancelled (#683)
- `[package.metadata.stellar] cargo_inherit = true` in the package and example manifests, for
  SEP-49 source validation (#680)

## 0.7.0 (2026-04-03)

### Added

- Governance: `Votes` with fungible and non-fungible extensions (#552), and a Governor (#563) with
  dynamic quorum (#647, #670) and a `queue` step (#659); examples `fungible-votes`,
  `fungible-governor` and `fungible-governor-timelock` (#552, #563, #665)
- `stellar-zk-email` crate with a DKIM registry (#592); not yet published to crates.io
- RWA: compliance module base architecture with guidelines for writing a compliance module (#607),
  and RWA examples in `examples/rwa` (#614)
- Smart Accounts: `get_signer_id` and `get_policy_id` (#664), policy install and uninstall events
  (#616), and a weighted-threshold policy example (#666)
- Default implementations for trait methods that delegate to the matching storage functions (#604)

### Changed

- **Breaking:** the `#[derive(Upgradeable)]` and `#[derive(UpgradeableMigratable)]` macros are
  removed; implement the `Upgradeable` trait directly with the `upgradeable::upgrade` helper, and
  sequence a migration entry point with `get_schema_version` / `set_schema_version`. The derives
  called the `_require_auth` hook before `upgrade` and `migrate`; the helper checks nothing, so the
  contract authorizes both entry points itself (#585)
- **Breaking:** Smart Accounts rework: canonical keys and signers, size limits for external signers,
  and direct context rule hints that select the rule to match (#581, #657); the signed digest binds
  the context rule IDs (#655); fingerprints are removed (#663); signers are authenticated after
  matching, and `authenticate` takes one signer and its signature per call (#667).
  `Policy::can_enforce` is removed (a policy rejects inside `enforce`), `get_context_rules` is
  removed, `get_validated_context` becomes `get_validated_context_by_id` and takes the rule ID, and
  signers and policies are managed by ID (#581)
- **Breaking:** Smart Accounts storage, auth payload and events: context rules are stored under
  `ContextRuleData`, with registries of signers and policies, so an account upgraded in place must
  migrate its rules; `__check_auth` takes `AuthPayload { signers, context_rule_ids }` instead of
  `Signatures`, with one rule ID per authorization context; `ContextRuleUpdated` becomes
  `ContextRuleMetaUpdated`, the signer and policy membership events carry registry IDs, and the
  policy enforcement topics lose `policy`: `simple_policy_enforced`, `weighted_policy_enforced` and
  `spending_limit_policy_enforced` become `simple_enforced`, `weighted_enforced` and
  `spending_limit_enforced` (#581, #616)
- **Breaking:** Smart Accounts: `Verifier` gains the required methods `canonicalize_key` and
  `batch_canonicalize_key`. A deployed verifier needs them before an account registers an external
  signer with it (#581, #657)
- **Breaking:** governance counts time in ledgers instead of timestamps: the timelock stores
  `OperationLedger` instead of `Timestamp`, `get_timestamp` becomes `get_operation_ledger`,
  `UNSET_TIMESTAMP` and `DONE_TIMESTAMP` become `UNSET_LEDGER` and `DONE_LEDGER`, and after an
  upgrade the stored minimum delay is read as ledgers and the stored operations, pending and done,
  need migrating (#569)
- **Breaking:** RWA: `transfer_from` requires the authorization of the spender instead of the
  holder, and runs the transfer validations before the allowance is spent (#550, #575)
- **Breaking:** RWA claims: claim messages and claim identifiers are domain-separated (prefixes
  `0x01` and `0x02`), so claims signed for the built-in verifiers must be signed again and stored
  revocations set again (#597)
- **Breaking:** Access: a pending ownership or admin transfer is stored as
  `PendingTransfer { address, live_until_ledger }`; resolve pending transfers before upgrading a
  deployed contract (#591)
- **Breaking:** Fungible: `capped::check_cap` takes the current total supply as a third argument
  (#662)
- **Breaking:** RWA is reorganized (#620), and country data is a `Val` instead of an associated
  type (#623)
- **Breaking:** storage keys are enums throughout the library: `Symbol` keys such as `CAP_KEY` and
  `METADATA_KEY` become enum variants (`CapStorageKey::Cap`, `FungibleStorageKey::Meta`), and
  fungible `StorageKey` becomes `FungibleStorageKey`. A token upgraded in place must move its cap
  and metadata to the new keys (#553)
- Governor: the proposal description is hashed from its bytes instead of its XDR encoding (#661)
- **Breaking:** Merkle distributor: the claim event carries a `u32` index and `set_claimed` is no
  longer public; the behaviour of resetting the root is documented (#601)
- Macros: `has_any_role` panics with a contract error instead of a generic panic (#587)
- **Breaking:** fixed-point math: the `SorobanMulDiv` trait and the former `math` re-exports are
  removed in favour of the free functions in `math::i128_fixed_point` and `math::i256_fixed_point`,
  with consistent error handling: the unchecked functions trap on a division by zero instead of
  returning a contract error (#580)
- `soroban-sdk` 25.3.0 (#559, #615); the fix for spec leakage reduces the size of compiled
  contracts (#615)

### Fixed

- RWA: TTL extension on identity registry storage reads (#577)
- Non-fungible: `approve_for_owner` checks the upper bound of `live_until_ledger` (#584)
- Access: accepting a pending ownership or admin transfer after its `live_until_ledger` is rejected
  with `TransferExpired` (#591), and expired pending transfers no longer block renouncing ownership
  or admin roles (#648)
- Fungible: burnable overrides take effect (#622)
- **Breaking:** Fungible: the `transfer` event data is the bare amount, as SEP-41 specifies, when no
  muxed ID is involved; a transfer to a muxed destination emits `MuxedTransfer`, with `to_muxed_id`
  and `amount`, under the same topic (#646)
- Contract Utils: checked `I256` division no longer traps on `MIN / -1` (#645)
- Smart Accounts: the spending-limit policy installs only on `CallContract` rules
  (`OnlyCallContractAllowed`), and rejects negative amounts (#649)

### Security

- Smart Accounts: the `context_rule_ids` introduced in `v0.7.0-rc.1` were not signed, which allowed
  a rule selection downgrade after signature collection; the signed digest now binds them (#655)

## 0.6.0 (2026-01-09)

### Added

- Governance: `stellar-governance` crate with a timelock controller, and the
  `timelock-controller` example (#494)
- Contract Utils: `Wad` fixed-point representation (#498) and a power function (#505)
- `stellar-fee-abstraction` crate: a fee forwarder that collects the fee in a fungible token
  through `collect_fee_and_invoke`, with permissioned and permissionless examples (#500, #543,
  #546)
- Access Control: `get_existing_roles`, for at most 256 roles. A role is indexed when its first
  member is granted, so a role that already has members at the upgrade is not listed until the index
  is backfilled (#517, #518)
- Smart Accounts: testnet deployment guide for the multisig smart account example, which moves from
  `examples/multisig` to `examples/multisig-smart-account` (#496)

### Changed

- **Breaking:** fungible `transfer` takes `to` as a `MuxedAddress`, in line with SEP-41, and the
  transfer event changes accordingly (#493)
- **Breaking:** the `#[default_impl]` macro is removed in favour of
  `#[contractimpl(contracttrait)]` (#525)
- **Breaking:** Access Control: `caller` becomes the last parameter of `grant_role`, `revoke_role`
  and `renounce_role`, and of the related storage functions, including `ensure_role` and
  `ensure_if_admin_or_admin_role` (#495)
- **Breaking:** Contract Utils: the `math::fixed_point` module is replaced; use `math::mul_div_i128`
  and `math::Rounding` (#505, #544)
- **Breaking:** Smart Accounts: `SmartAccount` gains the required method `get_context_rules_count`,
  which an existing implementation must add; it can delegate to
  `smart_account::get_context_rules_count` (#512)
- **Breaking:** Vault: `Vault::deposit`, `mint`, `withdraw` and `redeem` require the authorization
  of `operator` themselves and emit the deposit and withdrawal events. `deposit_internal` and
  `withdraw_internal` no longer emit them, so a contract that calls these directly emits the events
  itself. Issuing shares no longer emits the fungible `Mint` event (#523)
- Access Control: renouncing the admin is rejected while an admin transfer is in progress (#502)
- Non-fungible metadata name and symbol, and RWA identity metadata entries, are bounded (#508,
  #511)
- **Breaking:** Examples take names, symbols and URIs as constructor arguments (#490)

### Fixed

- Fungible: allowance bug (#513)
- Smart Accounts: uncaught panics on policy uninstall (#504); off-by-one in the spending-limit
  period, and `install` rejected for already installed policies (#512)
- Contract Utils: fixed-point calculation with negative values (#521), `checked_div` phantom
  overflow (#539), error reported for overflow instead of division by zero (#537), and rounding of
  negative results (#544)
- Fee Abstraction: check of the current contract address in `collect_fee` (#542)

## 0.5.1 (2025-10-31)

### Fixed

- **Breaking:** RWA: the compliance storage `DataKey` enum is renamed `ComplianceDataKey`, which
  fixes the JavaScript bindings of contracts in `examples` (#485)

## 0.5.0 (2025-10-28)

### Added

- Real-World Asset token based on ERC-3643 (T-REX), in `stellar-tokens`: identity registry storage
  and token binder, identity claims and claim issuers, claim topics and issuers, identity
  verifier, compliance, document manager and recovery (#342, #345, #348, #352, #356, #363, #366,
  #370, #415, #421, #424, #426, #432, #475)
- `stellar-accounts` crate (Smart Accounts): a context-centric framework that composes authorization
  intents with signers and policies, with simple-threshold, weighted-threshold and spending-limit
  policies, rejection of duplicate context rules, and a multisig example with Ed25519 and WebAuthn
  verifiers (#355, #365, #384, #427, #469)
- Token Vault modelled on ERC-4626, in `stellar-tokens`, with a decimals offset of at most 10 (#346,
  #420, #479)
- Contract Utils: fixed-point `muldiv` with floor and ceiling rounding (#346)

### Changed

- **Breaking:** contracts target `wasm32v1-none` instead of `wasm32-unknown-unknown` (#441)
- **Breaking:** `soroban-sdk` 23. Events are declared with `#[contractevent]`, which changes the
  encoding of their data (the fungible transfer and approval data become maps); event decoders must
  be updated. The allowlist and blocklist topics `allow`, `disallow`, `block` and `unblock` become
  `user_allowed`, `user_disallowed`, `user_blocked` and `user_unblocked` (#362)
- **Breaking:** the `impl_token_interface` macro is removed (#361)
- **Breaking:** access control error codes change (#479)

## 0.4.1 (2025-07-22)

### Added

- A README for each published package: `access`, `contract-utils`, `macros` and `tokens` (#340)

## 0.4.0 (2025-07-22)

### Changed

- **Breaking:** the crates are regrouped into `stellar-access`, `stellar-contract-utils`,
  `stellar-macros` and `stellar-tokens`, and import paths change accordingly (#337)

## 0.3.0 (2025-07-03)

### Added

- Access Control (#214) and Ownable (#216), with `only_role` and multiple-role macros (#318, #325),
  admin renounce (#316) and removal of unused roles (#306); `set_admin` and `set_owner` set the
  admin or owner once (#299)
- Merkle proofs (#222) and a Merkle distributor (#229, #230, #322)
- SAC admin wrapper (#215) and SAC admin generic (#232)
- Non-fungible royalties (#221, #251, #252, #296)
- Fungible allowlist and blocklist (#237), compatible with burnable (#294)

### Changed

- **Breaking:** Fungible: `FungibleToken` gets an associated `ContractType` (`Base` for the standard
  token), the free functions of the crate become associated functions of `Base`, and the `mintable`
  and `metadata` modules are folded into it (#234)
- **Breaking:** error codes are renumbered: the fungible codes move from 2xx to 1xx, the
  non-fungible ones from 3xx to 2xx, the pausable ones from 100 to 1000, and the upgradeable one
  from 110 to 1100 (#226)
- **Breaking:** `pausable::pause` and `unpause` no longer take a caller or require its auth, and
  their events no longer carry it. The pause flag moves from the `PAUSED` symbol key to
  `PausableStorageKey::Paused`, so a contract paused before an upgrade reads as unpaused (#324)
- **Breaking:** Upgradeable: `start_migration` is renamed `enable_migration` (#224)

## 0.2.0 (2025-05-12)

### Added

- Non-fungible token with the enumerable, consecutive and burnable extensions, and `name`, `symbol`
  and `token_uri` metadata (#75, #109, #122, #124, #130, #194)
- Upgradeable and migrations utilities (#117, #199)
- Capped extension for the fungible token (#61)
- `#[default_impl]` macro that fills in the methods an implementation of the token traits
  (`FungibleToken`, `FungibleBurnable`, `NonFungibleToken`, `NonFungibleBurnable`,
  `NonFungibleEnumerable`) leaves out (#141)
- Examples: `nft-consecutive`, `nft-enumerable`, `nft-sequential-minting`, `fungible-capped` and
  `upgradeable` (#61, #117, #132)

### Changed

- **Breaking:** the repository is restructured and the packages are renamed with the `stellar-`
  prefix, for example `openzeppelin-fungible-token` becomes `stellar-fungible` (#107)
- **Breaking:** Fungible: `set_allowance` no longer takes `emit` and no longer emits the approval
  event, which `approve` emits (#87); `do_transfer` is removed (#101); the generated clients
  `FungibleTokenClient`, `FungibleBurnableClient`, `FungibleMintableClient` and `PausableClient` are
  no longer exported (#126); and the TTL constants (`BALANCE_EXTEND_AMOUNT`,
  `INSTANCE_EXTEND_AMOUNT` and their thresholds) move to the `stellar-constants` crate (#107)

## 0.1.0 (2025-02-21)

### Added

- Fungible token for Stellar Soroban, compliant with SEP-41, with the mintable, burnable and
  metadata extensions (#13, #15, #16, #19)
- `Pausable` utility and its macros (#20, #22)
- Examples: `fungible-pausable`, `fungible-token-interface` and `pausable` (#23, #67)
