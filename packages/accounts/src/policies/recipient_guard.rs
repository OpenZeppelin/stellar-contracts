//! # Recipient Guard Policy Module
//!
//! Restricts a context rule to token transfers to an allowlist of recipients,
//! for example a rule that lets an AI agent pay with a token. One deployment
//! serves any number of smart accounts.
//!
//! ```rust,ignore
//! account.add_context_rule(
//!     ContextRuleType::CallContract(token),
//!     "agent",
//!     None,
//!     vec![agent_signer],
//!     map![(policy, RecipientGuardAccountParams {
//!         recipients: vec![MuxedAddress::from(shop), exchange_deposit],
//!     })],
//! );
//! ```
//!
//! [`enforce`] admits only `transfer(from, to, amount)` on the rule's token,
//! with `from` the smart account, a positive `amount` and `to` on the
//! allowlist. Entries match `to` exactly, muxed ID included.
//!
//! # Security Warning
//!
//! - **Only the agent's rule.** A signer that is also in another rule, such as
//!   a `Default` rule without this policy, can pay anyone through that rule.
//! - **Rules on this policy contract.** A rule that admits calls on this
//!   contract can change the allowlist. Keep it as strict as the admin rule.
//! - **Signers.** Any authenticated signer of the rule can pay a listed
//!   recipient; add a threshold policy when the rule has several. A
//!   [`Signer::Delegated`] signer must not delegate its authentication back to
//!   the smart account, unless it authenticates through `do_check_auth`.
//! - **Removal.** After `remove_policy`, a rule with no other policy falls back
//!   to plain signer matching. Use `remove_context_rule` instead.
use soroban_sdk::{
    auth::{Context, ContractContext},
    contracterror, contractevent, contracttype, panic_with_error, symbol_short, Address, Env,
    MuxedAddress, TryFromVal, Val, Vec,
};

use crate::{
    policies::EnforcedContext,
    smart_account::{ContextRule, ContextRuleType, Signer},
};

