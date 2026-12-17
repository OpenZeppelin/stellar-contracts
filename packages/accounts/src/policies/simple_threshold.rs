//! # Simple Threshold Policy Module
//!
//! This policy implements basic threshold functionality where a minimum number
//! of signers must be present for authorization, with all signers having equal
//! weight.
//!
//! # Security Warning: Signer Set Divergence
//!
//! This policy stores a threshold value that is validated against the number of
//! signers in a ContextRule at installation time. However, the policy is **NOT
//! automatically notified** when signers are added or removed from the
//! ContextRule. This creates a state divergence that can lead to:
//!
//! ## Denial of Service
//!
//! If signers are removed from the ContextRule after policy installation, the
//! total number of signers may fall below the stored threshold. This makes it
//! **impossible to meet the signature requirement**, permanently blocking any
//! actions governed by this policy until the threshold is manually updated.
//!
//! **Example:** A rule with 5 signers and threshold=5 (strict 5-of-5 multisig).
//! If 2 signers are removed, only 3 signers remain, making it impossible to
//! reach the threshold of 5.
//!
//! ## Unintentional Security Degradation
//!
//! If signers are added to the ContextRule after policy installation, the
//! security guarantee silently weakens without any explicit warning. A strict
//! N-of-N multisig becomes an N-of-(N+M) multisig, creating a false sense of
//! security.
//!
//! **Example:** A rule with 3 signers and threshold=3 (strict 3-of-3 multisig).
//! If 2 signers are added, it becomes a 3-of-5 multisig, meaning only 60% of
//! signers are required instead of 100%.
//!
//! ## Required Administrator Actions
//!
//! When modifying signers in a ContextRule with this policy:
//!
//! 1. **Review the current threshold** using `get_threshold()`
//! 2. **Calculate the new threshold** based on the desired security level
//! 3. **Update the threshold**, if necessary, with `set_threshold()` BEFORE
//!    removing or AFTER adding signers, ideally in the same transaction
//!
//! **Failure to follow this process may result in permanent DoS or silent
//! security degradation.**
//!
//! ## Unverified ContextRule Argument
//!
//! `set_threshold()` takes the ContextRule as an argument and does not check it
//! against the rule stored on the smart account. Reading it from the smart
//! account would re-enter the account whenever the call comes through its
//! execution entry point. A `context_rule` that still lists a signer already
//! removed from the smart account counts that signer, so a threshold the
//! remaining signers cannot reach passes validation. The `context_rule` must be
//! read from the smart account when the call is built, and a call prepared
//! earlier must be discarded once the signer set changes.
//!
//! # Security Warning: Rules on This Policy Contract
//!
//! `set_threshold()`, `install()` and `uninstall()` change the entry of the
//! rule that the `context_rule` argument names, and require only the smart
//! account's authorization, which any rule admitting calls on this policy
//! contract can give. Such a rule controls the threshold of every rule of the
//! smart account that uses this policy, including an admin rule that does: it
//! can lower the threshold so that one signer acts alone, raise it above the
//! rule's signer count, or remove the entry so that every authorization through
//! that rule fails. It must be as strict as the admin rule.

use soroban_sdk::{
    auth::Context, contracterror, contractevent, contracttype, panic_with_error, Address, Env, Vec,
};

// re-export
pub use crate::smart_account::Signer;
use crate::{
    policies::{authenticated_signer_ids, EnforcedContext},
    smart_account::ContextRule,
};

/// Event emitted when a simple threshold policy is enforced.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SimpleEnforced {
    #[topic]
    pub smart_account: Address,
    #[topic]
    pub context_rule_id: u32,
    pub context: EnforcedContext,
    pub signer_ids: Vec<u32>,
}

/// Event emitted when a simple threshold policy is installed.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SimpleInstalled {
    #[topic]
    pub smart_account: Address,
    pub context_rule_id: u32,
    pub threshold: u32,
}

/// Event emitted when the threshold of a simple threshold policy is changed.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SimpleThresholdChanged {
    #[topic]
    pub smart_account: Address,
    pub context_rule_id: u32,
    pub threshold: u32,
}

/// Event emitted when a simple threshold policy is uninstalled.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SimpleUninstalled {
    #[topic]
    pub smart_account: Address,
    pub context_rule_id: u32,
}

/// Installation parameters for the simple threshold policy.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct SimpleThresholdAccountParams {
    /// The minimum number of signers required for authorization.
    pub threshold: u32,
}

