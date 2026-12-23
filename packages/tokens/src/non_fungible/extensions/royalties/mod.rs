mod storage;
pub use crate::non_fungible::overrides::RoyaltySupport;
use crate::non_fungible::NonFungibleToken;

#[cfg(test)]
mod test;

use soroban_sdk::{contractevent, contracttrait, Address, Env};
pub use storage::Royalties;
pub(crate) use storage::{
    remove_token_royalty_unchecked, royalty_info_unchecked, set_token_royalty_unchecked,
};

/// Royalties Trait for Non-Fungible Token (ERC2981)
///
/// The `NonFungibleRoyalties` trait extends the `NonFungibleToken` trait to
/// provide the capability to set and query royalty information for tokens. This
/// trait is designed to be used in conjunction with the `NonFungibleToken`
/// trait.
///
/// This implementation is inspired by the ERC2981 standard for royalties, and
/// additionally, it allows:
/// - Get the royalty info for a token
/// - Set the global default royalty for the entire collection
/// - Set per-token royalties that override the global setting
/// - Remove per-token royalties to fall-back to the global royalty set for the
///   contract
///
/// [`NonFungibleRoyalties::set_default_royalty`] does not take a `token_id`,
/// and its implementation calls
/// [`crate::non_fungible::Base::set_default_royalty`] directly. The other
/// operations take a `token_id` and first check that the token exists. How a
/// token is looked up depends on the contract type: `Base` stores an `Owner`
/// entry for every token, while `Consecutive` stores one only for the last
/// token of a minted batch. These operations are therefore called on the
/// contract type, as `Self::ContractType::set_token_royalty(...)`, and are
/// provided by [`RoyaltySupport`].
///
/// # Notes
///
/// In most marketplaces, royalty calculations are done in amounts of fungible
/// tokens. For example, if an NFT is sold for 10000 USDC and royalty is 10%,
/// 1000 USDC goes to the creator. To preserve compatibility across
/// Non-Fungible and Fungible tokens, `i128` is used instead of `u128` for the
/// `sale_price`, due to SEP-41.
///
/// Burning a token does not remove its token-specific royalty, and that
/// royalty cannot be changed while the token does not exist. If the same
/// `token_id` is minted again (for example with
/// `Self::ContractType::mint_with_id`, see
/// [`crate::non_fungible::MintWithIdOverrides::mint_with_id`]), the previous
/// royalty applies to the new token. To reset it, the royalty should be
/// replaced or removed in the same invocation that mints the token, by calling
/// `Self::ContractType::set_token_royalty(...)` or
/// `Self::ContractType::remove_token_royalty(e, token_id)` right after the
/// mint. A reset in a later transaction leaves a window in which the new owner
/// can sell the token under the previous royalty. This matches OpenZeppelin
/// Contracts for Solidity since v5.0, where keeping the royalty supports
/// wrappers that burn and mint the same `token_id` again.
#[contracttrait]
pub trait NonFungibleRoyalties: NonFungibleToken<ContractType: RoyaltySupport> {
    /// Sets the global default royalty information for the entire collection.
    /// This will be used for all tokens that don't have specific royalty
    /// information.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `receiver` - The address that should receive royalty payments.
    /// * `basis_points` - The royalty percentage in basis points (100 = 1%,
    ///   10000 = 100%).
    /// * `operator` - The address authorizing the invocation.
    ///
    /// # Errors
    ///
    /// * [`crate::non_fungible::NonFungibleTokenError::InvalidRoyaltyAmount`] -
    ///   If the royalty amount is higher than 10_000 (100%) basis points.
    ///
    /// # Events
    ///
    /// * topics - `["set_default_royalty", receiver: Address]`
    /// * data - `[basis_points: u32]`
    ///
    /// # Notes
    ///
    /// No default implementation is provided because this is a privileged
    /// operation that requires custom access control. Access control should be
    /// enforced on `operator` before calling
    /// [`crate::non_fungible::Base::set_default_royalty`] for the
    /// implementation.
    fn set_default_royalty(e: &Env, receiver: Address, basis_points: u32, operator: Address);

