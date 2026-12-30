//! # Real World Asset (RWA) Token Contract Module
//!
//! Implements utilities for handling Real World Asset tokens in a Soroban
//! contract. This module is based on the T-REX (Token for Regulated Exchanges)
//! standard, providing comprehensive functionality for compliant security
//! tokens.
//!
//! ## Design Overview
//!
//! RWA tokens are security tokens that represent real-world assets and must
//! comply with various regulations. This module provides:
//!
//! - **Identity Management**: Integration with identity registries for KYC/AML
//! - **Compliance Framework**: Modular compliance rules and validation
//! - **Transfer Controls**: Sophisticated transfer restrictions and validations
//! - **Token Lifecycle**: Minting, burning, freezing, and recovery mechanisms
//!
//! ## Key Features
//!
//! - **Regulatory Compliance**: Built-in support for compliance rules and
//!   identity verification
//! - **Freezing Mechanisms**: Address-level and partial token freezing
//!   capabilities
//! - **Recovery System**: Lost/old account recovery for verified investors
//! - **Pausable Operations**: Emergency pause functionality for the entire
//!   token
//! - **RBAC**: Role-based access control allows to define and set custom
//!   privileges for the administrative functions based on the needs of the
//!   token/project.
//!
//! ## Flexibility
//!
//! RWA Token contract is designed to be flexible and extensible, allowing
//! for easy integration with variety of identity registry and compliance
//! frameworks (i.e. Merkle-Tree or Zero-Knowledge based identity
//! registries, etc.). This flexibility is achieved by the architecture
//! and loose-coupling between the modules and the token contract.
//!
//! ## Architecture
//!
//! The main RWA contract denoted by [`RWAToken`] interface, is expecting two
//! modules to be available from external contracts:
//!
//! ### Compliance Module:
//! One hook per token operation, called after the operation's state changes
//! but within the same transaction. Compliance rejects an operation by
//! panicking from the hook, which reverts everything atomically. Each account
//! is passed as an [`compliance::AccountSnapshot`] capturing its pre-operation
//! `balance` and `frozen` amount, so a module never needs to call back into
//! the token (reentrancy is impossible in Soroban). The transfer hook also
//! receives a [`compliance::TransferKind`] identifying who moved the tokens
//! and under what authority, so privileged (forced/recovery) operations can be
//! exempted from policy while bookkeeping still applies.
//! - `fn transferred(e: &Env, from: AccountSnapshot, to: AccountSnapshot,
//!   amount: i128, kind: TransferKind, token: Address);`
//! - `fn created(e: &Env, to: AccountSnapshot, amount: i128, token: Address);`
//! - `fn destroyed(e: &Env, from: AccountSnapshot, amount: i128, token:
//!   Address);`
//!
//! ### Identity Verifier Module:
//! - `fn verify_identity(e: &Env, account: &Address);`
//!
//! Hence, the [`RWAToken`] interface also exposes the following functions to
//! set and get the necessary contracts:
//!
//! Compliance:
//! - `set_compliance(e: &Env, compliance: Address, operator: Address)`
//! - `compliance(e: &Env) -> Address`
//!
//! Identity Verifier:
//! - `set_identity_verifier(e: &Env, identity_verifier: Address, operator:
//!   Address)`
//! - `identity_verifier(e: &Env) -> Address`
//!
//! As long as these two modules and the mentioned functions are available to
//! the RWA Token contract, the [`RWAToken`] interface can be used to create a
//! compliant RWA token.
//!
//! The above mentioned functions are deliberately marked as implementation
//! details, to provide flexibility and allow for alternate approaches for
//! different business needs.
//!
//! The concrete implementation for these functions can be found in the modules
//! below. These modules act as the default implementations for the most common
//! needs.
//!
//! ## Upgrading from v0.7.x
//!
//! Some storage entries of the RWA contracts changed after `stellar-tokens`
//! v0.7.x. A contract upgraded in place keeps the old entries, which the
//! current version does not read.
//!
//! The tokens, their compliance contract and its modules have to be upgraded
//! together, in the same transaction when possible: the compliance hooks
//! changed, so calls between the old and the new versions fail. The identity
//! registry can be upgraded separately.
//!
//! Before the upgrade, while the old code is still running:
//!
//! 1. Finish the pending recoveries by calling `recover_balance` on every token
//!    where a recovered wallet still has a balance. The registry now blocks
//!    removing the new wallet, or recovering it to another one, until these
//!    balances have moved, but only for recoveries made after the upgrade: the
//!    `RecoveredFrom` entry it relies on did not exist in v0.7.x. Do this
//!    before the next step: a new registry does not know about past recoveries,
//!    so `recover_balance` fails for a token that was moved to it.
//! 2. Check `linked_tokens` on the compliance contract and on the identity
//!    registry. First compare the list of the registry with the tokens that
//!    actually use it, and bind the missing ones. v0.7.x never read this list,
//!    so a token that was not bound to its registry still worked. Now the
//!    registry checks only the balances of its linked tokens, so a wallet that
//!    still holds a missing token can be removed or recovered with no error.
//!    Then check the number of tokens in both lists. At most
//!    [`utils::token_binder::MAX_TOKENS`] tokens can be bound to one contract
//!    now, while v0.7.x allowed 10,000. A contract above the limit cannot be
//!    migrated until the excess tokens are moved to another contract of the
//!    same kind, which has the same limit:
//!    - Set up the other contract. A new identity registry needs the identities
//!      of all the holders of the moved tokens. Do not register recovered
//!      wallets there: only the old registry knows that they have to stay
//!      blocked.
//!    - A new compliance contract has no modules, so it enforces no rules.
//!      Deploy new modules for it, because a v0.7.x module works with a single
//!      compliance contract. Register them, and carry over their configuration
//!      and state.
//!    - If the identity registry changes, call `set_irs_address` for the token
//!      in every module that reads the registry.
//!    - Bind the token there, and point the token to it with `set_compliance`,
//!      or with `set_identity_verifier` to a verifier that uses the new
//!      registry.
//!    - Only then unbind the token from the old contract. A token that is
//!      unbound but still uses the old contracts is broken: the compliance
//!      contract rejects its transfers, mints and burns, and the identity
//!      registry leaves it out of its balance checks.
//! 3. Register the identities of the wallets that receive seized tokens, such
//!    as a treasury or a custody wallet. `forced_transfer` now verifies the
//!    identity of the recipient, which it did not do in v0.7.x, so a seizure to
//!    a wallet that is not verified fails. `mint` is stricter too: it now fails
//!    while the token is paused, or when the recipient is frozen.
//!
//! In the same transaction as the upgrade of each contract (see
//! `examples/upgradeable/upgrader`):
//!
//! 4. Call [`utils::token_binder::migrate_linked_tokens`] in both the
//!    compliance contract and the identity registry. Until then, their list of
//!    linked tokens is empty. The compliance contract rejects the calls of the
//!    token with [`compliance::ComplianceError::TokenNotBound`], so transfers,
//!    mints and burns fail. The identity registry **fails silently**: it finds
//!    no token to check, so a wallet that still has a balance can be removed.
//!    Every migrated token emits an event, and two long lists can exceed the
//!    event size limit of a transaction. Upgrade and migrate the identity
//!    registry in its own transaction in that case. Do not call it in a
//!    contract that was already upgraded to v0.8.0 and had its tokens bound
//!    again with `bind_tokens`: the old list is still stored, so the call fails
//!    and reverts the upgrade. If only some of the tokens were bound again,
//!    bind the missing ones with `bind_tokens` instead.
//! 5. Move the checks of custom compliance modules from `can_transfer` and
//!    `can_create` to `on_transfer` and `on_created`, which reject by
//!    panicking. Register the modules on
//!    [`compliance::ComplianceHook::Transferred`] and
//!    [`compliance::ComplianceHook::Created`] with `add_module_to`, unless they
//!    already are. This also **fails silently**: the `CanTransfer` and
//!    `CanCreate` hooks no longer exist, so a module registered only on them is
//!    never called, and what it used to reject goes through. Skip the moved
//!    checks, but not the bookkeeping, for [`compliance::TransferKind::Forced`]
//!    and [`compliance::TransferKind::Recovery`]. In v0.7.x, `forced_transfer`
//!    and `recover_balance` did not call `can_transfer`, but they do reach
//!    `on_transfer` now, so the checks could block a seizure or the recovery of
//!    a lost wallet.
//! 6. In custom compliance modules, call
//!    [`compliance::modules::storage::set_compliance_address`] for every token.
//!    v0.7.x stored one compliance address per module, and it is now stored per
//!    token. Until then, `get_compliance_address` fails with
//!    [`compliance::modules::ComplianceModuleError::ComplianceNotSet`].
//!
//! In the token contract:
//!
//! 7. Migrate the total supply in the same transaction as the upgrade, refer to
//!    [`crate::fungible::total_supply::migrate_total_supply`].
//! 8. If the token uses [`extensions::doc_manager`] and has more than
//!    [`extensions::doc_manager::BUCKET_SIZE`] documents, split the old buckets
//!    as described there: a bucket held 50 documents up to v0.8.0, and holds 25
//!    now. Keep the document functions unavailable until all buckets are split,
//!    which can take several transactions. Until then, reads return the wrong
//!    documents or fail, and writes corrupt the buckets.
//!
//! ## Batch Operations
//!
//! The operator-gated entry points have `batch_` siblings that apply the same
//! operation across a list of accounts in a single invocation, mirroring the
//! batch functions of the ERC-3643 standard. A batch is atomic: an item that
//! fails reverts the whole call, and every item emits the same event its
//! single-account counterpart would.
//!
//! Batch size is bounded by the per-transaction network limits rather than by
//! the library, which cannot know how many compliance modules are registered
//! or how far an identity check has to walk. Measured against the default
//! stack (two compliance modules, one required claim topic), the footprint
//! limit is reached at roughly 35 accounts for [`RWA::batch_mint`] and
//! [`RWA::batch_transfer`], and the event size limit at roughly 35 for
//! identity registration and 99 for the freezing functions. Every additional
//! required claim topic or compliance module lowers those numbers, so a
//! deployment is expected to measure against its own configuration. Current
//! limits are listed at <https://lab.stellar.org/network-limits>.
//!
//! ## Modules
//!
//! - **Identity Verification**: Claim issuers, claim topic registries, identity
//!   claims, identity registry storage, and the identity verifier contract
//! - **Compliance**: Core compliance contract and its pluggable compliance
//!   modules
//! - **Extensions**: Optional extensions providing additional functionality
//!   like document management

