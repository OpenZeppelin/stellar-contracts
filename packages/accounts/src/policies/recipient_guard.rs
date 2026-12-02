//! # Recipient Guard Policy Module
//!
//! This policy restricts a context rule to token transfers to an allowlist of
//! recipients. It is meant for a rule that lets an AI agent pay with a token.
//! Other policies on the rule, such as a spending limit, can cap the amounts.
//! One deployment serves any number of smart accounts; all state is keyed by
//! smart account and context rule ID.
//!
//! ## Setup
//!
//! The owner adds a rule scoped to the token, with the agent's key as its only
//! signer and this policy among its policies:
//!
//! ```rust,ignore
//! account.add_context_rule(
//!     ContextRuleType::CallContract(token),
//!     "agent",
//!     None,
//!     vec![agent_signer],
//!     map![(policy, RecipientGuardAccountParams {
//!         recipients: vec![
//!             Recipient { address: shop, id: None },
//!             Recipient { address: exchange, id: Some(1234) },
//!         ],
//!     })],
//! );
//! ```
//!
//! ## Enforcement
//!
//! [`enforce`] admits only a `transfer(from, to, amount)` call on the rule's
//! token where `from` is the smart account, `amount` is positive and `to` is on
//! the allowlist. A [`Recipient`] matches exactly: `id: None` matches only a
//! non-muxed `to`, and `id: Some(n)` matches only the muxed address with that
//! ID. Only account (`G...`) addresses have muxed variants, so an entry with a
//! contract address and `id: Some(n)` never matches. Every other context is
//! rejected, including `approve` and `transfer_from` on the same token.
//!
//! The allowlist holds at most [`MAX_RECIPIENTS`] entries. The smart account
//! changes it with [`add_recipient`] and [`remove_recipient`], both effective
//! immediately.
//!
//! # Security Warning
//!
//! - **Only the agent's rule.** This policy restricts the rule it is installed
//!   on. A signer that also appears in another rule of the smart account, such
//!   as a `Default` rule without this policy, can pay anyone through that rule.
//!   Keep the agent's key in this rule only.
//! - **Rules on this policy contract.** Any rule that admits calls on this
//!   policy contract can authorize [`add_recipient`], [`remove_recipient`] and
//!   [`uninstall`]. It can list any recipient, so it holds the agent's full
//!   spending authority. Keep such a rule at least as strict as the smart
//!   account's admin rule.
//! - **Signers.** Every authenticated signer of the rule can pay a listed
//!   recipient, including one added to the rule later. This policy only
//!   requires that at least one signer authenticated; combine it with a
//!   threshold policy when a rule has several signers. A `Delegated` signer
//!   that authorizes back into the smart account can pass without a signature,
//!   so the agent's signer should be an `External` key.
//! - **Removal.** When this policy is the rule's only policy, the rule falls
//!   back to plain signer matching after `remove_policy`, and its signers can
//!   call any function of the token. Other policies on the rule, such as
//!   `spending_limit`, keep applying, but `spending_limit` does not limit the
//!   recipients. Remove the agent's rule with `remove_context_rule` instead.
use soroban_sdk::{
    auth::{Context, ContractContext},
    contracterror, contractevent, contracttype, panic_with_error, symbol_short, Address, Env,
    MuxedAddress, TryFromVal, Val, Vec,
};

use crate::{
    policies::EnforcedContext,
    smart_account::{ContextRule, ContextRuleType, Signer},
};

/// An allowlist entry.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Recipient {
    /// The address of the recipient.
    pub address: Address,
    /// The muxed ID of the recipient. `None` matches only a non-muxed `to`,
    /// and `Some(n)` matches only the muxed address with ID `n`. Only account
    /// addresses have muxed variants, so `Some(n)` with a contract address
    /// never matches.
    pub id: Option<u64>,
}

/// Installation parameters for the recipient guard policy.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecipientGuardAccountParams {
    /// The initial allowlist, at most [`MAX_RECIPIENTS`] distinct entries.
    pub recipients: Vec<Recipient>,
}

/// Storage keys for recipient guard policy data.
#[contracttype]
pub enum RecipientGuardStorageKey {
    /// Allowlist of a smart account's context rule.
    Recipients(Address, u32), // Persistent
}

// ################## ERRORS ##################