    /// Sets the royalty information for a specific token.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `token_id` - The identifier of the token.
    /// * `receiver` - The address that should receive royalty payments.
    /// * `basis_points` - The royalty percentage in basis points (100 = 1%,
    ///   10000 = 100%).
    /// * `operator` - The address authorizing the invocation.
    ///
    /// # Errors
    ///
    /// * [`crate::non_fungible::NonFungibleTokenError::InvalidRoyaltyAmount`] -
    ///   If the royalty amount is higher than 10_000 (100%) basis points.
    /// * [`crate::non_fungible::NonFungibleTokenError::NonExistentToken`] - If
    ///   the token does not exist.
    ///
    /// # Events
    ///
    /// * topics - `["set_token_royalty", receiver: Address, token_id: u32]`
    /// * data - `[basis_points: u32]`
    ///
    /// # Notes
    ///
    /// No default implementation is provided because this is a privileged
    /// operation that requires custom access control. Access control should be
    /// enforced on `operator` before calling
    /// `Self::ContractType::set_token_royalty(e, token_id, &receiver,
    /// basis_points)` for the implementation.
    fn set_token_royalty(
        e: &Env,
        token_id: u32,
        receiver: Address,
        basis_points: u32,
        operator: Address,
    );

    /// Removes token-specific royalty information, allowing the token to fall
    /// back to the collection-wide default royalty settings.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `token_id` - The identifier of the token.
    /// * `operator` - The address authorizing the invocation.
    ///
    /// # Errors
    ///
    /// * [`crate::non_fungible::NonFungibleTokenError::NonExistentToken`] - If
    ///   the token does not exist.
    ///
    /// # Events
    ///
    /// * topics - `["remove_token_royalty", token_id: u32]`
    /// * data - `[]`
    ///
    /// # Notes
    ///
    /// No default implementation is provided because this is a privileged
    /// operation that requires custom access control. Access control should be
    /// enforced on `operator` before calling
    /// `Self::ContractType::remove_token_royalty(e, token_id)` for the
    /// implementation.
    fn remove_token_royalty(e: &Env, token_id: u32, operator: Address);

    /// Returns `(Address, i128)` - A tuple containing the receiver address and
    /// the royalty amount.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `token_id` - The identifier of the token.
    /// * `sale_price` - The sale price for which royalties are being
    ///   calculated.
    ///
    /// # Errors
    ///
    /// * [`crate::non_fungible::NonFungibleTokenError::NonExistentToken`] - If
    ///   the token does not exist.
    fn royalty_info(e: &Env, token_id: u32, sale_price: i128) -> (Address, i128) {
        Self::ContractType::royalty_info(e, token_id, sale_price)
    }
}

// ################## EVENTS ##################

/// Event emitted when default royalty is set.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SetDefaultRoyalty {
    #[topic]
    pub receiver: Address,
    pub basis_points: u32,
}

/// Emits an event indicating that default royalty has been set.
///
/// # Arguments
///
/// * `e` - The Soroban environment.
/// * `receiver` - The royalty receiver address.
/// * `basis_points` - The royalty basis points.
pub fn emit_set_default_royalty(e: &Env, receiver: &Address, basis_points: u32) {
    SetDefaultRoyalty { receiver: receiver.clone(), basis_points }.publish(e);
}

/// Event emitted when token royalty is set.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SetTokenRoyalty {
    #[topic]
    pub receiver: Address,
    #[topic]
    pub token_id: u32,
    pub basis_points: u32,
}

/// Emits an event indicating that token royalty has been set.
///
/// # Arguments
///
/// * `e` - The Soroban environment.
/// * `receiver` - The royalty receiver address.
/// * `token_id` - The token identifier.
/// * `basis_points` - The royalty basis points.
pub fn emit_set_token_royalty(e: &Env, receiver: &Address, token_id: u32, basis_points: u32) {
    SetTokenRoyalty { receiver: receiver.clone(), token_id, basis_points }.publish(e);
}

/// Event emitted when token royalty is removed.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoveTokenRoyalty {
    #[topic]
    pub token_id: u32,
}

/// Emits an event indicating that token royalty has been removed.
///
/// # Arguments
///
/// * `e` - The Soroban environment.
/// * `token_id` - The token identifier.
pub fn emit_remove_token_royalty(e: &Env, token_id: u32) {
    RemoveTokenRoyalty { token_id }.publish(e);
}
