use soroban_sdk::{
    contracttype, panic_with_error, token::TokenClient, Address, Env, IntoVal, Map, MuxedAddress,
    Symbol, TryFromVal, Val, Vec,
};

use crate::{
    emit_fee_collected, emit_fee_token_allowlist_updated, emit_forward_executed, emit_tokens_swept,
    FeeAbstractionError, FEE_ABSTRACTION_EXTEND_AMOUNT, FEE_ABSTRACTION_TTL_THRESHOLD,
};

// ################## STORAGE KEYS ##################

#[derive(Clone)]
#[contracttype]
pub enum FeeAbstractionStorageKey {
    /// Number of allowed fee tokens. Shares its instance entry with
    /// `SmartAccountStorageKey::Count`, see the Security Warning on
    /// [`collect_fee_and_invoke`].
    Count,
    /// Index of allowed fee token mapping to the token address
    Token(u32),
    /// Address of allowed fee token mapping to the assigned index
    TokenIndex(Address),
}

/// Approval strategy for fee collection helpers.
#[derive(Clone, Copy)]
#[contracttype]
pub enum FeeAbstractionApproval {
    /// Only approve `max_fee_amount` if the existing allowance is insufficient.
    /// The unspent remainder stays approved for later collections.
    Lazy,
    /// Always approve `max_fee_amount`, overwriting previous allowances, and
    /// consume the whole approval within the same collection so that no
    /// allowance remains afterwards. Requires a fee token whose transfers
    /// credit the receiver exactly the amount debited from the sender; use
    /// `Lazy` for fee-on-transfer and other non-conserving tokens. Fee tokens
    /// that enforce per-sender compliance need `Lazy` too, as the [crate
    /// docs](crate#compliance-restricted-fee-tokens) explain.
    Eager,
}

// ################## INVOKE TARGET (FORWARD) AND COLLECT FEE ##################

///  Collect the fee and invoke the target contract (forward).
///
/// User's authorization needs to include the token approval as a
/// sub-invocation, alongside the target call if required, as demonstrated in
/// `examples/fee-forwarder-permissionless` and
/// `examples/fee-forwarder-permissioned`. The arguments to sign are
/// `(fee_token, max_fee_amount, expiration_ledger, target_contract, target_fn,
/// target_args, user)`.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `fee_token` - The token address to pay the fee with.
/// * `fee_amount` - The actual fee amount to charge.
/// * `max_fee_amount` - The maximum fee amount the user approved.
/// * `expiration_ledger` - The ledger sequence at which a new approval expires.
///   Rejected if in the past: by the fee token's `approve` when an approval is
///   made, and by [`validate_expiration_ledger`] when `Lazy` reuses the
///   existing allowance.
/// * `target_contract` - The contract address to invoke.
/// * `target_fn` - The function to invoke on the target contract.
/// * `target_args` - The arguments to pass to the target contract function.
/// * `user` - The address of the user authorizing the call and paying the fee.
/// * `fee_recipient` - The address that receives the collected fee.
/// * `approval` - The approval strategy to use (`Lazy` or `Eager`).
///
/// # Events
///
/// * topics - `["forward_executed", user: Address, target_contract: Address]`
/// * data - `[target_fn: Symbol, target_args: Vec<Val>]`
///
/// * topics - `["fee_collected", user: Address, recipient: Address]`
/// * data - `[token: Address, amount: i128]`
///
/// # Errors
///
/// * refer to [`validate_target_args`] errors.
/// * refer to [`collect_fee`] errors.
///
/// # Security Warning
///
/// **IMPORTANT**: This function performs authorization checks **only** on the
/// user's input. The contract using this function should perform further
/// checks and authorization verifications. Additionally, the invoker **MUST**
/// ensure the call to the target contract is safe for them. In the most cases,
/// the latter is to be done off-chain by simulating the outcome of the
/// transaction.
///
/// The current contract is the direct invoker of the target call, so the
/// target passes any `require_auth()` on the current contract's address.
/// [`validate_target_args`] rejects the current contract's address, plain or
/// muxed, at any depth of the target arguments, which keeps the call away from
/// the current contract's tokens and the allowances granted to it. An address
/// encoded in `Bytes` or `String`, or read by the target from its own storage,
/// is out of its reach. The current contract therefore **MUST NOT** hold a
/// stored privileged role in another contract, such as an `Ownable` owner or a
/// Stellar Asset Contract admin.
///
/// For the same reason, a smart account **MUST NOT** be a fee forwarder: a
/// target passes `require_auth()` on the account's address without the
/// account's `__check_auth` running, so a forwarded call acts with the
/// account's authority wherever the account is a stored owner or admin. The two
/// modules also share storage, as [`FeeAbstractionStorageKey::Count`] and
/// `SmartAccountStorageKey::Count` address the same instance entry.
#[allow(clippy::too_many_arguments)]
pub fn collect_fee_and_invoke(
    e: &Env,
    fee_token: &Address,
    fee_amount: i128,
    max_fee_amount: i128,
    expiration_ledger: u32,
    target_contract: &Address,
    target_fn: &Symbol,
    target_args: &Vec<Val>,
    user: &Address,
    fee_recipient: &Address,
    approval: FeeAbstractionApproval,
) -> Val {
    // `user` is part of the signed arguments because the signature payload of
    // `SOROBAN_CREDENTIALS_ADDRESS` does not contain the account. Without it,
    // an entry signed for one account would also be valid for any other account
    // that has the same signer.
    let user_args_for_auth = (
        fee_token.clone(),
        max_fee_amount,
        expiration_ledger,
        target_contract.clone(),
        target_fn.clone(),
        target_args.clone(),
        user.clone(),
    )
        .into_val(e);
    user.require_auth_for_args(user_args_for_auth);

    validate_target_args(e, target_args);

    collect_fee(
        e,
        fee_token,
        fee_amount,
        max_fee_amount,
        expiration_ledger,
        user,
        fee_recipient,
        approval,
    );

    let res = e.invoke_contract::<Val>(target_contract, target_fn, target_args.clone());

    emit_forward_executed(e, user, target_contract, target_fn, target_args);

    res
}

