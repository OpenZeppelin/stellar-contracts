# Stellar Tokens

Fungible and NonFungible Tokens for the Stellar contracts.

This crate is part of the [OpenZeppelin Stellar Contracts](https://github.com/OpenZeppelin/stellar-contracts) library, which is published as separate crates on [crates.io](https://crates.io):

- [stellar-access](https://crates.io/crates/stellar-access): Role-based access controls and ownable
- [stellar-accounts](https://crates.io/crates/stellar-accounts): Smart accounts with custom authentication and authorization
- [stellar-confidential](https://crates.io/crates/stellar-confidential): Confidential token with encrypted balances and zero-knowledge proofs
- [stellar-contract-utils](https://crates.io/crates/stellar-contract-utils): Utilities for contracts (pausable, upgradeable, cryptography, etc.)
- [stellar-fee-abstraction](https://crates.io/crates/stellar-fee-abstraction): Fee abstraction utilities
- [stellar-finance](https://crates.io/crates/stellar-finance): Finance utilities (vesting)
- [stellar-governance](https://crates.io/crates/stellar-governance): Governance utilities (governor, votes, timelock)
- [stellar-macros](https://crates.io/crates/stellar-macros): Proc macros (`#[only_owner]`, `#[when_not_paused]`, etc.)
- **[stellar-tokens](https://crates.io/crates/stellar-tokens)**: Token types (fungible, non-fungible, real-world assets, vaults)

Refer to the [OpenZeppelin for Stellar Contracts](https://docs.openzeppelin.com/stellar-contracts) page for additional information.

## Modules

### Fungible

The `fungible` module provides functionalities for fungible tokens: balance management, transfer operations and allowance delegation. Total supply tracking is available as an opt-in extension.

#### Usage Examples

```rust
use soroban_sdk::{contract, contractimpl, Address, Env, String};
use stellar_tokens::fungible::{burnable::FungibleBurnable, Base, Compose, FungibleToken};
use stellar_access::ownable::{self as ownable, Ownable};
use stellar_macros::{only_owner};

#[contract]
pub struct MyContract;

#[contractimpl]
impl MyContract {
    // deploy this contract with the Stellar CLI:
    //
    // stellar contract deploy \
    // --wasm path/to/file.wasm \
    // -- \
    // --name "My Token" \
    // --symbol MTK \
    // --initial_owner <initial_owner_address>
    pub fn __constructor(e: &Env, name: String, symbol: String, initial_owner: Address) {
        // Set token metadata
        Base::set_metadata(
            e,
            8, // 8 decimals
            name,
            symbol,
        );

        // Set the contract owner
        ownable::set_owner(e, &initial_owner);
    }

    #[only_owner]
    pub fn mint_tokens(e: &Env, to: Address, amount: i128) {
        // Mint tokens to the recipient, through the selected contract type
        <Self as FungibleToken>::ContractType::mint(e, &to, amount);
    }
}

#[contractimpl(contracttrait)]
impl FungibleToken for MyContract {
    type ContractType = Compose<(Base,)>;
}

#[contractimpl(contracttrait)]
impl FungibleBurnable for MyContract {}
```

Notice the empty trait bodies. Only a `ContractType` has to be picked with
`Compose` (here `Base`, but it could be `AllowList`, `BlockList`, `RWA`, ...)
and the
`#[contractimpl(contracttrait)]` macro fills in every method, routing it to the
behavior that matches that `ContractType`. The override machinery that makes
this work (`ContractOverrides`, `BurnableOverrides`) operates in the
background. There is no need to implement or import it.

#### Extensions

- **Burnable**: Allow token holders to destroy their tokens
- **TotalSupply**: Track and expose the total supply (opt-in). For `RWA`, `Vault` and `Capped`, listing the `TotalSupply` type in the `Compose<(...)>` list is optional, but the contract has to implement the `FungibleTotalSupply` trait. Tokens upgraded from v0.7.x or earlier have to migrate the stored supply with `migrate_total_supply` in the same transaction as the upgrade (see `examples/upgradeable/v2` and `examples/upgradeable/upgrader`)
- **Capped**: Set maximum supply limits (listing the `TotalSupply` type in the `Compose<(...)>` list is optional, but the contract has to implement the `FungibleTotalSupply` trait)
- **Allowlist**: Restrict transfers to approved addresses
- **Blocklist**: Prevent transfers from/to blocked addresses
- **Votes**: Track voting power for governance integration
- **Vault**: Enable deposit/withdrawal of underlying assets in exchange for vault shares

### Non-Fungible

The `non_fungible` module implements non-fungible token functionality:

- **Unique Token IDs**: Each token has a unique identifier
- **Ownership Tracking**: Track which account owns each token
- **Approval System**: Approve others to transfer specific tokens
- **Metadata Support**: Store name, symbol, and token URI

#### Usage Examples

```rust
use soroban_sdk::{contract, contractimpl, Address, Env, String};
use stellar_tokens::non_fungible::{
    burnable::NonFungibleBurnable,
    Base, Compose, NonFungibleToken,
};

#[contract]
pub struct MyNFTContract;

#[contractimpl]
impl MyNFTContract {
    // deploy this contract with the Stellar CLI:
    //
    // stellar contract deploy \
    // --wasm path/to/file.wasm \
    // -- \
    // --uri "www.mygame.com" \
    // --name "My Game Items Collection" \
    // --symbol MGMC
    pub fn __constructor(e: &Env, uri: String, name: String, symbol: String) {
        Base::set_metadata(e, uri, name, symbol);
    }

    pub fn award_item(e: &Env, to: Address) -> u32 {
        // access control might be needed
        <Self as NonFungibleToken>::ContractType::mint(e, &to)
    }
}

#[contractimpl(contracttrait)]
impl NonFungibleToken for MyNFTContract {
    type ContractType = Compose<(Base,)>;
}

#[contractimpl(contracttrait)]
impl NonFungibleBurnable for MyNFTContract {}
```

#### Extensions

- **Burnable**: Allow token holders to destroy their NFTs
- **Enumerable**: Enable iteration over all tokens and owner tokens
- **Consecutive**: Efficiently mint multiple tokens in batches
- **Royalties**: Support for creator royalties on secondary sales
- **Votes**: Track voting power for governance integration

### RWA

The `rwa` module implements Real World Asset tokens, based on the T-REX (ERC-3643) standard, together with the compliance and identity contracts they rely on. See [`examples/rwa/`](https://github.com/OpenZeppelin/stellar-contracts/tree/main/examples/rwa) for a complete contract suite.

#### Upgrading from v0.7.x

Compliance contracts and identity registries upgraded from v0.7.x have to migrate their linked tokens with `migrate_linked_tokens` in the same transaction as the upgrade. Otherwise transfers, mints and burns fail, and the identity registry silently skips its balance checks. Check the number of linked tokens **before** upgrading: a contract with more than 75 cannot be migrated until the excess tokens are moved to another compliance contract or identity registry. Unbinding them without moving them breaks them. A contract that was already upgraded to v0.8.0 and had its tokens bound again does not need `migrate_linked_tokens`, and calling it there fails: bind the missing tokens, if any, with `bind_tokens`. Custom compliance modules have to be registered on the `Transferred` and `Created` hooks: the `CanTransfer` and `CanCreate` hooks no longer exist, and a module registered only on them silently stops enforcing its rules. Tokens with more than 25 documents have to split their document buckets, which also applies when upgrading from v0.8.0. The "Upgrading from v0.7.x" section of the `rwa` module documentation lists all the steps.

## Design Philosophy

Both modules follow a **dual-layered approach**:

1. **High-Level Functions**: Include all necessary checks, verifications, authorizations, and event emissions. Perfect for standard use cases.

2. **Low-Level Functions**: Provide granular control for custom workflows. Require manual handling of verifications and authorizations.

This design allows developers to choose between convenience and customization based on their project requirements.

## Installation

Add this to your `Cargo.toml`:

```toml
[dependencies]
# We recommend pinning to a specific version, because rapid iterations are expected as the library is in an active development phase.
stellar-tokens = "=0.8.0"
# Add this if you want to use macros
stellar-macros = "=0.8.0"
```

## Examples

See the following examples in the repository:
- [`examples/fungible-pausable/`](https://github.com/OpenZeppelin/stellar-contracts/tree/main/examples/fungible-pausable) - Pausable fungible token
- [`examples/nft-sequential-minting/`](https://github.com/OpenZeppelin/stellar-contracts/tree/main/examples/nft-sequential-minting) - Basic non-fungible token
- [`examples/fungible-merkle-airdrop/`](https://github.com/OpenZeppelin/stellar-contracts/tree/main/examples/fungible-merkle-airdrop) - Airdrop with merkle proofs
- [`examples/rwa/`](https://github.com/OpenZeppelin/stellar-contracts/tree/main/examples/rwa) - A complete RWA contract suite, ready-made compliance modules, and a step-by-step deployment guide.

## License

This package is part of the Stellar Contracts library and follows the same licensing terms.
