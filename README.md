# OpenZeppelin Stellar Soroban Contracts

[![License](https://img.shields.io/github/license/OpenZeppelin/stellar-contracts)](LICENSE)
[![Lint and Test](https://github.com/OpenZeppelin/stellar-contracts/actions/workflows/generic.yml/badge.svg)](https://github.com/OpenZeppelin/stellar-contracts/actions/workflows/generic.yml)
[![Coverage Status](https://codecov.io/gh/OpenZeppelin/stellar-contracts/graph/badge.svg)](https://codecov.io/gh/OpenZeppelin/stellar-contracts)
[![GitHub Release](https://img.shields.io/github/v/tag/OpenZeppelin/stellar-contracts.svg?filter=v*&sort=semver&label=github)](https://github.com/OpenZeppelin/stellar-contracts/releases/latest)
[![crates.io](https://img.shields.io/crates/v/stellar-tokens.svg?label=crates.io)](https://crates.io/crates/stellar-tokens)
[![Docs](https://img.shields.io/badge/docs-%F0%9F%93%84-yellow)](https://docs.openzeppelin.com/stellar-contracts)
[![Ask DeepWiki](https://deepwiki.com/badge.svg)](https://deepwiki.com/OpenZeppelin/stellar-contracts)

> [!WARNING]
> This is experimental software and is provided on an "as is" and "as available" basis. We do not give any warranties and will not be liable for any losses incurred through any use of this code base.

**OpenZeppelin Stellar Soroban Contracts** is a collection of secure smart contract libraries written in Rust for the [Stellar](https://stellar.org) network. Our goal is to bring Web3 standards under the OpenZeppelin quality by providing a set of high-quality contracts that can be used to build decentralized applications on the Stellar network. The library follows the conventions of other OpenZeppelin libraries where it can, but it does not map 1-to-1 onto them (see [Constraints and non-goals](ARCHITECTURE.md#constraints-and-non-goals)).

## Usage

Stellar smart contracts are written in Rust leveraging the [Soroban SDK](https://crates.io/crates/soroban-sdk). Follow the setup guide in the [Stellar documentation](https://developers.stellar.org/docs/build/smart-contracts/getting-started/setup).

**Required versions**:

- Rust: the `stable` toolchain with the `wasm32v1-none` target (see [`rust-toolchain.toml`](rust-toolchain.toml)).
- `soroban-sdk`: [28.0.0](https://crates.io/crates/soroban-sdk/28.0.0), the version the library is built against (see [`Cargo.toml`](Cargo.toml)).
- Stellar CLI: [25.2.0](https://github.com/stellar/stellar-cli/releases/tag/v25.2.0) or later. Since `soroban-sdk` 28, contracts must be built with `stellar contract build`, which does the SDK's spec shaking; a plain `cargo build --target wasm32v1-none` fails.

### Published crates

This library is published as separate crates on [crates.io](https://crates.io):

- [stellar-access](https://crates.io/crates/stellar-access): Role-based access controls and ownable
- [stellar-accounts](https://crates.io/crates/stellar-accounts): Smart accounts with custom authentication and authorization
- [stellar-confidential](https://crates.io/crates/stellar-confidential): Confidential token with encrypted balances and zero-knowledge proofs
- [stellar-contract-utils](https://crates.io/crates/stellar-contract-utils): Utilities for contracts (pausable, upgradeable, cryptography, etc.)
- [stellar-fee-abstraction](https://crates.io/crates/stellar-fee-abstraction): Utilities for covering transaction fees with fungible tokens instead of XLM
- [stellar-governance](https://crates.io/crates/stellar-governance): Governance utilities (governor, votes, timelock)
- [stellar-macros](https://crates.io/crates/stellar-macros): Proc macros (`#[only_owner]`, `#[when_not_paused]`, etc.)
- [stellar-tokens](https://crates.io/crates/stellar-tokens): Token types (fungible, non-fungible, real-world assets, vaults)

Two more library crates under [`packages/`](packages) are not on crates.io yet:

- [`stellar-finance`](packages/finance) (vesting) was added after 0.8.0 and is published from
  the first release that includes it.
- [`stellar-zk-email`](packages/zk-email) (on-chain DKIM registry for zkEmail verification) is
  not published to crates.io; the publish workflow skips it.

Refer to the [OpenZeppelin for Stellar Contracts](https://docs.openzeppelin.com/stellar-contracts) page for additional information.

### Add the library to your project

Add the crates you need to your `Cargo.toml`. We recommend pinning to a specific version, because rapid iterations are expected as the library is in an active development phase.

```toml
[dependencies]
stellar-tokens = "=0.8.0"
stellar-access = "=0.8.0"
stellar-contract-utils = "=0.8.0"
stellar-governance = "=0.8.0"
stellar-accounts = "=0.8.0"
stellar-fee-abstraction = "=0.8.0"
stellar-confidential = "=0.8.0"
stellar-macros = "=0.8.0"
```

> [!WARNING]
> Install from tagged releases, never from the development branch — see
> [`RELEASING.md`](RELEASING.md).

### Example

A contract with a single owner, where only the owner can increment a counter. It uses the
`ownable` module from `stellar-access` and the `#[only_owner]` macro from `stellar-macros`, and
is taken from [`examples/ownable`](examples/ownable/src/contract.rs):

```rust
use soroban_sdk::{contract, contractimpl, contracttype, Address, Env};
use stellar_access::ownable::{set_owner, Ownable};
use stellar_macros::only_owner;

#[contracttype]
pub enum DataKey {
    Owner,
    Counter,
}

#[contract]
pub struct ExampleContract;

#[contractimpl]
impl ExampleContract {
    pub fn __constructor(e: &Env, owner: Address) {
        set_owner(e, &owner);
        e.storage().instance().set(&DataKey::Counter, &0);
    }

    #[only_owner]
    pub fn increment(e: &Env) -> i32 {
        let mut counter: i32 =
            e.storage().instance().get(&DataKey::Counter).expect("counter should be set");

        counter += 1;

        e.storage().instance().set(&DataKey::Counter, &counter);

        counter
    }
}

#[contractimpl(contracttrait)]
impl Ownable for ExampleContract {}
```

The [`examples/`](examples) directory has one directory of example contracts per feature.

### Deploy an example to testnet

These steps follow the [Stellar "Hello World" guide](https://developers.stellar.org/docs/build/smart-contracts/getting-started/hello-world); refer to it if you get stuck or want to dive deeper. Install the Stellar CLI first, following the [official installation guide](https://developers.stellar.org/docs/tools/cli/install-cli).

1. `git clone https://github.com/OpenZeppelin/stellar-contracts.git` (add `--branch` with a
   release tag to build the examples of that release)
2. `cd stellar-contracts/examples`
3. Pick an example contract. This guide uses `fungible-pausable`.
4. `cd fungible-pausable`
5. `stellar contract build`
6. The compiled contract is written to the workspace's `target/wasm32v1-none/release/` directory
   at the repository root; here it is `target/wasm32v1-none/release/fungible_pausable_example.wasm`.
7. Deploy it like any other contract, following the [Stellar documentation](https://developers.stellar.org/docs/build/smart-contracts/getting-started/deploy-to-testnet).

## Docs

High-level guides live on the [documentation website](https://docs.openzeppelin.com/stellar-contracts). Documentation is also available inline in the source code. You can generate it locally and open it in your default browser using:

```bash
cargo doc --no-deps --lib --open
```

**AI agents:** [`llms.txt`](llms.txt) is the discovery entry point for integrating this library into a downstream project — it points to the package catalogs, examples, generated API reference, and audits.

## Tooling

- [Contracts Wizard](https://wizard.openzeppelin.com/stellar) — interactive generator for starter contracts built on this library.
- [OpenZeppelin Skills](https://github.com/OpenZeppelin/openzeppelin-skills) — agent skills for developing with this library in AI coding tools.
- [OpenZeppelin MCP](https://github.com/OpenZeppelin/openzeppelin-mcp) — MCP server exposing OpenZeppelin contract generators to AI assistants.

## Security

Past audits can be found in [`audits/`](audits/README.md).

For security concerns, please refer to our [Security Policy](SECURITY.md).

Smart contracts are an evolving technology and carry a high level of technical risk and uncertainty. Although OpenZeppelin is well known for its security audits, using OpenZeppelin Stellar Soroban Contracts is not a substitute for a security audit.

## Contribute

We welcome contributions from the community!

If you are looking for a good place to start, find a good first issue [here](https://github.com/OpenZeppelin/stellar-contracts/issues?q=is%3Aissue%20state%3Aopen%20label%3A%22good%20first%20issue%22).

You can open an issue for a [bug report](https://github.com/OpenZeppelin/stellar-contracts/issues/new?template=bug_report.yml), [core implementation](https://github.com/OpenZeppelin/stellar-contracts/issues/new?template=core_implementation.yml), or [feature request](https://github.com/OpenZeppelin/stellar-contracts/issues/new?template=feature_request.yml).

You can find more details in our [Contributing](CONTRIBUTING.md) guide, and please read our [Code of Conduct](CODE_OF_CONDUCT.md).

## License

OpenZeppelin Stellar Soroban Contracts is released under the terms of the [MIT `LICENSE`](LICENSE) file.