/// Error codes for recipient guard policy operations.
#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum RecipientGuardError {
    /// The policy is not installed for the smart account and context rule.
    NotInstalled = 3240,
    /// The policy is already installed for the smart account and context rule.
    AlreadyInstalled = 3241,
    /// Only the `CallContract` context rule type is allowed.
    OnlyCallContractAllowed = 3242,
    /// The context rule targets the smart account or this policy contract.
    InvalidRuleTarget = 3243,
    /// In [`enforce`]: no signer authenticated, the rule is not a
    /// `CallContract` rule, or the context is not a `transfer` call on the
    /// rule's token with three arguments, `from` equal to the smart account,
    /// an `i128` amount and an address `to`. In [`install`]: an element of the
    /// allowlist does not decode as a [`Recipient`]. An entry that decodes but
    /// can never match, such as a contract address with an `id`, is accepted.
    NotAllowed = 3244,
    /// The transfer amount is not positive.
    InvalidAmount = 3245,
    /// The transfer recipient is not on the allowlist.
    RecipientNotAllowed = 3246,
    /// The recipient is already on the allowlist.
    RecipientAlreadyListed = 3247,
    /// The recipient is not on the allowlist.
    RecipientNotListed = 3248,
    /// The allowlist would exceed [`MAX_RECIPIENTS`] entries.
    TooManyRecipients = 3249,
}

// ################## CONSTANTS ##################

const DAY_IN_LEDGERS: u32 = 17280;
/// TTL, in ledgers, that a read extends a recipient guard entry to.
pub const RECIPIENT_GUARD_EXTEND_AMOUNT: u32 = 30 * DAY_IN_LEDGERS;
/// TTL, in ledgers, below which a read extends a recipient guard entry.
pub const RECIPIENT_GUARD_TTL_THRESHOLD: u32 = RECIPIENT_GUARD_EXTEND_AMOUNT - DAY_IN_LEDGERS;

/// Maximum number of recipients per context rule.
pub const MAX_RECIPIENTS: u32 = 20;

// ################## EVENTS ##################

/// Event emitted when the recipient guard policy is enforced.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecipientGuardEnforced {
    #[topic]
    pub smart_account: Address,
    #[topic]
    pub context_rule_id: u32,
    pub context: EnforcedContext,
    pub recipient: Recipient,
    pub amount: i128,
}

/// Emits an event indicating the recipient guard policy has authorized a
/// transfer.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `smart_account` - The address of the smart account.
/// * `context_rule_id` - The ID of the context rule.
/// * `context` - The projection of the authorized context.
/// * `recipient` - The allowlist entry that matched the transfer's `to`.
/// * `amount` - The transfer amount.
///
/// # Events
///
/// * topics - `["recipient_guard_enforced", smart_account: Address,
///   context_rule_id: u32]`
/// * data - `[context: EnforcedContext, recipient: Recipient, amount: i128]`
pub fn emit_recipient_guard_enforced(
    e: &Env,
    smart_account: &Address,
    context_rule_id: u32,
    context: &EnforcedContext,
    recipient: &Recipient,
    amount: i128,
) {
    RecipientGuardEnforced {
        smart_account: smart_account.clone(),
        context_rule_id,
        context: context.clone(),
        recipient: recipient.clone(),
        amount,
    }
    .publish(e);
}

/// Event emitted when the recipient guard policy is installed.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecipientGuardInstalled {
    #[topic]
    pub smart_account: Address,
    #[topic]
    pub context_rule_id: u32,
    pub recipients: Vec<Recipient>,
}

/// Emits an event indicating the recipient guard policy has been installed.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `smart_account` - The address of the smart account.
/// * `context_rule_id` - The ID of the context rule.
/// * `recipients` - The initial allowlist.
///
/// # Events
///
/// * topics - `["recipient_guard_installed", smart_account: Address,
///   context_rule_id: u32]`
/// * data - `[recipients: Vec<Recipient>]`
pub fn emit_recipient_guard_installed(
    e: &Env,
    smart_account: &Address,
    context_rule_id: u32,
    recipients: &Vec<Recipient>,
) {
    RecipientGuardInstalled {
        smart_account: smart_account.clone(),
        context_rule_id,
        recipients: recipients.clone(),
    }
    .publish(e);
}

/// Event emitted when the recipient guard policy is uninstalled.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecipientGuardUninstalled {
    #[topic]
    pub smart_account: Address,
    #[topic]
    pub context_rule_id: u32,
}

/// Emits an event indicating the recipient guard policy has been uninstalled.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `smart_account` - The address of the smart account.
/// * `context_rule_id` - The ID of the context rule.
///
/// # Events
///
/// * topics - `["recipient_guard_uninstalled", smart_account: Address,
///   context_rule_id: u32]`
/// * data - `[]`
pub fn emit_recipient_guard_uninstalled(e: &Env, smart_account: &Address, context_rule_id: u32) {
    RecipientGuardUninstalled { smart_account: smart_account.clone(), context_rule_id }.publish(e);
}

