# Architecture

The design decisions behind OpenZeppelin Stellar Soroban Contracts and the reasoning that holds them together. This document answers **why** the library is shaped the way it is. For **how** to write code that fits — naming, ordering, idioms — see [`GUIDELINES.md`](GUIDELINES.md).

It is read by humans and by AI agents alike, to ground design choices in this project's constraints rather than generic patterns.

## Overview

OpenZeppelin Stellar Soroban Contracts is a library of smart-contract building blocks for the Stellar network, built using the Soroban SDK. It is consumed as a Rust dependency: each directory under `packages/` is a separate crate, and a contract developer implements the library's traits on their own contract.

The library follows a modular, trait-based architecture that promotes code reusability, extensibility, and maintainability. The architecture is designed to provide both high-level convenience functions and low-level granular control, allowing developers to choose the appropriate level of abstraction for their use cases.

Contracts compile to `wasm32v1-none`, and the library crates are `no_std` (see [Constraints and non-goals](#constraints-and-non-goals)).

## Repository layout

```text
stellar-contracts/
├── packages/            # Library crates, one per directory, named `stellar-<directory>`
├── examples/            # Example contracts, one directory per feature
├── test-utils/          # `stellar-test-utils`: unpublished test support shared by the workspace crates
├── bench/               # On-demand cost benchmarks, outside the Cargo workspace (`rwa-batch`)
├── audits/              # Security audit reports and their index (`audits/README.md`)
├── .github/             # CI workflows and `scripts/check_error_codes.py`
├── README.md            # What the library is, published crates, installation and usage
├── CHANGELOG.md         # User-facing changes per release
├── CONTRIBUTING.md      # Contribution process and the build / test / lint commands
├── RELEASING.md         # How a release is cut
├── SECURITY.md          # How to report a vulnerability
├── CODE_OF_CONDUCT.md   # Contributor Covenant
├── GUIDELINES.md        # Coding conventions (how code is written)
├── ARCHITECTURE.md      # This document (why the library is shaped this way)
├── AGENTS.md            # Entry point for AI coding agents: pointers to the files above
├── llms.txt             # Discovery entry point for AI integrators consuming the library
└── LICENSE              # MIT
```

### Packages

| Package | Crate | What it owns | Workspace dependencies (non-dev) |
| :--- | :--- | :--- | :--- |
| `packages/access` | `stellar-access` | `access_control` (role-based access control with an admin), `ownable` (single owner), `role_transfer` (the two-step transfer utility both of them use) | none |
| `packages/accounts` | `stellar-accounts` | Smart accounts: `smart_account` (context rules, signers, policies), `policies` (`simple_threshold`, `weighted_threshold`, `spending_limit`, `social_recovery`, `recipient_guard`), `verifiers` (`ed25519`, `webauthn`), and `testutils` behind the `testutils` feature | none |
| `packages/confidential` | `stellar-confidential` | Confidential token (encrypted balances, ZK proofs): the token at the crate root, plus `auditor`, `verifier` and `compliance`; the Noir workspace in `circuits/` (see [Noir circuits](#noir-circuits)); the specification in `docs/` | `stellar-contract-utils` |
| `packages/contract-utils` | `stellar-contract-utils` | Utilities: `pausable`, `upgradeable`, `crypto` (hashers, Merkle verification, Grumpkin), `math` (fixed-point arithmetic, `Wad`), `merkle_distributor` | none |
| `packages/fee-abstraction` | `stellar-fee-abstraction` | Fee forwarding (pay transaction fees in fungible tokens); a single module at the crate root | none (`stellar-tokens` and `stellar-macros` as dev-dependencies, in its tests) |
| `packages/finance` | `stellar-finance` | `vesting` (vesting wallet) | `stellar-access`, `stellar-contract-utils` |
| `packages/governance` | `stellar-governance` | `governor` (with `queries` and `settings`), `timelock`, `votes` | none |
| `packages/macros` | `stellar-macros` | Procedural macros: `only_admin`, `only_owner`, `only_role`, `has_role`, `only_any_role`, `has_any_role`, `when_paused`, `when_not_paused` | none at build time; the generated code calls into `stellar-access` and `stellar-contract-utils` |
| `packages/tokens` | `stellar-tokens` | Token implementations: `fungible`, `non_fungible`, `rwa` (real-world asset token, T-REX, and its periphery), `vault` (tokenized vault, ERC-4626) | `stellar-contract-utils`, `stellar-governance` |
| `packages/zk-email` | `stellar-zk-email` | `dkim_registry` (DKIM registry for zkEmail verification) | none |

Each package's `README.md` documents its modules for users. The audited commits and scopes are recorded in [`audits/README.md`](audits/README.md).

### Anatomy of a module

A module that owns state normally lives in its own directory. The smart-account policies are the exception: each is a single file under `packages/accounts/src/policies/`, with its tests in that directory's shared `test/`. The fungible token is the reference:

```text
packages/tokens/src/
├── fungible/            # Fungible token implementation
│   ├── extensions/      # Optional token extensions
│   ├── utils/           # Utility functions and helpers
│   ├── mod.rs           # Core trait definitions, constants, errors, and events
│   ├── overrides.rs     # Base contract type and override traits
│   ├── storage.rs       # Storage management and state operations
│   └── test.rs          # Comprehensive test suite
├── non_fungible/        # Non-fungible token implementation
├── rwa/                 # Real-world asset token (T-REX) and its periphery
├── vault/               # Tokenized vault (ERC-4626)
└── lib.rs
```

What goes into each file, and in which order, is specified in [`GUIDELINES.md`](GUIDELINES.md#layout-and-section-ordering).

### Examples, test support and benchmarks

- `examples/` has one directory per feature. Most hold a single contract crate; `confidential`, `fungible-governor`, `fungible-governor-timelock`, `multisig-smart-account`, `rwa`, `upgradeable` and `vesting-wallet` hold several crates. Two paths under `examples/` are excluded from the workspace: `examples/rwa/sign-claim` (a native CLI tool, not a WASM contract) and `examples/upgradeable/testdata` (prebuilt WASM files used by the upgrade tests).
- `test-utils/` is the unpublished `stellar-test-utils` crate. It exposes the Mainnet invocation resource limits shipped with the SDK and an assertion on the combined size of contract events and the return value.
- `bench/rwa-batch` is a cost benchmark for the RWA batch functions. It prints cost curves instead of asserting behaviour and is run on demand, which is why it sits outside the workspace.

## Core design principles

### Trait-based design with associated types

The library extensively uses Rust traits to define standard interfaces and behaviors, with a sophisticated approach to enable method overriding, and enforce mutually exclusive extensions through associated types:

#### Enforcing mutually exclusive extensions

One of the most sophisticated aspects of this architecture is how it prevents incompatible extensions from being used together. This is achieved through **associated types** and **trait bounds**:

```rust
// Core trait with associated type
trait NonFungibleToken {
    type ContractType: ContractOverrides;

    fn transfer(e: &Env, from: Address, to: Address, token_id: u32) {
        Self::ContractType::transfer(e, &from, &to, token_id);
    }
    // ... other methods
}

// Contract type markers
pub struct Base;        // Default implementation
pub struct Enumerable;  // For enumeration features
pub struct Consecutive; // For batch minting optimization
```

#### Extension trait constraints

Extensions are constrained to specific contract types using associated type bounds:

```rust
// Enumerable requires a contract type that keeps the enumeration bookkeeping
trait NonFungibleEnumerable: NonFungibleToken<ContractType: EnumerableContractType> {
    fn total_supply(e: &Env) -> u32;
    fn get_owner_token_id(e: &Env, owner: Address, index: u32) -> u32;
    // ...
}

// Consecutive requires a contract type that follows the consecutive accounting model
trait NonFungibleConsecutive: NonFungibleToken<ContractType: ConsecutiveContractType> {}
```

`EnumerableContractType` and `ConsecutiveContractType` are marker traits implemented by `Enumerable` and `Consecutive` and by the curated combinations that include them (`EnumerableVotes`, `ConsecutiveVotes`).

#### Mutual exclusivity enforcement

This design makes it **impossible** to implement conflicting extensions:

```rust
// ✅ This works - using Enumerable
impl NonFungibleToken for MyContract {
    type ContractType = Compose<(Enumerable,)>;
    // ... implementations
}
impl NonFungibleEnumerable for MyContract {
    // ... enumerable methods
}

// ❌ This CANNOT compile - Consecutive requires a consecutive ContractType
// impl NonFungibleConsecutive for MyContract {}
//      ^^^ error[E0277]: the trait bound `Enumerable: ConsecutiveContractType` is not satisfied

// ❌ Neither can listing both in `Compose`
// type ContractType = Compose<(Enumerable, Consecutive)>;
//      ^^^ error[E0277]: `Enumerable` cannot be combined with `Consecutive` in a `Compose` list
```

#### Override mechanism through `ContractOverrides`

> **Note:** `ContractOverrides` (and its siblings such as `BurnableOverrides`)
> are internal plumbing of the library. Contract
> authors do not need to implement, name, or import them. A `ContractType` is
> selected on the token trait, the method bodies can be left empty, and the
> `#[contractimpl(contracttrait)]` macro routes each call to the right behavior.
> The mechanism below is described only to explain what happens under the hood.

The `ContractOverrides` trait provides the actual implementations that vary by contract type:

```rust
trait ContractOverrides {
    fn transfer(e: &Env, from: &Address, to: &Address, token_id: u32) {
        // Default implementation (used by Base)
        Base::transfer(e, from, to, token_id);
    }
    // ... other overridable methods
}

// Base uses default implementations
impl ContractOverrides for Base {}

// Enumerable overrides specific methods
impl ContractOverrides for Enumerable {
    fn transfer(e: &Env, from: &Address, to: &Address, token_id: u32) {
        // Custom enumerable transfer logic
        Enumerable::transfer(e, from, to, token_id);
    }
}

// Consecutive overrides different methods
impl ContractOverrides for Consecutive {
    fn owner_of(e: &Env, token_id: u32) -> Address {
        // Custom consecutive ownership lookup
        Consecutive::owner_of(e, token_id)
    }
}
```

#### Minting through the contract type

Minting is not part of the `FungibleToken` and `NonFungibleToken` traits, because no single
`mint` signature fits every contract type. The contract type decides what the underlying primitive
does: `TotalSupply` also increases the supply counter, `Capped` also checks the
cap, `FungibleVotes` also moves voting units, `Enumerable` also records the token
in its enumeration lists, and so on.

The contract's own mint function reaches that primitive through the contract
type:

```rust
#[only_owner]
pub fn mint(e: &Env, to: Address, amount: i128) {
    <Self as FungibleToken>::ContractType::mint(e, &to, amount);
}
```

In the contract, `Self::ContractType` is the concrete type `Compose` resolved
to (e.g. `CappedAllowList`), so this call is that type's own `mint`. Nothing
has to be imported for it. Calling a specific primitive such as `Base::mint`
instead would compile and skip the bookkeeping of the selected contract type
(the supply counter, the cap, the voting units, the enumeration).

The mint primitives each contract type provides follow its storage model:

- fungible: `mint(to, amount)`, on every contract type except `Vault` and
  `CappedVault`, which have no free mint (their shares are only created
  against deposited assets);
- non-fungible, one owner stored per token (`Base`, `Enumerable`, and their
  votes variants): `mint(to) -> u32` mints the next id of the sequential
  counter; `mint_with_id(to, token_id)` is also provided for ids chosen by the
  caller;
- non-fungible, ownership stored per batch (`Consecutive` and its votes
  variant): `mint_range(to, amount) -> u32` mints `amount` consecutive ids.

The non-fungible primitives have distinct names on purpose: switching a
contract between the two storage models breaks the build at the mint call,
instead of silently turning "mint one token" into "mint a range". Internally,
the `MintOverrides` traits (`MintOverrides`, `MintWithIdOverrides` and
`MintRangeOverrides` on the non-fungible side) are
the checked promise that each contract type has these primitives with these
exact signatures, and the path for library code that is generic over the
contract type. Like `ContractOverrides`, contract authors never name them.

#### Benefits of this approach

1. **Compile-Time Safety**: Incompatible extensions cannot be combined
2. **Zero Runtime Overhead**: All dispatch is resolved at compile time
3. **Intuitive API**: Developers don't need to specify generics or complex types
4. **Automatic Behavior Override**: Methods automatically use the correct implementation based on contract type
5. **Modular Design**: Extensions can be developed and maintained independently

This pattern represents a novel solution to the challenge of providing both type safety and developer ergonomics in a trait-based extension system, avoiding the need for runtime checks or complex generic constraints.

### Dual-layer architecture

The library provides two levels of abstraction:

#### High-level functions

- Include all necessary checks, verifications, and authorizations
- Handle state-changing logic and event emissions automatically
- Provide secure defaults and comprehensive error handling
- Ideal for standard use cases and rapid development

#### Low-level functions

- Offer granular control for custom workflows
- Require manual handling of verifications and authorizations
- Enable composition of complex business logic
- Suitable for advanced use cases requiring customization

The split gives a choice between convenience and customization. The rule each half has to follow — which one requires authorization and which one emits events — is in [`GUIDELINES.md`](GUIDELINES.md#authorization).

### Modular extension system

The architecture supports optional extensions that can be mixed and matched. Below is the list of the extensions for the Fungible Token:

- **Burnable**: Token destruction capabilities
- **TotalSupply**: Total supply tracking
- **Capped**: Maximum supply limits
- **Allowlist**: Whitelist-based access control
- **Blocklist**: Blacklist-based access control
- **Votes**: Voting power tracking for governance
- **Vault**: Asset deposit/withdrawal with share tokenization

The non-fungible token has its own set: **Burnable**, **Enumerable**, **Consecutive**, **Royalties** and **Votes**.

### Two-step transfers of privileged roles

Transferring the contract owner (`ownable`) or the top-level admin (`access_control`) is a critical action, so it is always a two-step process: the current holder initiates the transfer by naming the recipient and a `live_until_ledger` deadline, and the recipient must explicitly accept it. Until then the current holder retains full control and can override the pending transfer, or cancel it with a `live_until_ledger` of `0`. The handshake ensures that the recipient is aware of, and willing to assume, the responsibility, and it prevents an accidental transfer to a wrong address and the loss of control that would follow. Unlike OpenZeppelin's Solidity library, where these transfers can be immediate, both are two-step here.

Both modules delegate to `stellar_access::role_transfer`, which keeps the pending holder in `temporary` storage. The deadline is stored explicitly next to the pending address and checked on every acceptance, regardless of the entry's TTL, so it is enforced even when the temporary entry is kept alive longer by the network minimum TTL or by a permissionless `extend_ttl` call. The rule for new modules is in [`GUIDELINES.md`](GUIDELINES.md#authorization).

## Contract implementation patterns

### Base implementation pattern

```rust
#[contract]
pub struct MyToken;

#[contractimpl(contracttrait)]
impl FungibleToken for MyToken {
    // `Compose` determines the base type of the token; the extension traits
    // the contract implements decide which entry points it exposes. The rule
    // for the list follows from that: an entry has to be listed when it
    // changes the base type, and may be listed or left out otherwise.
    // *Overriding* extensions change the base behavior and compete for the
    // single `ContractType` slot, so `Compose` must resolve them; *additive*
    // ones (e.g. `Burnable`) change nothing and override nothing, so listing
    // them is optional: the entry is ignored by the resolution, and the
    // extension is enabled by implementing its trait, listed or not. The
    // same holds for `TotalSupply` next to a contract type that already
    // tracks the supply (`RWA`, `Vault`, `Capped`), while next to `AllowList`
    // or `BlockList` it changes the type and has to be listed. Accepting the
    // optional entries unifies the developer experience: developers can list
    // every extension they use and never have to figure out which ones
    // change the type.
    type ContractType = Compose<(Base,)>;
    // The macro fills in every method body, no manual overrides needed.
    // Alternatively, custom overrides can be provided here (optional)
}
```

### Extension composition pattern

```rust
#[contractimpl(contracttrait)]
impl FungibleBurnable for MyToken {
    // Empty body: burn / burn_from are provided by the macro.
}
```

A trait with required methods is composed the same way, with those methods written out. `Pausable` is the example: `pause` and `unpause` have no default body, because the contract decides who may call them (see `examples/fungible-pausable/src/contract.rs`).

### Macros as helpers

The library provides macros to improve clarity of the code by annotating the function instead of having the business logic inside the function as a regular code to improve the DevX (i.e. `#[only_owner]`, `#[when_not_paused]`)

#### Principles for introducing new macros

- The reduction in boilerplate must justify the added complexity of a new domain-specific language (DSL).
- Macros should be intuitive: developers should be able to adopt them with minimal reference to documentation; a couple of clear examples should suffice.
- Whenever possible, the logic abstracted by the macro should remain transparent and debuggable, for example by using cargo expand to inspect the generated code. To elaborate more on this: the newly introduced macro should preferably not work directly with other heavy proc macros, since the expanded code will be intertwined with the expanded code of the other macros, and will be much harder to inspect and debug.

Which macro to pick for a given function is specified in [`GUIDELINES.md`](GUIDELINES.md#macros).

## State and storage model

### Storage key design

The library uses a structured approach to storage keys:

```rust
#[contracttype]
pub enum FungibleStorageKey {
    Meta,
    Balance(Address),
    Allowance(AllowanceKey),
}
```

### TTL management

This library renews the TTL of the `persistent` entries its modules own, so that state in use does not expire. The TTL of `instance` storage is left to the contract developer for flexibility: contracts usually manage it themselves, so a library module that extended it on its own would be redundant in most cases.

Which storage tier a piece of state belongs to, the patterns a module follows to extend the TTL of the entries it owns, and what the library offers for the `instance` TTL are specified in [`GUIDELINES.md`](GUIDELINES.md#storage-and-ttl).

## Asset handling

Fungible balances live in `persistent` storage, one entry per holder, and every movement goes through one function of the contract type, `Base::update`, which rejects negative amounts, insufficient balances and overflows. Who may move value is decided one layer up: `transfer` requires the authorization of `from`, and `transfer_from` requires that of the spender and consumes an allowance. The primitives that create or destroy value without an authorization check, such as `Base::mint`, are left for the contract to guard (see [Dual-layer architecture](#dual-layer-architecture)). The total supply is tracked only by the contract types that need it (`TotalSupply`, `Capped`, `RWA` and `Vault`).

These modules hold or gate assets on behalf of others:

- **Vault** (`stellar_tokens::vault`): the vault contract itself holds the underlying assets, and `total_assets` is its balance of the underlying token. The four entry points (`deposit`, `mint`, `withdraw` and `redeem`) require the authorization of the `operator`. A deposit pulls the assets from `from`, through an allowance on the underlying token when the operator is another address. A withdrawal burns the owner's shares, spending the operator's share allowance when the operator is not the owner, and pays the assets out of the contract. The `Vault::*_internal` functions skip the authorization, for contracts that add their own. Conversions round in favour of the vault: `deposit` and `redeem` round down what the user receives, `mint` and `withdraw` round up what the user pays. A configurable decimals offset (virtual shares and assets, at most 10) makes share-price inflation attacks more expensive; the module documentation states what it does not prevent.
- **Vesting** (`stellar_finance::vesting`): the vesting contract holds the SEP-41 tokens and moves them only in `release`. The `VestingWallet::release` entry point needs no authorization, because it pays the releasable amount to the current owner only; the storage function `vesting::release` underneath trusts the recipient and the amount it is given, so a contract that overrides the default must enforce the schedule and choose the receiver itself. The released amount is recorded before the token transfer, so a failed transfer reverts the whole invocation.
- **RWA** (`stellar_tokens::rwa`): `transfer`, `transfer_from` and `batch_transfer` are validated before balances change: the contract is not paused, neither address is frozen, the sender has enough unfrozen tokens, and the identity verifier accepts the recipient and, where required, the sender. `forced_transfer` and `recover_balance` are privileged: they verify the recipient only, ignore the pause and the freezes, and unfreeze tokens as needed. Every transfer that moves tokens is reported to the compliance contract with its kind (`Standard`, `Delegated`, `Forced` or `Recovery`), and the compliance modules enforce their own rules through their hooks. A recovery of a wallet with no balance moves nothing: it carries an address freeze over to the new wallet and calls no hook.
- **Confidential token** (`stellar_confidential`): the contract holds the underlying SEP-41 tokens between `deposit` and `withdraw`. A deposit credits the confidential balance with the amount it asked the token to transfer, without measuring what arrived, so the underlying token must transfer exact amounts (no fee on transfer, no rebasing). A withdrawal pays out only after the proof is verified and the spendable balance is updated.
- **Fee abstraction** (`stellar_fee_abstraction`): with the `Eager` approval the forwarder pulls the maximum fee from the user, pays the fee to the recipient and refunds the remainder in the same call; with `Lazy` the fee goes from the user straight to the recipient. Anything left on the forwarder leaves through `sweep_token`, which the contract must guard.

## Error codes

A failed invocation reports `Error(Contract, #N)`, and the code alone does not say which contract in the call tree raised it. Every `#[contracterror]` code in `packages/` is therefore unique across the workspace, and each package owns a disjoint range:

| Range     | Owner                              |
| :-------- | :--------------------------------- |
| 100–999   | `stellar-tokens`                   |
| 1000–1999 | `stellar-contract-utils`           |
| 2000–2999 | `stellar-access`                   |
| 3000–3299 | `stellar-accounts`                 |
| 3300–3699 | `stellar-confidential`             |
| 3900–3999 | Third-party smart-account policies |
| 4000–4999 | `stellar-governance`               |
| 5000–5999 | `stellar-fee-abstraction`          |
| 6000–6999 | `stellar-zk-email`                 |
| 7000–7999 | `stellar-finance`                  |

The library never allocates codes in 3900–3999; that block is reserved for smart-account policies built outside this repository. Codes below 100 are left to contract-specific errors, as in `examples/`.

Within its package's range, each enum owns a block:

| Block     | Enum                         | Module                                                                  |
| :-------- | :--------------------------- | :---------------------------------------------------------------------- |
| 100–199   | `FungibleTokenError`         | `stellar_tokens::fungible`                                              |
| 200–299   | `NonFungibleTokenError`      | `stellar_tokens::non_fungible`                                          |
| 300–319   | `RWAError`                   | `stellar_tokens::rwa`                                                   |
| 320–329   | `IRSError`                   | `stellar_tokens::rwa::identity_verification::identity_registry_storage` |
| 330–339   | `TokenBinderError`           | `stellar_tokens::rwa::utils::token_binder`                              |
| 340–349   | `ClaimsError`                | `stellar_tokens::rwa::identity_verification::identity_claims`           |
| 350–359   | `ClaimIssuerError`           | `stellar_tokens::rwa::identity_verification::claim_issuer`              |
| 360–369   | `ComplianceError`            | `stellar_tokens::rwa::compliance`                                       |
| 370–379   | `ClaimTopicsAndIssuersError` | `stellar_tokens::rwa::identity_verification::claim_topics_and_issuers`  |
| 380–382   | `DocumentError`              | `stellar_tokens::rwa::extensions::doc_manager`                          |
| 383–399   | `ComplianceModuleError`      | `stellar_tokens::rwa::compliance::modules`                              |
| 400–499   | `VaultTokenError`            | `stellar_tokens::vault`                                                 |
| 1000–1099 | `PausableError`              | `stellar_contract_utils::pausable`                                      |
| 1300–1399 | `MerkleDistributorError`     | `stellar_contract_utils::merkle_distributor`                            |
| 1400–1499 | `CryptoError`                | `stellar_contract_utils::crypto::error`                                 |
| 1500–1599 | `SorobanFixedPointError`     | `stellar_contract_utils::math`                                          |
| 2000–2099 | `AccessControlError`         | `stellar_access::access_control`                                        |
| 2100–2199 | `OwnableError`               | `stellar_access::ownable`                                               |
| 2200–2299 | `RoleTransferError`          | `stellar_access::role_transfer`                                         |
| 3000–3099 | `SmartAccountError`          | `stellar_accounts::smart_account`                                       |
| 3110–3119 | `WebAuthnError`              | `stellar_accounts::verifiers::webauthn`                                 |
| 3200–3209 | `SimpleThresholdError`       | `stellar_accounts::policies::simple_threshold`                          |
| 3210–3219 | `WeightedThresholdError`     | `stellar_accounts::policies::weighted_threshold`                        |
| 3220–3229 | `SpendingLimitError`         | `stellar_accounts::policies::spending_limit`                            |
| 3230–3239 | `SocialRecoveryError`        | `stellar_accounts::policies::social_recovery`                           |
| 3240–3249 | `RecipientGuardError`        | `stellar_accounts::policies::recipient_guard`                           |
| 3300–3399 | `AuditorError`               | `stellar_confidential::auditor`                                         |
| 3400–3499 | `VerifierError`              | `stellar_confidential::verifier`                                        |
| 3500–3599 | `ConfidentialTokenError`     | `stellar_confidential`                                                  |
| 3600–3699 | `ComplianceError`            | `stellar_confidential::compliance`                                      |
| 4000–4099 | `TimelockError`              | `stellar_governance::timelock`                                          |
| 4100–4199 | `VotesError`                 | `stellar_governance::votes`                                             |
| 4200–4299 | `GovernorError`              | `stellar_governance::governor`                                          |
| 5000–5099 | `FeeAbstractionError`        | `stellar_fee_abstraction`                                               |
| 6000–6099 | `DKIMRegistryError`          | `stellar_zk_email::dkim_registry`                                       |
| 7000–7099 | `VestingError`               | `stellar_finance::vesting`                                              |

A new variant takes the next free code in its enum's block, and a new enum takes the next free block in its package's range. The code of a removed variant is retired and never reused (`SpendingLimitError` skips `3224`). An enum whose block is full continues in the next free block of its package's range, and that block is added to the enum's row above. `.github/scripts/check_error_codes.py` runs in CI and fails when two enums share a code.

## Standards compatibility

### SEP-41 compliance

The library ensures full compatibility with SEP-41 (Stellar Enhancement Proposal 41) for fungible tokens:

- Standard interface implementation
- Required function signatures
- Event emission standards
- Error handling conventions

### Cross-ecosystem compatibility

Designed to mirror familiar standards:

- **ERC-20 Similarity**: Familiar interface for Ethereum developers
- **Stellar Asset Contract Compatibility**: Seamless integration with existing Stellar infrastructure

### NFT standard compatibility

The non-fungible token implementation is designed to be compatible with existing NFT standards while leveraging Stellar's unique capabilities:

- **ERC-721 Similarity**: Provides familiar interfaces and patterns for Ethereum developers working with NFTs
  - Core ownership and transfer functionality
  - Approval mechanisms (single token and operator approvals)
  - Metadata handling
  - Standard events (Transfer, Approval, ApprovalForAll)

- **SEP Extensions**: Incorporates Stellar-specific enhancements for NFT functionality
  - Optimized for Stellar's execution environment
  - Compatible with the broader Stellar ecosystem
  - Designed for cross-chain interoperability

## Performance considerations

- **Read operations are free in Stellar**: this means when designing the contract, the main goal is to minimize the write operations. We can be generous with read operations.
- **Computation is generally cheap in Stellar**: having clean code, that is maintainable, readable, and optimized for the developer experience is a higher priority than squeezing every last bit of performance out of the contract. Optimization whenever possible, is still our goal, but not at the cost of developer experience. A good balance can be seen in `enumerable` and `consecutive` extensions designs. These extensions have taken costs into consideration, have optimal code that minimizes the gas usage, yet provides clean and maintainable code that is easy to understand and debug.

The coding rules that follow from this cost model are in [`GUIDELINES.md`](GUIDELINES.md#cost-model-and-style).

## Upgrade and versioning

`stellar_contract_utils::upgradeable` is a deliberately lightweight upgrade framework. Its `Upgradeable` trait exposes a single `upgrade` entry point and generates `UpgradeableClient`, so that another contract (an upgrader helper, a governance contract, a multisig) can trigger the upgrade. An upgrade replaces the contract's executable code and preserves all existing storage; the new code takes effect only after the invocation has completed successfully.

What the module leaves to the contract developer:

- **Authorization.** The `upgrade` helper performs no authorization check; access control is the implementor's responsibility.
- **Validation of the new code.** The module does not check that the new contract has no constructor (it would not be invoked), that it still contains an upgrade mechanism, or that its storage layout is consistent with the stored data.
- **Storage migration.** Migration is deliberately not standardized into a trait: it rarely has a single entry point, a fixed signature would force all migration arguments into one `#[contracttype]` struct, and lazy migration has no discrete migration call at all. The module documentation describes three patterns instead — eager migration of bounded data (guarded by `get_schema_version` / `set_schema_version`), lazy per-entry migration of unbounded data, and a versioned enum wrapper planned from the start. A migration runs in a separate transaction after the upgrade completes, or atomically through an upgrader contract that calls `upgrade` and then `migrate`. `examples/upgradeable/` implements the eager and the lazy pattern.

All library crates share one version, set in the workspace `Cargo.toml`. The package READMEs recommend pinning an exact version (`=x.y.z`), because the library is in active development. The release process is described in [`RELEASING.md`](RELEASING.md).

## Testing architecture

- **Unit tests**: individual function testing. Each module carries its tests next to its sources (`test.rs`, or a `test/` directory for the larger modules and for the smart-account policies) and runs them against the Soroban test environment.
- **Integration tests**: cross-module interaction testing. The example crates test complete contracts through their generated clients; the multi-crate examples exercise cross-contract flows, e.g. `examples/upgradeable/upgrader` upgrades and migrates prebuilt WASM contracts.
- **Property-based testing**: invariant verification with `proptest`, used for the `crypto` and `math` modules of `stellar-contract-utils`.
- **Resource limits**: `stellar-test-utils` lets tests assert that library-produced events and return values stay within a share of the Mainnet limits.
- **Circuits**: the Noir workspace has its own tests, constraint baseline and pinned verification keys (see [Noir circuits](#noir-circuits)).

The testing conventions are in [`GUIDELINES.md`](GUIDELINES.md#testing). The commands are in [`CONTRIBUTING.md`](CONTRIBUTING.md#a-typical-workflow), and the coverage gate is in its [code quality standards](CONTRIBUTING.md#code-quality-standards).

## Noir circuits

Packages that require zero-knowledge proofs (currently `confidential/`) ship Noir circuits alongside the Soroban contract. Noir is compiled by `nargo`, not `cargo`, and its packages are described by `Nargo.toml`, so the Noir tree forms its own workspace independent of the Cargo workspace — nothing in `Cargo.toml` references it and nothing inside the Noir tree references `Cargo.toml`.

### Noir package model

This workspace uses two Noir package types, declared by `type =` in each `Nargo.toml`:

- **`lib`** — exports items, has no entry point. Equivalent to a Rust `[lib]`.
- **`bin`** — defines one circuit via `fn main(...)`. The parameters tagged `pub` are the circuit's public inputs; everything else is a private witness. `nargo compile` emits ACIR for that circuit; `nargo info` reports its constraint cost; `nargo execute` produces its witness. Proofs are generated and verified with Barretenberg (`bb prove` / `bb verify`); the flags the on-chain verifier requires are in `packages/confidential/circuits/vks/README.md`.

### Layout

Noir artifacts for a package live under `packages/<package>/circuits/`:

```text
packages/<package>/circuits/
├── Nargo.toml               # Nargo workspace manifest
├── constraints.baseline     # normalized `nargo info` output
├── lib/                     # Shared primitives (type = "lib", no `main`)
│   ├── src/lib.nr
│   └── testdata/*.json      # cross-language test vectors
├── gadgets/<primitive>/     # one tiny `bin` crate per primitive
│   └── src/main.nr          # measurement-only: wraps one lib call
├── <operation>/             # full circuits, one per proof type
│   └── src/main.nr          # (e.g. register / withdraw / transfer)
├── scripts/                 # VK extraction and CI checks
└── vks/                     # pinned verification keys
```

The `main.nr` files in `gadgets/` and `<operation>/` are both Noir circuit entry points, but they serve very different purposes:

- **Gadget `main`s** are measurement-only. Each one wraps a single lib primitive in the smallest circuit that exercises it, so `nargo info` can report per-primitive constraint costs. A Noir `bin` package has exactly one `fn main`, and `nargo info` only measures `main`. Per-primitive constraint counts therefore require one `bin` package per primitive. The alternative (one gadget that calls every primitive in sequence) collapses everything into a single combined number and loses the per-primitive breakdown the constraint baseline depends on.
- **Operation `main`s** *are* the production circuits — one per proof type (in `confidential/`: register, withdraw, transfer, set_spender, spender_transfer, clawback, recover). They consume on-chain state as public inputs and enforce the constraint set that the wrapper contract relies on.

Build output (`target/`) and `Prover.toml` are gitignored. Three kinds of generated file are committed: `constraints.baseline`, `vks/*.vk.json` and `vks/*.vk.bin`. CI regenerates them and fails when they differ from the committed ones. The cross-language test vectors in `lib/testdata/*.json` are committed too, but maintained by hand, in step with the expected values in the tests that guard them; `packages/confidential/circuits/lib/testdata/README.md` describes how.

The `nargo` commands and the rules for changing circuits are in [`packages/confidential/GUIDELINES.md`](packages/confidential/GUIDELINES.md#noir-circuits).

## Constraints and non-goals

- **Target**: contracts are compiled to WASM for the `wasm32v1-none` target.
- **Optimization**: release builds are optimized for size (`opt-level = "z"`, LTO, a single codegen unit, `panic = "abort"`), with overflow checks enabled.
- **No-std environment**: library crates are `#![no_std]`, for a minimal runtime footprint. `stellar-macros` is the exception: it is a procedural-macro crate that runs at compile time.
- **`instance` TTL is not managed by the library** (see [TTL management](#ttl-management)).
- **Minting is not part of the `FungibleToken` and `NonFungibleToken` traits** (see [Minting through the contract type](#minting-through-the-contract-type)).
- **Upgrades are not validated and migration is not standardized** (see [Upgrade and versioning](#upgrade-and-versioning)).
- **No 1-to-1 mapping with other OpenZeppelin libraries.** The library follows the conventions and patterns of the other OpenZeppelin libraries where it can, but differences in the Stellar/Soroban architecture and capabilities mean that some features and implementations differ from their counterparts in other ecosystems.