/// Low-level helper to collect a fee from the user in a given token by checking
/// whether the token is allowed when allow list is enabled.
///
/// It can be used with either eager or lazy approval semantics. `Lazy` only
/// approves if the current allowance is less than `max_fee_amount` and leaves
/// the unspent remainder approved for later collections. `Eager` always
/// approves `max_fee_amount` (overwriting any existing allowance) and consumes
/// the whole approval at once: `max_fee_amount` is pulled from the user, the
/// fee is paid to the recipient and the remainder is returned to the user, so
/// no allowance survives the collection. The user therefore needs a spendable
/// balance of at least `max_fee_amount` for an eager collection; the token
/// rejects it otherwise.
///
/// `Eager` pays out the fee and the remainder from the current contract
/// regardless of the amount it received, so it requires a fee token whose
/// transfers credit the receiver exactly the amount debited from the sender.
/// With fee-on-transfer or otherwise non-conserving tokens, the shortfall is
/// drawn from the current contract's own balance, or the collection reverts
/// when that balance is insufficient. When `fee_recipient` is the current
/// contract, the fee transfer is skipped and only the remainder is paid out,
/// so the retained fee absorbs the shortfall first and the current contract's
/// own balance is drawn on only when the shortfall exceeds `fee_amount`.
/// `Lazy` transfers directly from the user
/// to `fee_recipient` without touching the current contract's balance and is
/// the strategy to use for such tokens. In both cases, the emitted
/// `fee_collected` event reports the requested `fee_amount`, which can exceed
/// the amount `fee_recipient` receives from a non-conserving token.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `fee_token` - The token address to pay the fee with.
/// * `fee_amount` - The actual fee amount to charge.
/// * `max_fee_amount` - The maximum fee amount the user approved.
/// * `expiration_ledger` - The ledger sequence at which a new approval expires.
///   Rejected if in the past: by the fee token's `approve` when an approval is
///   made, and by [`validate_expiration_ledger`] when `Lazy` reuses the
///   existing allowance.
/// * `user` - The address of the user paying the fee.
/// * `fee_recipient` - The address that receives the collected fee.
/// * `approval` - The approval strategy to use (`Lazy` or `Eager`).
///
/// # Events
///
/// * topics - `["fee_collected", user: Address, recipient: Address]`
/// * data - `[token: Address, amount: i128]`
///
/// # Errors
///
/// * [`FeeAbstractionError::FeeTokenNotAllowed`] - If the token is not allowed.
/// * [`FeeAbstractionError::InvalidUser`] - If user is current contract.
/// * refer to [`validate_fee_bounds`] errors.
/// * refer to [`validate_expiration_ledger`] errors.
///
/// # Security Warning
///
/// **IMPORTANT**: This function does not perform authorization checks.
/// The caller must ensure proper authorization before calling this function.
/// Additionally, this function does NOT relate to a specific target invocation
/// and should NOT be used in isolation, e.g. making the target contract
/// invocation and the fee collection in different transactions. It is strongly
/// recommended that the fee collection and the target invocation be atomic.
#[allow(clippy::too_many_arguments)]
pub fn collect_fee(
    e: &Env,
    fee_token: &Address,
    fee_amount: i128,
    max_fee_amount: i128,
    expiration_ledger: u32,
    user: &Address,
    fee_recipient: &Address,
    approval: FeeAbstractionApproval,
) {
    if !is_allowed_fee_token(e, fee_token) {
        panic_with_error!(e, FeeAbstractionError::FeeTokenNotAllowed);
    }

    if e.current_contract_address() == *user {
        panic_with_error!(e, FeeAbstractionError::InvalidUser)
    }

    validate_fee_bounds(e, fee_amount, max_fee_amount);

    let token_client = TokenClient::new(e, fee_token);
    let contract_address = e.current_contract_address();

    match approval {
        FeeAbstractionApproval::Eager => {
            token_client.approve(user, &contract_address, &max_fee_amount, &expiration_ledger);
            token_client.transfer_from(&contract_address, user, &contract_address, &max_fee_amount);
            if *fee_recipient != contract_address {
                token_client.transfer(&contract_address, fee_recipient, &fee_amount);
            }
            let remainder = max_fee_amount - fee_amount;
            if remainder > 0 {
                token_client.transfer(&contract_address, user, &remainder);
            }
        }
        FeeAbstractionApproval::Lazy => {
            let allowance = token_client.allowance(user, &contract_address);
            if allowance < max_fee_amount {
                token_client.approve(user, &contract_address, &max_fee_amount, &expiration_ledger);
            } else {
                // assuming that in the other cases the expiration ledger is
                // validated in `token.approve()`
                validate_expiration_ledger(e, expiration_ledger);
            }
            token_client.transfer_from(&contract_address, user, fee_recipient, &fee_amount);
        }
    }

    emit_fee_collected(e, user, fee_recipient, fee_token, fee_amount);
}