pub mod compliance;
pub mod extensions;
pub mod identity_verification;
pub mod storage;
pub mod utils;

pub use identity_verification as identity_verifier;
pub use identity_verification::{
    claim_issuer, claim_topics_and_issuers, identity_claims, identity_registry_storage,
    IdentityVerifier, IdentityVerifierClient,
};

#[cfg(test)]
mod test;

use soroban_sdk::{contracterror, contractevent, contracttrait, Address, Env, String, Vec};
use stellar_contract_utils::pausable::Pausable;
pub use storage::{CappedRWA, FromVerification, RWAContractType, RWAStorageKey, RWA};

use crate::fungible::{total_supply::FungibleTotalSupply, FungibleToken};

/// Real World Asset Token Trait
///
/// The `RWAToken` trait defines the core functionality for Real World Asset
/// tokens, implementing the T-REX standard for regulated securities. It
/// provides a comprehensive interface for managing compliant token transfers,
/// identity verification, compliance rules, and administrative controls.
///
/// This trait extends basic fungible token functionality with regulatory
/// features required for security tokens, including:
/// - Identity registry integration for KYC/AML compliance
/// - Modular compliance framework for transfer validation
/// - Freezing mechanisms for regulatory enforcement
/// - Recovery system for lost/old account scenarios
/// - Administrative controls for token management
///
/// The `RWA` contract type tracks the total supply (as mandated by T-REX
/// through the ERC-20 interface), and [`RWAToken`] requires
/// [`crate::fungible::total_supply::FungibleTotalSupply`] to be implemented
/// alongside it (an empty `impl` block is enough), so that the supply is
/// exposed by the contract. The contract type is selected with
/// `Compose<(RWA,)>`; listing `TotalSupply` next to it is accepted but changes
/// nothing, since `RWA` already tracks the supply.
///
/// For a maximum total supply, `Capped` is listed too:
/// `Compose<(RWA, Capped)>` resolves to [`CappedRWA`], whose
/// mints check the cap. The `mint` and `batch_mint` bodies then mint through
/// `Self::ContractType::mint` and `Self::ContractType::batch_mint`, which
/// reach [`RWA`] or [`CappedRWA`] depending on the list.
#[contracttrait]
pub trait RWAToken:
    Pausable + FungibleTotalSupply + FungibleToken<ContractType: RWAContractType>
{
    // ################## CORE TOKEN FUNCTIONS ##################

    /// Transfers tokens to several recipients in a single call, moving
    /// `amounts[i]` to `recipients[i]`. The batched form of
    /// [`FungibleToken::transfer`], authorized once by `from`.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `from` - The address of the sender.
    /// * `recipients` - The addresses of the receivers.
    /// * `amounts` - The number of tokens to transfer to each recipient.
    ///
    /// # Errors
    ///
    /// * refer to [`RWA::batch_transfer`] errors.
    ///
    /// # Events
    ///
    /// For each recipient:
    /// * topics - `["transfer", from: Address, to: Address]`
    /// * data - `[amount: i128]`
    ///
    /// # Notes
    ///
    /// The sender's identity is verified once for the whole batch instead of
    /// once per recipient, which is where the saving over repeated single
    /// transfers comes from. Refer to [`RWA::batch_transfer`] for the mechanics
    /// and the assumption that rests on, and to the batch operations section of
    /// the [module documentation](crate::rwa) for how to size a batch.
    fn batch_transfer(e: &Env, from: Address, recipients: Vec<Address>, amounts: Vec<i128>) {
        RWA::batch_transfer(e, &from, &recipients, &amounts);
    }

    /// Forces a transfer of tokens from `from` to `to`.
    /// This function can only be called by the operator with necessary
    /// privileges. RBAC checks are expected to be enforced on the
    /// `operator`.
    ///
    /// The `to` address must pass identity verification, but  `from` is not
    /// required to be verified, so this privileged action can still move
    /// tokens out of accounts whose identity is no longer valid
    /// (sanctioned, revoked, or compromised wallets).
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `from` - The address of the sender.
    /// * `to` - The address of the receiver.
    /// * `amount` - The number of tokens to transfer.
    /// * `operator` - The address of the operator.
    ///
    /// # Errors
    ///
    /// * [`RWAError::InsufficientBalance`] - When the sender has insufficient
    ///   balance.
    /// * [`crate::fungible::FungibleTokenError::LessThanZero`] - When the
    ///   amount is negative.
    /// * [`RWAError::IdentityVerificationFailed`] - When the identity of the
    ///   `to` address cannot be verified.
    ///
    /// # Events
    ///
    /// * topics - `["transfer", from: Address, to: Address]`
    /// * data - `[amount: i128]`
    ///
    /// Emitted before the transfer when `amount` exceeds the free (unfrozen)
    /// balance of `from`, for the part of the frozen tokens that is unfrozen:
    /// * topics - `["tokens_unfrozen", from: Address]`
    /// * data - `[amount: i128]`
    ///
    /// # Notes
    ///
    /// No default implementation is provided because this is a privileged
    /// operation that requires custom access control. Access control should be
    /// enforced on `operator` before calling [`RWA::forced_transfer`] for the
    /// implementation.
    fn forced_transfer(e: &Env, from: Address, to: Address, amount: i128, operator: Address);

    /// Forces a transfer for each `(from_list[i], to_list[i], amounts[i])`
    /// triple in a single call. The batched form of
    /// [`RWAToken::forced_transfer`], with the same privileges and the same
    /// exemption from `from` verification.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `from_list` - The addresses of the senders.
    /// * `to_list` - The addresses of the receivers.
    /// * `amounts` - The number of tokens to transfer for each pair.
    /// * `operator` - The address of the operator.
    ///
    /// # Errors
    ///
    /// * refer to [`RWA::batch_forced_transfer`] errors.
    ///
    /// # Events
    ///
    /// For each triple:
    /// * topics - `["transfer", from: Address, to: Address]`
    /// * data - `[amount: i128]`
    ///
    /// For each triple whose `amount` exceeds the free (unfrozen) balance of
    /// `from`, emitted before its transfer:
    /// * topics - `["tokens_unfrozen", from: Address]`
    /// * data - `[amount: i128]`
    ///
    /// # Notes
    ///
    /// No default implementation is provided because this is a privileged
    /// operation that requires custom access control. Access control should be
    /// enforced on `operator` before calling [`RWA::batch_forced_transfer`] for
    /// the implementation.
    ///
    /// Refer to the batch operations section of the
    /// [module documentation](crate::rwa) for how to size a batch.
    fn batch_forced_transfer(
        e: &Env,
        from_list: Vec<Address>,
        to_list: Vec<Address>,
        amounts: Vec<i128>,
        operator: Address,
    );

    /// Mints tokens to a wallet. Tokens can only be minted to verified
    /// addresses. This function can only be called by the operator with
    /// necessary privileges. RBAC checks are expected to be enforced on the
    /// `operator`.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `to` - Address to mint the tokens to.
    /// * `amount` - Amount of tokens to mint.
    /// * `operator` - The address of the operator.
    ///
    /// # Errors
    ///
    /// * [`RWAError::IdentityVerificationFailed`] - When the identity of the
    ///   recipient address cannot be verified.
    /// * [`RWAError::AddressFrozen`] - When the recipient address is frozen.
    /// * [`stellar_contract_utils::pausable::PausableError::EnforcedPause`] -
    ///   When the contract is paused.
    ///
    /// # Events
    ///
    /// * topics - `["mint", to: Address]`
    /// * data - `[amount: i128]`
    ///
    /// # Notes
    ///
    /// No default implementation is provided because this is a privileged
    /// operation that requires custom access control. Access control should be
    /// enforced on `operator` before calling `Self::ContractType::mint` for
    /// the implementation, which reaches [`RWA::mint`] (identity verification
    /// and compliance checks) or, when `Capped` is listed, [`CappedRWA::mint`]
    /// (the same, after checking the cap).
    fn mint(e: &Env, to: Address, amount: i128, operator: Address);

    /// Mints `amounts[i]` tokens to `to_list[i]` in a single call. The batched
    /// form of [`RWAToken::mint`], with the same privileges and the same
    /// identity and compliance checks per recipient.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `to_list` - The addresses to mint the tokens to.
    /// * `amounts` - The amount of tokens to mint to each address.
    /// * `operator` - The address of the operator.
    ///
    /// # Errors
    ///
    /// * refer to [`RWA::batch_mint`] errors.
    ///
    /// # Events
    ///
    /// For each address:
    /// * topics - `["mint", to: Address]`
    /// * data - `[amount: i128]`
    ///
    /// # Notes
    ///
    /// No default implementation is provided because this is a privileged
    /// operation that requires custom access control. Access control should be
    /// enforced on `operator` before calling `Self::ContractType::batch_mint`
    /// for the implementation, which reaches [`RWA::batch_mint`] or, when
    /// `Capped` is listed, [`CappedRWA::batch_mint`].
    ///
    /// Refer to the batch operations section of the
    /// [module documentation](crate::rwa) for how to size a batch.
    fn batch_mint(e: &Env, to_list: Vec<Address>, amounts: Vec<i128>, operator: Address);

    /// Burns tokens from a wallet.
    /// This function can only be called by the operator with necessary
    /// privileges. RBAC checks are expected to be enforced on the
    /// `operator`.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `user_address` - Address to burn the tokens from.
    /// * `amount` - Amount of tokens to burn.
    /// * `operator` - The address of the operator.
    ///
    /// # Errors
    ///
    /// * [`RWAError::InsufficientBalance`] - When the amount to burn exceeds
    ///   the balance.
    /// * [`crate::fungible::FungibleTokenError::LessThanZero`] - When the
    ///   amount is negative.
    ///
    /// # Events
    ///
    /// * topics - `["burn", user_address: Address]`
    /// * data - `[amount: i128]`
    ///
    /// Emitted before the burn when `amount` exceeds the free (unfrozen)
    /// balance of `user_address`, for the part of the frozen tokens that is
    /// unfrozen:
    /// * topics - `["tokens_unfrozen", user_address: Address]`
    /// * data - `[amount: i128]`
    ///
    /// # Notes
    ///
    /// No default implementation is provided because this is a privileged
    /// operation that requires custom access control. Access control should be
    /// enforced on `operator` before calling [`RWA::burn`] for the
    /// implementation.
    fn burn(e: &Env, user_address: Address, amount: i128, operator: Address);

    /// Burns `amounts[i]` tokens from `user_addresses[i]` in a single call. The
    /// batched form of [`RWAToken::burn`], with the same privileges.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `user_addresses` - The addresses to burn the tokens from.
    /// * `amounts` - The amount of tokens to burn from each address.
    /// * `operator` - The address of the operator.
    ///
    /// # Errors
    ///
    /// * refer to [`RWA::batch_burn`] errors.
    ///
    /// # Events
    ///
    /// For each address:
    /// * topics - `["burn", user_address: Address]`
    /// * data - `[amount: i128]`
    ///
    /// For each address whose `amount` exceeds its free (unfrozen) balance,
    /// emitted before its burn:
    /// * topics - `["tokens_unfrozen", user_address: Address]`
    /// * data - `[amount: i128]`
    ///
    /// # Notes
    ///
    /// No default implementation is provided because this is a privileged
    /// operation that requires custom access control. Access control should be
    /// enforced on `operator` before calling [`RWA::batch_burn`] for the
    /// implementation.
    ///
    /// Refer to the batch operations section of the
    /// [module documentation](crate::rwa) for how to size a batch.
    fn batch_burn(e: &Env, user_addresses: Vec<Address>, amounts: Vec<i128>, operator: Address);

    /// Recovery function used to force transfer tokens from a old account
    /// to a new account for an investor.
    /// This function can only be called by the operator with necessary
    /// privileges. RBAC checks are expected to be enforced on the
    /// `operator`.
    ///
    /// Balances and address freezes are stored per token, so after the
    /// identity is recovered in the registry, this function should be called on
    /// each token separately. A token where the old account holds nothing
    /// still needs the call when the account is frozen there, otherwise the
    /// freeze status is not carried over to the new account.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `old_account` - The wallet that the investor lost.
    /// * `new_account` - The newly provided wallet for token transfer.
    /// * `operator` - The address of the operator.
    ///
    /// # Errors
    ///
    /// * [`RWAError::IdentityVerificationFailed`] - When the identity of the
    ///   new account cannot be verified.
    ///
    /// # Events
    ///
    /// Emitted when the old account is fully frozen:
    /// * topics - `["address_frozen", new_account: Address, is_frozen: bool]`
    /// * data - `[]`
    ///
    /// Emitted only when tokens are moved:
    /// * topics - `["transfer", old_account: Address, new_account: Address]`
    /// * data - `[amount: i128]`
    /// * topics - `["recovery_success", old_account: Address, new_account:
    ///   Address]`
    /// * data - `[]`
    ///
    /// Emitted only when tokens are moved and the old account has partially
    /// frozen tokens, which are unfrozen there before the transfer and frozen
    /// again on the new account after it:
    /// * topics - `["tokens_unfrozen", old_account: Address]`
    /// * data - `[amount: i128]`
    /// * topics - `["tokens_frozen", new_account: Address]`
    /// * data - `[amount: i128]`
    ///
    /// # Notes
    ///
    /// No default implementation is provided because this is a privileged
    /// operation that requires custom access control. Access control should be
    /// enforced on `operator` before calling [`RWA::recover_balance`] for the
    /// implementation (which handles identity verification and recovery target
    /// validation).
    fn recover_balance(
        e: &Env,
        old_account: Address,
        new_account: Address,
        operator: Address,
    ) -> bool;

    /// Sets the frozen status for an address. A frozen address cannot send
    /// tokens from its own balance or receive tokens, but can still act as
    /// the spender in `transfer_from` within the allowance it was granted
    /// (refer to [`RWA::set_address_frozen`]). This function can only be
    /// called by the operator with necessary privileges. RBAC checks are
    /// expected to be enforced on the `operator`.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `user_address` - The address for which to update frozen status.
    /// * `freeze` - Frozen status of the address.
    /// * `operator` - The address of the operator.
    ///
    /// # Events
    ///
    /// * topics - `["address_frozen", user_address: Address, is_frozen: bool]`
    /// * data - `[]`
    ///
    /// # Notes
    ///
    /// No default implementation is provided because this is a privileged
    /// operation that requires custom access control. Access control should be
    /// enforced on `operator` before calling [`RWA::set_address_frozen`] for
    /// the implementation.
    fn set_address_frozen(e: &Env, user_address: Address, freeze: bool, operator: Address);

    /// Sets the frozen status of `user_addresses[i]` to `freeze_list[i]` in a
    /// single call. The batched form of [`RWAToken::set_address_frozen`], with
    /// the same privileges.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `user_addresses` - The addresses for which to update frozen status.
    /// * `freeze_list` - The frozen status to apply to each address.
    /// * `operator` - The address of the operator.
    ///
    /// # Errors
    ///
    /// * refer to [`RWA::batch_set_address_frozen`] errors.
    ///
    /// # Events
    ///
    /// For each address:
    /// * topics - `["address_frozen", user_address: Address, is_frozen: bool]`
    /// * data - `[]`
    ///
    /// # Notes
    ///
    /// No default implementation is provided because this is a privileged
    /// operation that requires custom access control. Access control should be
    /// enforced on `operator` before calling
    /// [`RWA::batch_set_address_frozen`] for the implementation.
    ///
    /// Refer to the batch operations section of the
    /// [module documentation](crate::rwa) for how to size a batch.
    fn batch_set_address_frozen(
        e: &Env,
        user_addresses: Vec<Address>,
        freeze_list: Vec<bool>,
        operator: Address,
    );

    /// Freezes a specified amount of tokens for a given address.
    /// This function can only be called by the operator with necessary
    /// privileges. RBAC checks are expected to be enforced on the
    /// `operator`.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `user_address` - The address for which to freeze tokens.
    /// * `amount` - Amount of tokens to be frozen.
    /// * `operator` - The address of the operator.
    ///
    /// # Errors
    ///
    /// * [`RWAError::LessThanZero`] - When the amount is negative.
    /// * [`RWAError::InsufficientBalance`] - When the address has insufficient
    ///   balance.
    ///
    /// # Events
    ///
    /// * topics - `["tokens_frozen", user_address: Address]`
    /// * data - `[amount: i128]`
    ///
    /// # Notes
    ///
    /// No default implementation is provided because this is a privileged
    /// operation that requires custom access control. Access control should be
    /// enforced on `operator` before calling [`RWA::freeze_partial_tokens`]
    /// for the implementation.
    fn freeze_partial_tokens(e: &Env, user_address: Address, amount: i128, operator: Address);

    /// Freezes `amounts[i]` tokens on `user_addresses[i]` in a single call. The
    /// batched form of [`RWAToken::freeze_partial_tokens`], with the same
    /// privileges.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `user_addresses` - The addresses for which to freeze tokens.
    /// * `amounts` - The amount of tokens to freeze on each address.
    /// * `operator` - The address of the operator.
    ///
    /// # Errors
    ///
    /// * refer to [`RWA::batch_freeze_partial_tokens`] errors.
    ///
    /// # Events
    ///
    /// For each address:
    /// * topics - `["tokens_frozen", user_address: Address]`
    /// * data - `[amount: i128]`
    ///
    /// # Notes
    ///
    /// No default implementation is provided because this is a privileged
    /// operation that requires custom access control. Access control should be
    /// enforced on `operator` before calling
    /// [`RWA::batch_freeze_partial_tokens`] for the implementation.
    ///
    /// Refer to the batch operations section of the
    /// [module documentation](crate::rwa) for how to size a batch.
    fn batch_freeze_partial_tokens(
        e: &Env,
        user_addresses: Vec<Address>,
        amounts: Vec<i128>,
        operator: Address,
    );

    /// Unfreezes a specified amount of tokens for a given address.
    /// This function can only be called by the operator with necessary
    /// privileges. RBAC checks are expected to be enforced on the
    /// `operator`.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `user_address` - The address for which to unfreeze tokens.
    /// * `amount` - Amount of tokens to be unfrozen.
    /// * `operator` - The address of the operator.
    ///
    /// # Errors
    ///
    /// * [`RWAError::LessThanZero`] - When the amount is negative.
    /// * [`RWAError::InsufficientFreeTokens`] - When there are insufficient
    ///   frozen tokens to unfreeze.
    ///
    /// # Events
    ///
    /// * topics - `["tokens_unfrozen", user_address: Address]`
    /// * data - `[amount: i128]`
    ///
    /// # Notes
    ///
    /// No default implementation is provided because this is a privileged
    /// operation that requires custom access control. Access control should be
    /// enforced on `operator` before calling [`RWA::unfreeze_partial_tokens`]
    /// for the implementation.
    fn unfreeze_partial_tokens(e: &Env, user_address: Address, amount: i128, operator: Address);

    /// Unfreezes `amounts[i]` tokens on `user_addresses[i]` in a single call.
    /// The batched form of [`RWAToken::unfreeze_partial_tokens`], with the same
    /// privileges.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `user_addresses` - The addresses for which to unfreeze tokens.
    /// * `amounts` - The amount of tokens to unfreeze on each address.
    /// * `operator` - The address of the operator.
    ///
    /// # Errors
    ///
    /// * refer to [`RWA::batch_unfreeze_partial_tokens`] errors.
    ///
    /// # Events
    ///
    /// For each address:
    /// * topics - `["tokens_unfrozen", user_address: Address]`
    /// * data - `[amount: i128]`
    ///
    /// # Notes
    ///
    /// No default implementation is provided because this is a privileged
    /// operation that requires custom access control. Access control should be
    /// enforced on `operator` before calling
    /// [`RWA::batch_unfreeze_partial_tokens`] for the implementation.
    ///
    /// Refer to the batch operations section of the
    /// [module documentation](crate::rwa) for how to size a batch.
    fn batch_unfreeze_partial_tokens(
        e: &Env,
        user_addresses: Vec<Address>,
        amounts: Vec<i128>,
        operator: Address,
    );

    /// Returns the freezing status of a wallet.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `user_address` - The address of the wallet to check.
    fn is_frozen(e: &Env, user_address: Address) -> bool {
        RWA::is_frozen(e, &user_address)
    }

    /// Returns the amount of tokens that are partially frozen on a wallet.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `user_address` - The address of the wallet to check.
    fn get_frozen_tokens(e: &Env, user_address: Address) -> i128 {
        RWA::get_frozen_tokens(e, &user_address)
    }

    // ################## METADATA FUNCTIONS ##################

    /// Returns the version of the token (T-REX version).
    ///
    /// # Errors
    ///
    /// * [`RWAError::VersionNotSet`] - When the token version is not set.
    fn version(e: &Env) -> String {
        RWA::version(e)
    }

    /// Returns the address of the onchain ID of the token.
    ///
    /// # Errors
    ///
    /// * [`RWAError::OnchainIdNotSet`] - When the onchain ID is not set.
    fn onchain_id(e: &Env) -> Address {
        RWA::onchain_id(e)
    }

    // ################## COMPLIANCE AND IDENTITY FUNCTIONS ##################

    /// Sets the compliance contract of the token.
    ///
    /// This function can only be called by the operator with necessary
    /// privileges. RBAC checks are expected to be enforced on the
    /// `operator`.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `compliance` - The address of the compliance contract to set.
    /// * `operator` - The address of the operator.
    ///
    /// # Events
    ///
    /// * topics - `["compliance_set", compliance: Address]`
    /// * data - `[]`
    ///
    /// # Notes
    ///
    /// No default implementation is provided because this is a privileged
    /// operation that requires custom access control. Access control should be
    /// enforced on `operator` before calling [`RWA::set_compliance`] for the
    /// implementation.
    fn set_compliance(e: &Env, compliance: Address, operator: Address);

    /// Returns the Compliance contract linked to the token.
    ///
    /// # Errors
    ///
    /// * [`RWAError::ComplianceNotSet`] - When the compliance contract is not
    ///   set.
    fn compliance(e: &Env) -> Address {
        RWA::compliance(e)
    }

    /// Sets the identity verifier contract of the token.
    ///
    /// This function can only be called by the operator with necessary
    /// privileges. RBAC checks are expected to be enforced on the
    /// `operator`.
    ///
    /// Compliance modules that read identity data keep their own registry
    /// binding per token, which this function does not update. When the new
    /// verifier reads a different registry, each such module must be rebound
    /// to it, see
    /// [`crate::rwa::compliance::modules::storage::set_irs_address`].
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `identity_verifier` - The address of the identity verifier contract to
    ///   set.
    /// * `operator` - The address of the operator.
    ///
    /// # Events
    ///
    /// * topics - `["identity_verifier_set", identity_verifier: Address]`
    /// * data - `[]`
    ///
    /// # Notes
    ///
    /// No default implementation is provided because this is a privileged
    /// operation that requires custom access control. Access control should be
    /// enforced on `operator` before calling
    /// [`RWA::set_identity_verifier`] for the implementation.
    fn set_identity_verifier(e: &Env, identity_verifier: Address, operator: Address);

    /// Returns the Identity Verifier contract linked to the token.
    ///
    /// # Errors
    ///
    /// * [`RWAError::IdentityVerifierNotSet`] - When the identity verifier
    ///   contract is not set.
    fn identity_verifier(e: &Env) -> Address {
        RWA::identity_verifier(e)
    }
}