/// Installation parameters for the recipient guard policy.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecipientGuardAccountParams {
    /// The initial allowlist, at most [`MAX_RECIPIENTS`] distinct entries.
    pub recipients: Vec<MuxedAddress>,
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
    /// The call is not a `transfer` of the rule's token from the smart account,
    /// no signer authenticated, or an allowlist entry is not an address.
    NotAllowed = 3243,
    /// The transfer amount is not positive.
    InvalidAmount = 3244,
    /// The transfer recipient is not on the allowlist.
    RecipientNotAllowed = 3245,
    /// The recipient is already on the allowlist.
    RecipientAlreadyListed = 3246,
    /// The recipient is not on the allowlist.
    RecipientNotListed = 3247,
    /// The allowlist would exceed [`MAX_RECIPIENTS`] entries.
    TooManyRecipients = 3248,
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
    pub recipient: MuxedAddress,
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
/// * data - `[context: EnforcedContext, recipient: MuxedAddress, amount: i128]`
pub fn emit_recipient_guard_enforced(
    e: &Env,
    smart_account: &Address,
    context_rule_id: u32,
    context: &EnforcedContext,
    recipient: &MuxedAddress,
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
    pub recipients: Vec<MuxedAddress>,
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
/// * data - `[recipients: Vec<MuxedAddress>]`
pub fn emit_recipient_guard_installed(
    e: &Env,
    smart_account: &Address,
    context_rule_id: u32,
    recipients: &Vec<MuxedAddress>,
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
pub struct RecipientGuardEntryAdded {
    #[topic]
    pub smart_account: Address,
    #[topic]
    pub context_rule_id: u32,
    pub recipient: MuxedAddress,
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
/// * topics - `["recipient_guard_entry_added", smart_account: Address,
///   context_rule_id: u32]`
/// * data - `[recipient: MuxedAddress]`
pub fn emit_recipient_guard_entry_added(
    e: &Env,
    smart_account: &Address,
    context_rule_id: u32,
    recipient: &MuxedAddress,
) {
    RecipientGuardEntryAdded {
        smart_account: smart_account.clone(),
        context_rule_id,
        recipient: recipient.clone(),
    }
    .publish(e);
}

/// Event emitted when a recipient is removed from the allowlist.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecipientGuardEntryRemoved {
    #[topic]
    pub smart_account: Address,
    #[topic]
    pub context_rule_id: u32,
    pub recipient: MuxedAddress,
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
/// * topics - `["recipient_guard_entry_removed", smart_account: Address,
///   context_rule_id: u32]`
/// * data - `[recipient: MuxedAddress]`
pub fn emit_recipient_guard_entry_removed(
    e: &Env,
    smart_account: &Address,
    context_rule_id: u32,
    recipient: &MuxedAddress,
) {
    RecipientGuardEntryRemoved {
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
pub fn get_recipients(e: &Env, context_rule_id: u32, smart_account: &Address) -> Vec<MuxedAddress> {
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

/// Admits only a transfer of the rule's token from the smart account to a
/// listed recipient.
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
/// * data - `[context: EnforcedContext, recipient: MuxedAddress, amount: i128]`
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
    if !recipients.contains(&to) {
        panic_with_error!(e, RecipientGuardError::RecipientNotAllowed)
    }

    emit_recipient_guard_enforced(
        e,
        smart_account,
        context_rule.id,
        &EnforcedContext::new(e, context),
        &to,
        amount,
    );
}

/// Installs the policy on a `CallContract` context rule with an initial
/// allowlist.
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
/// * [`RecipientGuardError::AlreadyInstalled`] - When the policy is already
///   installed for the smart account and context rule.
/// * [`RecipientGuardError::TooManyRecipients`] - When the allowlist has more
///   than [`MAX_RECIPIENTS`] entries.
/// * [`RecipientGuardError::RecipientAlreadyListed`] - When the allowlist holds
///   a duplicate entry.
/// * [`RecipientGuardError::NotAllowed`] - When an allowlist element does not
///   decode as a `MuxedAddress`.
///
/// # Events
///
/// * topics - `["recipient_guard_installed", smart_account: Address,
///   context_rule_id: u32]`
/// * data - `[recipients: Vec<MuxedAddress>]`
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

    if !matches!(context_rule.context_type, ContextRuleType::CallContract(_)) {
        panic_with_error!(e, RecipientGuardError::OnlyCallContractAllowed)
    }

    let key = RecipientGuardStorageKey::Recipients(smart_account.clone(), context_rule.id);
    if e.storage().persistent().has(&key) {
        panic_with_error!(e, RecipientGuardError::AlreadyInstalled)
    }

    if params.recipients.len() > MAX_RECIPIENTS {
        panic_with_error!(e, RecipientGuardError::TooManyRecipients)
    }
    let mut recipients = Vec::new(e);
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

/// Uninstalls the policy and removes the allowlist.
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

/// Adds a recipient to the allowlist of a smart account's context rule.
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
/// * topics - `["recipient_guard_entry_added", smart_account: Address,
///   context_rule_id: u32]`
/// * data - `[recipient: MuxedAddress]`
///
/// # Notes
///
/// * Authorization for `smart_account` is required.
pub fn add_recipient(
    e: &Env,
    recipient: &MuxedAddress,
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

    emit_recipient_guard_entry_added(e, smart_account, context_rule_id, recipient);
}

/// Removes a recipient from the allowlist of a smart account's context rule.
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
/// * topics - `["recipient_guard_entry_removed", smart_account: Address,
///   context_rule_id: u32]`
/// * data - `[recipient: MuxedAddress]`
///
/// # Notes
///
/// * Authorization for `smart_account` is required.
pub fn remove_recipient(
    e: &Env,
    recipient: &MuxedAddress,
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

    emit_recipient_guard_entry_removed(e, smart_account, context_rule_id, recipient);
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