// ################## FEE TOKEN ALLOWLIST ##################

/// Check if the fee token allowlist is enabled. It is considered enabled if at
/// least one fee token has been added to the allowlist.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
///
/// # Returns
///
/// `true` if the allowlist is enabled, `false` otherwise.
pub fn is_fee_token_allowlist_enabled(e: &Env) -> bool {
    let key = FeeAbstractionStorageKey::Count;
    let count: u32 = e.storage().instance().get(&key).unwrap_or(0);
    count > 0
}

/// Allow or disallow a token for fee payment.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `token` - The token contract address.
/// * `allowed` - Whether to allow the token for fee payment.
///
/// # Events
///
/// * topics - `["fee_token_allowlist_updated", token: Address]`
/// * data - `[allowed: bool]`
///
/// # Security Warning
///
/// **IMPORTANT**: This function does not perform authorization checks.
/// The caller must ensure proper authorization before calling this function.
pub fn set_allowed_fee_token(e: &Env, token: &Address, allowed: bool) {
    let count_key = FeeAbstractionStorageKey::Count;
    let mut count: u32 = e.storage().instance().get(&count_key).unwrap_or(0);

    let token_index_key = FeeAbstractionStorageKey::TokenIndex(token.clone());
    let existing_index: Option<u32> = e.storage().persistent().get(&token_index_key);

    if allowed {
        if existing_index.is_some() {
            // Trying to allow an already-allowed token.
            panic_with_error!(e, FeeAbstractionError::FeeTokenAlreadyAllowed);
        }

        // Assign new index at the end.
        e.storage().persistent().set(&FeeAbstractionStorageKey::Token(count), token);
        e.storage().persistent().set(&token_index_key, &count);

        // Increment count.
        count = count
            .checked_add(1)
            .unwrap_or_else(|| panic_with_error!(e, FeeAbstractionError::TokenCountOverflow));
        e.storage().instance().set(&count_key, &count);
    } else {
        let remove_index = existing_index
            .unwrap_or_else(|| panic_with_error!(e, FeeAbstractionError::FeeTokenNotAllowed));

        // Can't underflow, it would've been caught be the above
        // panic_with_error
        let last_index = count - 1;
        let last_key = FeeAbstractionStorageKey::Token(last_index);

        // Swap and pop
        if remove_index != last_index {
            // Move last token into the removed slot.
            let last_token: Address =
                e.storage().persistent().get(&last_key).expect("last token to be present");

            let slot_key = FeeAbstractionStorageKey::Token(remove_index);
            e.storage().persistent().set(&slot_key, &last_token);

            // Update moved token's index mapping.
            let moved_index_key = FeeAbstractionStorageKey::TokenIndex(last_token);
            e.storage().persistent().set(&moved_index_key, &remove_index);

            // Overwrites keep the previous expiry, so re-align both entries.
            e.storage().persistent().extend_ttl(
                &slot_key,
                FEE_ABSTRACTION_TTL_THRESHOLD,
                FEE_ABSTRACTION_EXTEND_AMOUNT,
            );
            e.storage().persistent().extend_ttl(
                &moved_index_key,
                FEE_ABSTRACTION_TTL_THRESHOLD,
                FEE_ABSTRACTION_EXTEND_AMOUNT,
            );
        }

        // Remove last index entry.
        e.storage().persistent().remove(&last_key);

        // Remove mapping for the removed token.
        e.storage().persistent().remove(&token_index_key);

        count -= 1;
        e.storage().instance().set(&count_key, &count);
    }

    emit_fee_token_allowlist_updated(e, token, allowed);
}