// ################## ERRORS ##################

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum RWAError {
    /// Indicates an error related to insufficient balance for the operation.
    InsufficientBalance = 300,
    /// Indicates an error when an input must be >= 0.
    LessThanZero = 301,
    /// Indicates the address is frozen and cannot perform operations.
    AddressFrozen = 302,
    /// Indicates insufficient free tokens (due to partial freezing).
    InsufficientFreeTokens = 303,
    /// Indicates an identity cannot be verified.
    IdentityVerificationFailed = 304,
    /// Indicates the compliance contract is not set.
    ComplianceNotSet = 307,
    /// Indicates the onchain ID is not set.
    OnchainIdNotSet = 308,
    /// Indicates the version is not set.
    VersionNotSet = 309,
    /// Indicates the claim topics and issuers contract is not set.
    ClaimTopicsAndIssuersNotSet = 310,
    /// Indicates the identity registry storage contract is not set.
    IdentityRegistryStorageNotSet = 311,
    /// Indicates the identity verifier contract is not set.
    IdentityVerifierNotSet = 312,
    /// Indicates the old account and new account have different identities.
    IdentityMismatch = 313,
    /// Indicates the parallel arrays of a batch call have different lengths.
    BatchSizeMismatch = 314,
}

// ################## CONSTANTS ##################