/// Event emitted when a recipient is added to the allowlist.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecipientAdded {
    #[topic]
    pub smart_account: Address,
    #[topic]
    pub context_rule_id: u32,
    pub recipient: Recipient,
}

/// Emits an event indicating a recipient has been added to the allowlist.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `smart_account` - The address of the smart account.
/// * `context_rule_id` - The ID of the context rule.
/// * `recipient` - The added recipient.
///
/// # Events
///
/// * topics - `["recipient_added", smart_account: Address, context_rule_id:
///   u32]`
/// * data - `[recipient: Recipient]`
pub fn emit_recipient_added(
    e: &Env,
    smart_account: &Address,
    context_rule_id: u32,
    recipient: &Recipient,
) {
    RecipientAdded {
        smart_account: smart_account.clone(),
        context_rule_id,
        recipient: recipient.clone(),
    }
    .publish(e);
}

/// Event emitted when a recipient is removed from the allowlist.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecipientRemoved {
    #[topic]
    pub smart_account: Address,
    #[topic]
    pub context_rule_id: u32,
    pub recipient: Recipient,
}

/// Emits an event indicating a recipient has been removed from the allowlist.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `smart_account` - The address of the smart account.
/// * `context_rule_id` - The ID of the context rule.
/// * `recipient` - The removed recipient.
///
/// # Events
///
/// * topics - `["recipient_removed", smart_account: Address, context_rule_id:
///   u32]`
/// * data - `[recipient: Recipient]`
pub fn emit_recipient_removed(
    e: &Env,
    smart_account: &Address,
    context_rule_id: u32,
    recipient: &Recipient,
) {
    RecipientRemoved {
        smart_account: smart_account.clone(),
        context_rule_id,
        recipient: recipient.clone(),
    }
    .publish(e);
}

// ################## QUERY STATE ##################

/// Retrieves the allowlist of a smart account's context rule.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `context_rule_id` - The ID of the context rule.
/// * `smart_account` - The address of the smart account.
///
/// # Errors
///
/// * [`RecipientGuardError::NotInstalled`] - When the policy is not installed
///   for the smart account and context rule.
pub fn get_recipients(e: &Env, context_rule_id: u32, smart_account: &Address) -> Vec<Recipient> {
    let key = RecipientGuardStorageKey::Recipients(smart_account.clone(), context_rule_id);
    e.storage()
        .persistent()
        .get(&key)
        .inspect(|_| {
            e.storage().persistent().extend_ttl(
                &key,
                RECIPIENT_GUARD_TTL_THRESHOLD,
                RECIPIENT_GUARD_EXTEND_AMOUNT,
            );
        })
        .unwrap_or_else(|| panic_with_error!(e, RecipientGuardError::NotInstalled))
}

// ################## CHANGE STATE ##################

/// Enforces the recipient guard policy. Admits only a transfer of the rule's
/// token from the smart account to a listed recipient. Requires authorization
/// from the smart account.
///
/// The checks run in this order, and the first failing one decides the error:
/// at least one authenticated signer, the policy is installed, the rule is a
/// `CallContract(token)` rule and the context is a call on `token`, the
/// function is `transfer` with exactly three arguments, `from` is the smart
/// account, `amount` is positive, and `to` is an address on the allowlist.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `context` - The authorization context.
/// * `authenticated_signers` - The list of authenticated signers.
/// * `context_rule` - The context rule for this policy.
/// * `smart_account` - The address of the smart account.
///
/// # Errors
///
/// * [`RecipientGuardError::NotAllowed`] - When there are no authenticated
///   signers, the context is not a well-formed `transfer` of the rule's token
///   from the smart account, or `to` is not an address.
/// * [`RecipientGuardError::InvalidAmount`] - When the amount is not positive.
/// * [`RecipientGuardError::RecipientNotAllowed`] - When `to` is not on the
///   allowlist.
/// * refer to [`get_recipients`] errors.
///
/// # Events
///
/// * topics - `["recipient_guard_enforced", smart_account: Address,
///   context_rule_id: u32]`
/// * data - `[context: EnforcedContext, recipient: Recipient, amount: i128]`
///
/// # Notes
///
/// * Authorization for `smart_account` is required.
/// * `from` must be the smart account itself: a muxed `from` is rejected.
pub fn enforce(
    e: &Env,
    context: &Context,
    authenticated_signers: &Vec<Signer>,
    context_rule: &ContextRule,
    smart_account: &Address,
) {
    smart_account.require_auth();

    if authenticated_signers.is_empty() {
        panic_with_error!(e, RecipientGuardError::NotAllowed)
    }

    let recipients = get_recipients(e, context_rule.id, smart_account);

    let ContextRuleType::CallContract(token) = &context_rule.context_type else {
        panic_with_error!(e, RecipientGuardError::NotAllowed)
    };
    let Context::Contract(ContractContext { contract, fn_name, args }) = context else {
        panic_with_error!(e, RecipientGuardError::NotAllowed)
    };
    if contract != token || fn_name != &symbol_short!("transfer") || args.len() != 3 {
        panic_with_error!(e, RecipientGuardError::NotAllowed)
    }

    let from: Address = decode_arg(e, args, 0);
    if &from != smart_account {
        panic_with_error!(e, RecipientGuardError::NotAllowed)
    }
    let amount: i128 = decode_arg(e, args, 2);
    if amount <= 0 {
        panic_with_error!(e, RecipientGuardError::InvalidAmount)
    }
    let to: MuxedAddress = decode_arg(e, args, 1);
    let recipient = Recipient { address: to.address(), id: to.id() };
    if !recipients.contains(&recipient) {
        panic_with_error!(e, RecipientGuardError::RecipientNotAllowed)
    }

    emit_recipient_guard_enforced(
        e,
        smart_account,
        context_rule.id,
        &EnforcedContext::new(e, context),
        &recipient,
        amount,
    );
}