/// Error codes for simple threshold policy operations.
#[contracterror]
#[derive(Copy, Clone, Debug, PartialEq)]
#[repr(u32)]
pub enum SimpleThresholdError {
    /// The smart account does not have a simple threshold policy installed.
    SmartAccountNotInstalled = 3200,
    /// When threshold is 0 or exceeds the number of available signers.
    InvalidThreshold = 3201,
    /// The transaction is not allowed by this policy.
    NotAllowed = 3202,
    /// The context rule for the smart account has been already installed.
    AlreadyInstalled = 3203,
}

/// Storage keys for simple threshold policy data.
#[contracttype]
pub enum SimpleThresholdStorageKey {
    AccountContext(Address, u32),
}

// ################## CONSTANTS ##################

const DAY_IN_LEDGERS: u32 = 17280;
pub const SIMPLE_THRESHOLD_EXTEND_AMOUNT: u32 = 30 * DAY_IN_LEDGERS;
pub const SIMPLE_THRESHOLD_TTL_THRESHOLD: u32 = SIMPLE_THRESHOLD_EXTEND_AMOUNT - DAY_IN_LEDGERS;

// ################## QUERY STATE ##################

/// Retrieves the threshold value for a smart account's simple threshold policy.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `context_rule_id` - The context rule ID for this policy.
/// * `smart_account` - The address of the smart account.
///
/// # Errors
///
/// * [`SimpleThresholdError::SmartAccountNotInstalled`] - When the smart
///   account does not have a simple threshold policy installed.
pub fn get_threshold(e: &Env, context_rule_id: u32, smart_account: &Address) -> u32 {
    let key = SimpleThresholdStorageKey::AccountContext(smart_account.clone(), context_rule_id);
    e.storage()
        .persistent()
        .get(&key)
        .inspect(|_| {
            e.storage().persistent().extend_ttl(
                &key,
                SIMPLE_THRESHOLD_TTL_THRESHOLD,
                SIMPLE_THRESHOLD_EXTEND_AMOUNT,
            );
        })
        .unwrap_or_else(|| panic_with_error!(e, SimpleThresholdError::SmartAccountNotInstalled))
}

// ################## CHANGE STATE ##################

/// Enforces the simple threshold policy if the threshold requirements are met.
/// Requires authorization from the smart account.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `context` - The authorization context.
/// * `authenticated_signers` - The list of authenticated signers.
/// * `context_rule` - The context rule for this policy. The enforcement event
///   carries the IDs of the authenticated signers, taken from its `signer_ids`.
/// * `smart_account` - The address of the smart account.
///
/// # Errors
///
/// * [`SimpleThresholdError::SmartAccountNotInstalled`] - When the smart
///   account does not have a simple threshold policy installed.
/// * [`SimpleThresholdError::NotAllowed`] - When threshold is not met.
///
/// # Events
///
/// * topics - `["simple_enforced", smart_account: Address, context_rule_id:
///   u32]`
/// * data - `[context: EnforcedContext, signer_ids: Vec<u32>]`
pub fn enforce(
    e: &Env,
    context: &Context,
    authenticated_signers: &Vec<Signer>,
    context_rule: &ContextRule,
    smart_account: &Address,
) {
    // Require authorization from the smart_account
    smart_account.require_auth();

    let threshold = get_threshold(e, context_rule.id, smart_account);

    if authenticated_signers.len() >= threshold {
        // emit event
        SimpleEnforced {
            smart_account: smart_account.clone(),
            context_rule_id: context_rule.id,
            context: EnforcedContext::new(e, context),
            signer_ids: authenticated_signer_ids(e, authenticated_signers, context_rule),
        }
        .publish(e);
    } else {
        panic_with_error!(e, SimpleThresholdError::NotAllowed)
    }
}