/// Check if a token is allowed for fee payment.
///
/// If the allowlist is disabled (no fee tokens added), all tokens are
/// considered allowed. If the allowlist is enabled (at least one fee token is
/// added), only explicitly allowed tokens are permitted.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `token` - The token contract address to check.
pub fn is_allowed_fee_token(e: &Env, token: &Address) -> bool {
    if !is_fee_token_allowlist_enabled(e) {
        return true;
    }

    let token_index_key = FeeAbstractionStorageKey::TokenIndex(token.clone());
    if let Some(index) = e.storage().persistent().get(&token_index_key) {
        // Extend both persistent entries for token
        e.storage().persistent().extend_ttl(
            &token_index_key,
            FEE_ABSTRACTION_TTL_THRESHOLD,
            FEE_ABSTRACTION_EXTEND_AMOUNT,
        );
        e.storage().persistent().extend_ttl(
            &FeeAbstractionStorageKey::Token(index),
            FEE_ABSTRACTION_TTL_THRESHOLD,
            FEE_ABSTRACTION_EXTEND_AMOUNT,
        );
        true
    } else {
        false
    }
}

// ################## TOKEN SWEEPING ##################

/// Sweep `amount` of accumulated tokens from the contract to a recipient.
///
/// This is useful when fees are accumulated in this contract with the intention
/// to be transferred occasionally to the intended recipient. A full sweep
/// passes the contract's current balance as `amount`, and a partial sweep moves
/// the part of the balance that a fee token restricting transfers lets through,
/// as the [crate docs](crate#compliance-restricted-fee-tokens) explain.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `token` - The token contract address to sweep.
/// * `recipient` - The address to receive the swept tokens.
/// * `amount` - The amount of tokens to sweep. The token rejects an amount
///   above the contract's balance.
///
/// # Errors
///
/// * [`FeeAbstractionError::InvalidSweepAmount`] - If `amount` is not positive.
///
/// # Events
///
/// * topics - `["tokens_swept", token: Address, recipient: Address]`
/// * data - `[amount: i128]`
///
/// # Security Warning
///
/// **IMPORTANT**: This function does not perform authorization checks.
/// The caller must ensure proper authorization before calling this function.
pub fn sweep_token(e: &Env, token: &Address, recipient: &Address, amount: i128) {
    if amount <= 0 {
        panic_with_error!(e, FeeAbstractionError::InvalidSweepAmount);
    }

    TokenClient::new(e, token).transfer(&e.current_contract_address(), recipient, &amount);
    emit_tokens_swept(e, token, recipient, amount);
}