/// Installs the recipient guard policy on a smart account's context rule.
/// Only the `CallContract` context rule type is allowed, as it pins the policy
/// to a single token contract. Requires authorization from the smart account.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `params` - Installation parameters containing the initial allowlist.
/// * `context_rule` - The context rule for this policy.
/// * `smart_account` - The address of the smart account.
///
/// # Errors
///
/// * [`RecipientGuardError::OnlyCallContractAllowed`] - When the context rule
///   type is not `CallContract`.
/// * [`RecipientGuardError::InvalidRuleTarget`] - When the context rule targets
///   the smart account or this policy contract.
/// * [`RecipientGuardError::AlreadyInstalled`] - When the policy is already
///   installed for the smart account and context rule.
/// * [`RecipientGuardError::TooManyRecipients`] - When the allowlist has more
///   than [`MAX_RECIPIENTS`] entries.
/// * [`RecipientGuardError::RecipientAlreadyListed`] - When the allowlist holds
///   a duplicate entry.
/// * [`RecipientGuardError::NotAllowed`] - When an allowlist element does not
///   decode as a [`Recipient`].
///
/// # Events
///
/// * topics - `["recipient_guard_installed", smart_account: Address,
///   context_rule_id: u32]`
/// * data - `[recipients: Vec<Recipient>]`
///
/// # Notes
///
/// * Authorization for `smart_account` is required.
/// * An empty allowlist is accepted and rejects every transfer.
pub fn install(
    e: &Env,
    params: &RecipientGuardAccountParams,
    context_rule: &ContextRule,
    smart_account: &Address,
) {
    smart_account.require_auth();

    let ContextRuleType::CallContract(target) = &context_rule.context_type else {
        panic_with_error!(e, RecipientGuardError::OnlyCallContractAllowed)
    };
    if target == smart_account || target == &e.current_contract_address() {
        panic_with_error!(e, RecipientGuardError::InvalidRuleTarget)
    }

    let key = RecipientGuardStorageKey::Recipients(smart_account.clone(), context_rule.id);
    if e.storage().persistent().has(&key) {
        panic_with_error!(e, RecipientGuardError::AlreadyInstalled)
    }

    // Length first, so the duplicate check below is bounded by MAX_RECIPIENTS.
    if params.recipients.len() > MAX_RECIPIENTS {
        panic_with_error!(e, RecipientGuardError::TooManyRecipients)
    }
    let mut recipients = Vec::new(e);
    // `try_iter`: elements are decoded lazily, and `iter` would trap on a
    // malformed one instead of raising a contract error.
    for recipient in params.recipients.try_iter() {
        let recipient =
            recipient.unwrap_or_else(|_| panic_with_error!(e, RecipientGuardError::NotAllowed));
        if recipients.contains(&recipient) {
            panic_with_error!(e, RecipientGuardError::RecipientAlreadyListed)
        }
        recipients.push_back(recipient);
    }

    e.storage().persistent().set(&key, &recipients);

    emit_recipient_guard_installed(e, smart_account, context_rule.id, &recipients);
}

