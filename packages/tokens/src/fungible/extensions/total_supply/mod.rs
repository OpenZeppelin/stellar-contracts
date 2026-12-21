//! # Total Supply Extension for Fungible Token.
//!
//! Tracking the total supply is not required by SEP-41 and is therefore not
//! part of the base [`crate::fungible::FungibleToken`] trait. Keeping a
//! global supply counter has a scalability cost: every mint and burn writes
//! the same storage entry, and a transaction writing an entry cannot execute
//! in parallel with transactions reading it. Tokens that do not need the
//! counter are better off without it, which is why supply tracking is
//! provided as this opt-in extension.
//!
//! The extension consists of two parts:
//!
//! - [`FungibleTotalSupply`]: exposes the `total_supply()` function on the
//!   contract.
//! - A supply-aware contract type, so that burns performed through
//!   [`crate::fungible::burnable::FungibleBurnable`] decrease the supply:
//!   [`TotalSupply`] for the vanilla behavior, or a combination resolved by
//!   [`crate::fungible::combinations::Compose`] (e.g. `Compose<(AllowList,
//!   TotalSupply)>`) to pair tracking with the allowlist policy, the blocklist
//!   policy, or both.
//!
//! Minting has to be routed through the contract type
//! (`Self::ContractType::mint`, resolving to [`TotalSupply::mint`] or to the
//! combined contract type's `mint`) instead of [`crate::fungible::Base::mint`]
//! for the supply to be increased.
//!
//! Usage:
//!
//! ```ignore
//! #[contractimpl]
//! impl MyToken {
//!     #[only_owner]
//!     pub fn mint(e: &Env, to: Address, amount: i128) {
//!         // outside a trait impl, `Self::ContractType` has to be spelled out
//!         <Self as FungibleToken>::ContractType::mint(e, &to, amount);
//!     }
//! }
//!
//! #[contractimpl(contracttrait)]
//! impl FungibleToken for MyToken {
//!     type ContractType = Compose<(TotalSupply,)>;
//! }
//!
//! #[contractimpl(contracttrait)]
//! impl FungibleTotalSupply for MyToken {}
//! ```
//!
//! The [`crate::rwa::RWA`], [`crate::vault::Vault`] and
//! [`crate::fungible::capped::Capped`] contract types track the supply as part
//! of their own accounting, so `TotalSupply` does not need to be listed next
//! to them (listing it is accepted and changes nothing).
//! [`crate::rwa::RWAToken`], [`crate::vault::FungibleVault`] and
//! [`crate::fungible::capped::FungibleCapped`] require [`FungibleTotalSupply`]
//! as well.
//! [`crate::fungible::votes::FungibleVotes`] tracks voting units, which are
//! not the token supply, so it does not back this extension.
//!
//! The supply is stored in its own `persistent` entry, ensuring that mints
//! and burns only conflict with each other and never with plain transfers.
//!
//! Up to `stellar-tokens` v0.7.x, the supply was tracked by
//! [`crate::fungible::Base`] in `instance` storage. A token upgraded in place
//! from such a version has to move it with [`migrate_total_supply`] in the
//! same transaction as the upgrade. Until the migration runs, the supply only
//! counts what was minted after the upgrade (`0` at first), and everything
//! built on it breaks:
//!
//! - burns panic once they exceed what was minted after the upgrade;
//! - a `Vault` leaves the pre-upgrade shares out of its share price, so a
//!   deposit receives far too few shares, and an existing shareholder can
//!   redeem against it and withdraw the deposited assets;
//! - a `Capped` token checks the cap against the post-upgrade supply only, and
//!   can end up above the cap once the migration adds the old supply.
//!
//! The `examples/upgradeable` `v1` / `v2` contracts show the full upgrade, and
//! `examples/upgradeable/upgrader` shows how to run it in one transaction.
//!
//! The same gap appears when a deployed token that never tracked the supply
//! (e.g. one on `Base`, `AllowList` or `FungibleVotes`) is upgraded to a
//! supply-tracking contract type (`TotalSupply`, a `TotalSupply`
//! combination, or `Capped`). Nothing records the balances that already
//! exist, so `total_supply()` reads `0` (or only what was minted after the
//! upgrade), burns panic with
//! [`crate::fungible::FungibleTokenError::MathOverflow`] once they exceed what
//! was minted after the upgrade, and a `Capped` token can mint past its cap.
//! Such an upgrade has to seed the counter with the circulating supply (e.g.
//! through [`increase_total_supply`]) in the same transaction.

pub mod storage;

#[cfg(test)]
mod test;

use soroban_sdk::{contracttrait, Env};
pub use storage::{
    decrease_total_supply, increase_total_supply, migrate_total_supply, mint, total_supply,
    TotalSupply, TotalSupplyStorageKey,
};

// The trait is defined alongside its siblings (`ContractOverrides`,
// `BurnableOverrides`) in the private `overrides` module; this re-export is
// its public path.
pub use crate::fungible::overrides::TotalSupplyOverrides;
use crate::fungible::FungibleToken;

/// Total Supply Trait for Fungible Token
///
/// The `FungibleTotalSupply` trait extends the `FungibleToken` trait to
/// expose the total amount of tokens in circulation.
///
/// Whether the supply is tracked is decided by the contract type selected on
/// the `FungibleToken` implementation. `Compose<(Base,)>` states that no
/// behavior is overridden, so the supply is not tracked and this trait cannot
/// be implemented. [`TotalSupply`] is the contract type that adds the supply
/// tracking: `Compose<(TotalSupply,)>` on its own, or listed together with
/// [`crate::fungible::allowlist::AllowList`] and
/// [`crate::fungible::blocklist::BlockList`] in any of their valid
/// combinations (refer to [`crate::fungible::combinations::Compose`]).
///
/// [`crate::rwa::RWA`], [`crate::vault::Vault`] and
/// [`crate::fungible::capped::Capped`] track the supply as part of their own
/// accounting, so they back this trait without `TotalSupply` in the list
/// (e.g. `Compose<(RWA,)>`). [`crate::rwa::RWAToken`],
/// [`crate::vault::FungibleVault`] and
/// [`crate::fungible::capped::FungibleCapped`] have it as a supertrait, so
/// implementing them without it does not compile.
///
/// [`crate::fungible::votes::FungibleVotes`] (alone or combined with the list
/// policies) tracks voting units rather than the token supply and does not
/// back this trait.
///
/// When `TotalSupply` is part of the contract type, minting has to be routed
/// through it (`Self::ContractType::mint`) so that the supply is increased;
/// burns through [`crate::fungible::burnable::FungibleBurnable`] decrease it
/// automatically.
#[contracttrait]
pub trait FungibleTotalSupply: FungibleToken<ContractType: TotalSupplyOverrides> {
    /// Returns the total amount of tokens in circulation.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    fn total_supply(e: &Env) -> i128 {
        Self::ContractType::total_supply(e)
    }
}