// ################## VALIDATION HELPERS ##################

/// Validate that the fee amount does not exceed the maximum allowed or is <= 0.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `fee_amount` - The actual fee amount to charge.
/// * `max_fee_amount` - The maximum fee amount the user authorized.
///
/// # Errors
///
/// * [`FeeAbstractionError::InvalidFeeBounds`] - If amounts <= 0 or `fee_amount
///   > max_fee_amount`.
pub fn validate_fee_bounds(e: &Env, fee_amount: i128, max_fee_amount: i128) {
    if fee_amount <= 0 || fee_amount > max_fee_amount {
        panic_with_error!(e, FeeAbstractionError::InvalidFeeBounds);
    }
}

/// Validate the ledger is in the future.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `expiration_ledger` - The ledger number to validate.
///
/// # Errors
///
/// * [`FeeAbstractionError::InvalidExpirationLedger`] - If `expiration_ledger`
///   is in the past.
pub fn validate_expiration_ledger(e: &Env, expiration_ledger: u32) {
    if expiration_ledger < e.ledger().sequence() {
        panic_with_error!(e, FeeAbstractionError::InvalidExpirationLedger)
    }
}

/// Validate that the current contract's address, plain or muxed, appears
/// nowhere in the target arguments.
///
/// The current contract invokes the target directly, so the target passes any
/// `require_auth()` on the current contract's address. Rejecting that address
/// keeps the target call from moving the current contract's tokens or spending
/// the allowances granted to it, whether the token names the account as a
/// top-level argument, as SEP-41 does with `from` and `spender`, as a
/// `MuxedAddress`, or inside a `Vec`, a `Map` or a `#[contracttype]` struct,
/// tuple or enum. The check walks the elements of every `Vec` and both the keys
/// and the values of every `Map`, and compares each plain or muxed address by
/// its base address. An address encoded in `Bytes` or `String` is out of its
/// reach.
///
/// # Arguments
///
/// * `e` - Access to Soroban environment.
/// * `target_args` - The arguments to pass to the target contract function.
///
/// # Errors
///
/// * [`FeeAbstractionError::InvalidTargetArgs`] - If an argument is or contains
///   the current contract's address, plain or muxed.
pub fn validate_target_args(e: &Env, target_args: &Vec<Val>) {
    let contract_address = e.current_contract_address();
    if target_args.iter().any(|arg| contains_address(e, &arg, &contract_address)) {
        panic_with_error!(e, FeeAbstractionError::InvalidTargetArgs)
    }
}

// ################## LOW-LEVEL HELPERS ##################

/// Return whether `val` is `address`, plain or muxed, or contains it in a
/// `Vec` element or a `Map` key or value at any depth.
fn contains_address(e: &Env, val: &Val, address: &Address) -> bool {
    if let Ok(muxed) = MuxedAddress::try_from_val(e, val) {
        muxed.address() == *address
    } else if let Ok(items) = Vec::<Val>::try_from_val(e, val) {
        items.iter().any(|item| contains_address(e, &item, address))
    } else if let Ok(entries) = Map::<Val, Val>::try_from_val(e, val) {
        entries.iter().any(|(key, value)| {
            contains_address(e, &key, address) || contains_address(e, &value, address)
        })
    } else {
        false
    }
}