/// Uninstalls the recipient guard policy from a smart account's context rule.
/// Removes the allowlist. Requires authorization from the smart account.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `context_rule` - The context rule for this policy.
/// * `smart_account` - The address of the smart account.
///
/// # Errors
///
/// * [`RecipientGuardError::NotInstalled`] - When the policy is not installed
///   for the smart account and context rule.
///
/// # Events
///
/// * topics - `["recipient_guard_uninstalled", smart_account: Address,
///   context_rule_id: u32]`
/// * data - `[]`
///
/// # Notes
///
/// * Authorization for `smart_account` is required.
pub fn uninstall(e: &Env, context_rule: &ContextRule, smart_account: &Address) {
    smart_account.require_auth();

    let key = RecipientGuardStorageKey::Recipients(smart_account.clone(), context_rule.id);
    if !e.storage().persistent().has(&key) {
        panic_with_error!(e, RecipientGuardError::NotInstalled)
    }

    e.storage().persistent().remove(&key);

    emit_recipient_guard_uninstalled(e, smart_account, context_rule.id);
}

/// Adds a recipient to the allowlist of a smart account's context rule. The
/// recipient can be paid immediately. Requires authorization from the smart
/// account.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `recipient` - The recipient to add.
/// * `context_rule_id` - The ID of the context rule.
/// * `smart_account` - The address of the smart account.
///
/// # Errors
///
/// * [`RecipientGuardError::RecipientAlreadyListed`] - When the recipient is
///   already on the allowlist.
/// * [`RecipientGuardError::TooManyRecipients`] - When the allowlist already
///   holds [`MAX_RECIPIENTS`] entries.
/// * refer to [`get_recipients`] errors.
///
/// # Events
///
/// * topics - `["recipient_added", smart_account: Address, context_rule_id:
///   u32]`
/// * data - `[recipient: Recipient]`
///
/// # Notes
///
/// * Authorization for `smart_account` is required.
pub fn add_recipient(
    e: &Env,
    recipient: &Recipient,
    context_rule_id: u32,
    smart_account: &Address,
) {
    smart_account.require_auth();

    let mut recipients = get_recipients(e, context_rule_id, smart_account);
    if recipients.contains(recipient) {
        panic_with_error!(e, RecipientGuardError::RecipientAlreadyListed)
    }
    if recipients.len() >= MAX_RECIPIENTS {
        panic_with_error!(e, RecipientGuardError::TooManyRecipients)
    }
    recipients.push_back(recipient.clone());

    let key = RecipientGuardStorageKey::Recipients(smart_account.clone(), context_rule_id);
    e.storage().persistent().set(&key, &recipients);

    emit_recipient_added(e, smart_account, context_rule_id, recipient);
}

/// Removes a recipient from the allowlist of a smart account's context rule.
/// Requires authorization from the smart account.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `recipient` - The recipient to remove.
/// * `context_rule_id` - The ID of the context rule.
/// * `smart_account` - The address of the smart account.
///
/// # Errors
///
/// * [`RecipientGuardError::RecipientNotListed`] - When the recipient is not on
///   the allowlist.
/// * refer to [`get_recipients`] errors.
///
/// # Events
///
/// * topics - `["recipient_removed", smart_account: Address, context_rule_id:
///   u32]`
/// * data - `[recipient: Recipient]`
///
/// # Notes
///
/// * Authorization for `smart_account` is required.
pub fn remove_recipient(
    e: &Env,
    recipient: &Recipient,
    context_rule_id: u32,
    smart_account: &Address,
) {
    smart_account.require_auth();

    let mut recipients = get_recipients(e, context_rule_id, smart_account);
    let index = recipients
        .first_index_of(recipient)
        .unwrap_or_else(|| panic_with_error!(e, RecipientGuardError::RecipientNotListed));
    recipients.remove(index);

    let key = RecipientGuardStorageKey::Recipients(smart_account.clone(), context_rule_id);
    e.storage().persistent().set(&key, &recipients);

    emit_recipient_removed(e, smart_account, context_rule_id, recipient);
}

// ################## LOW-LEVEL HELPERS ##################

/// Decodes argument `index` of a contract call as `T`.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `args` - The arguments of the contract call.
/// * `index` - The position of the argument.
///
/// # Errors
///
/// * [`RecipientGuardError::NotAllowed`] - When the argument is missing or does
///   not decode as `T`.
fn decode_arg<T: TryFromVal<Env, Val>>(e: &Env, args: &Vec<Val>, index: u32) -> T {
    args.get(index)
        .and_then(|value| T::try_from_val(e, &value).ok())
        .unwrap_or_else(|| panic_with_error!(e, RecipientGuardError::NotAllowed))
}