const DAY_IN_LEDGERS: u32 = 17280;
pub const FROZEN_EXTEND_AMOUNT: u32 = 30 * DAY_IN_LEDGERS;
pub const FROZEN_TTL_THRESHOLD: u32 = FROZEN_EXTEND_AMOUNT - DAY_IN_LEDGERS;

// ################## EVENTS ##################

/// Event emitted when token onchain ID is updated.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TokenOnchainIdUpdated {
    #[topic]
    pub onchain_id: Address,
}

/// Emits an event indicating token onchain ID is updated.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `onchain_id` - The address of the onchain ID.
pub fn emit_token_onchain_id_updated(e: &Env, onchain_id: &Address) {
    TokenOnchainIdUpdated { onchain_id: onchain_id.clone() }.publish(e);
}

/// Event emitted when a recovery is successful.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecoverySuccess {
    #[topic]
    pub old_account: Address,
    #[topic]
    pub new_account: Address,
}

/// Emits an event indicating a successful recovery.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `old_account` - The address of the old account.
/// * `new_account` - The address of the new account.
pub fn emit_recovery_success(e: &Env, old_account: &Address, new_account: &Address) {
    RecoverySuccess { old_account: old_account.clone(), new_account: new_account.clone() }
        .publish(e);
}

/// Event emitted when an address is frozen or unfrozen.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AddressFrozen {
    #[topic]
    pub user_address: Address,
    #[topic]
    pub is_frozen: bool,
}