/// Sets the threshold value for a smart account's simple threshold policy.
/// Requires authorization from the smart account.
///
/// # Security Warning
///
/// **ALWAYS call this function BEFORE removing and AFTER adding signers** from
/// the ContextRule to maintain the desired security level and avoid DoS or
/// security degradation.
///
/// `context_rule` is not checked against the rule stored on the smart account.
/// See the module-level "Unverified ContextRule Argument" section for details.
///
/// Any rule admitting calls on this policy contract can set the threshold of
/// every rule of the smart account that uses this policy. See the module-level
/// "Security Warning: Rules on This Policy Contract" section for details.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `threshold` - The minimum number of signers required for authorization.
/// * `context_rule` - The context rule for this policy. The threshold is
///   checked against its signers, so it must match the context rule stored on
///   the smart account.
/// * `smart_account` - The address of the smart account.
///
/// # Errors
///
/// * [`SimpleThresholdError::InvalidThreshold`] - When threshold is 0 or
///   exceeds the total number of signers.
///
/// # Events
///
/// * topics - `["simple_threshold_changed", smart_account: Address]`
/// * data - `[context_rule_id: u32, threshold: u32]`
pub fn set_threshold(e: &Env, threshold: u32, context_rule: &ContextRule, smart_account: &Address) {
    // Require authorization from the smart_account
    smart_account.require_auth();

    validate_and_set_threshold(e, threshold, context_rule, smart_account);

    SimpleThresholdChanged {
        smart_account: smart_account.clone(),
        context_rule_id: context_rule.id,
        threshold,
    }
    .publish(e);
}

/// Installs the simple threshold policy on a smart account.
/// Requires authorization from the smart account.
///
/// # Security Warning
///
/// After installation, the threshold is **NOT automatically updated** when
/// signers are added or removed from the ContextRule. Administrators must
/// manually call `set_threshold()` before or after modifying the signer set to
/// avoid DoS or security degradation. See module-level documentation for
/// details.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `params` - Installation parameters containing the threshold.
/// * `context_rule` - The context rule for this policy.
/// * `smart_account` - The address of the smart account.
///
/// # Errors
///
/// * [`SimpleThresholdError::InvalidThreshold`] - When threshold is 0 or
///   exceeds the total number of signers in the context rule.
/// * [`SimpleThresholdError::AlreadyInstalled`] - When policy was already
///   installed for a given smart account and context rule.
///
/// # Events
///
/// * topics - `["simple_installed", smart_account: Address]`
/// * data - `[context_rule_id: u32, threshold: u32]`
pub fn install(
    e: &Env,
    params: &SimpleThresholdAccountParams,
    context_rule: &ContextRule,
    smart_account: &Address,
) {
    // Require authorization from the smart_account
    smart_account.require_auth();

    if e.storage()
        .persistent()
        .has(&SimpleThresholdStorageKey::AccountContext(smart_account.clone(), context_rule.id))
    {
        panic_with_error!(e, SimpleThresholdError::AlreadyInstalled)
    }

    validate_and_set_threshold(e, params.threshold, context_rule, smart_account);

    SimpleInstalled {
        smart_account: smart_account.clone(),
        context_rule_id: context_rule.id,
        threshold: params.threshold,
    }
    .publish(e);
}

/// Uninstalls the simple threshold policy from a smart account.
/// Removes all stored threshold data for the account and context rule.
/// Requires authorization from the smart account.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `context_rule` - The context rule for this policy.
/// * `smart_account` - The address of the smart account.
///
/// # Errors
///
/// * [`SimpleThresholdError::SmartAccountNotInstalled`] - When the policy is
///   not installed for the given smart account and context rule.
///
/// # Events
///
/// * topics - `["simple_uninstalled", smart_account: Address]`
/// * data - `[context_rule_id: u32]`
pub fn uninstall(e: &Env, context_rule: &ContextRule, smart_account: &Address) {
    // Require authorization from the smart_account
    smart_account.require_auth();

    let key = SimpleThresholdStorageKey::AccountContext(smart_account.clone(), context_rule.id);

    if !e.storage().persistent().has(&key) {
        panic_with_error!(e, SimpleThresholdError::SmartAccountNotInstalled)
    }

    e.storage().persistent().remove(&key);

    SimpleUninstalled { smart_account: smart_account.clone(), context_rule_id: context_rule.id }
        .publish(e);
}

/// Internal function that validates and sets the threshold.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `threshold` - The minimum number of signers required for authorization.
/// * `context_rule` - The context rule for this policy.
/// * `smart_account` - The address of the smart account.
///
/// # Errors
///
/// * [`SimpleThresholdError::InvalidThreshold`] - When threshold is 0 or
///   exceeds the total number of signers.
fn validate_and_set_threshold(
    e: &Env,
    threshold: u32,
    context_rule: &ContextRule,
    smart_account: &Address,
) {
    if threshold == 0 || threshold > context_rule.signers.len() {
        panic_with_error!(e, SimpleThresholdError::InvalidThreshold)
    }

    e.storage().persistent().set(
        &SimpleThresholdStorageKey::AccountContext(smart_account.clone(), context_rule.id),
        &threshold,
    );
}