/// Emits an event indicating an address has been frozen or unfrozen.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `user_address` - The wallet address that is affected.
/// * `is_frozen` - The freezing status of the wallet.
pub fn emit_address_frozen(e: &Env, user_address: &Address, is_frozen: bool) {
    AddressFrozen { user_address: user_address.clone(), is_frozen }.publish(e);
}

/// Event emitted when tokens are frozen.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TokensFrozen {
    #[topic]
    pub user_address: Address,
    pub amount: i128,
}

/// Emits an event indicating tokens have been frozen.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `user_address` - The wallet address where tokens are frozen.
/// * `amount` - The amount of tokens that are frozen.
pub fn emit_tokens_frozen(e: &Env, user_address: &Address, amount: i128) {
    TokensFrozen { user_address: user_address.clone(), amount }.publish(e);
}

/// Event emitted when tokens are unfrozen.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TokensUnfrozen {
    #[topic]
    pub user_address: Address,
    pub amount: i128,
}

/// Emits an event indicating tokens have been unfrozen.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `user_address` - The wallet address where tokens are unfrozen.
/// * `amount` - The amount of tokens that are unfrozen.
pub fn emit_tokens_unfrozen(e: &Env, user_address: &Address, amount: i128) {
    TokensUnfrozen { user_address: user_address.clone(), amount }.publish(e);
}

/// Event emitted when tokens are minted.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Mint {
    #[topic]
    pub to: Address,
    pub amount: i128,
}

/// Emits an event indicating a mint of tokens.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `to` - The address receiving the new tokens.
/// * `amount` - The amount of tokens minted.
pub fn emit_mint(e: &Env, to: &Address, amount: i128) {
    Mint { to: to.clone(), amount }.publish(e);
}

/// Event emitted when tokens are burned.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Burn {
    #[topic]
    pub from: Address,
    pub amount: i128,
}

/// Emits an event indicating a burn of tokens.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `from` - The address from which tokens were burned.
/// * `amount` - The amount of tokens burned.
pub fn emit_burn(e: &Env, from: &Address, amount: i128) {
    Burn { from: from.clone(), amount }.publish(e);
}

/// Event emitted when compliance contract is set.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ComplianceSet {
    #[topic]
    pub compliance: Address,
}

/// Emits an event indicating the Compliance contract has been set.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `compliance` - The address of the Compliance contract.
pub fn emit_compliance_set(e: &Env, compliance: &Address) {
    ComplianceSet { compliance: compliance.clone() }.publish(e);
}

/// Event emitted when claim topics and issuers contract is set.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClaimTopicsAndIssuersSet {
    #[topic]
    pub claim_topics_and_issuers: Address,
}

/// Emits an event indicating the Claim Topics and Issuers contract has been
/// set.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `claim_topics_and_issuers` - The address of the Claim Topics and Issuers
///   contract.
pub fn emit_claim_topics_and_issuers_set(e: &Env, claim_topics_and_issuers: &Address) {
    ClaimTopicsAndIssuersSet { claim_topics_and_issuers: claim_topics_and_issuers.clone() }
        .publish(e);
}

/// Event emitted when identity registry storage contract is set.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IdentityRegistryStorageSet {
    #[topic]
    pub identity_registry_storage: Address,
}

/// Emits an event indicating the Identity Registry Storage contract has been
/// set.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `identity_registry_storage` - The address of the Identity Registry Storage
///   contract.
pub fn emit_identity_registry_storage_set(e: &Env, identity_registry_storage: &Address) {
    IdentityRegistryStorageSet { identity_registry_storage: identity_registry_storage.clone() }
        .publish(e);
}

/// Event emitted when identity verifier contract is set.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IdentityVerifierSet {
    #[topic]
    pub identity_verifier: Address,
}

/// Emits an event indicating the Identity Verifier contract has been set.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `identity_verifier` - The address of the Identity Verifier contract.
pub fn emit_identity_verifier_set(e: &Env, identity_verifier: &Address) {
    IdentityVerifierSet { identity_verifier: identity_verifier.clone() }.publish(e);
}
