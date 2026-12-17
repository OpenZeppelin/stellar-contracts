//! # Simple Threshold Policy Module
//!
//! This policy implements basic threshold functionality where a minimum number
//! of signers must be present for authorization, with all signers having equal
//! weight.
//!
//! # Security Warning: Signer Set Divergence
//!
//! This policy stores a threshold value that is validated against the number of
//! signers in a ContextRule at installation and update time. However, the
//! policy is **NOT automatically notified** when signers are added or removed
//! from the ContextRule. This creates a state divergence that can lead to:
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
//! 3. **Update the threshold**, if necessary, with
//!    `SmartAccount::update_policy` before removing or after adding signers,
//!    ideally in the same transaction.
//!
//! Read [`get_epoch`] when building the update and include it as
//! `expected_epoch`. A successful update advances the epoch. Signer changes
//! alone leave it unchanged.
//!
//! **Failure to follow this process may result in permanent DoS or silent
//! security degradation.**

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

/// Event emitted when a simple threshold policy's configuration is replaced.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SimpleConfigUpdated {
    #[topic]
    pub smart_account: Address,
    #[topic]
    pub context_rule_id: u32,
    pub config: SimpleThresholdAccountParams,
    pub epoch: u32,
}

/// Emits the new configuration and epoch for a simple threshold policy.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `smart_account` - The address of the smart account.
/// * `context_rule_id` - The ID of the context rule.
/// * `config` - The new configuration.
/// * `epoch` - The epoch after the update.
///
/// # Events
///
/// * topics - `["simple_config_updated", smart_account: Address,
///   context_rule_id: u32]`
/// * data - `[config: SimpleThresholdAccountParams, epoch: u32]`
pub fn emit_simple_config_updated(
    e: &Env,
    smart_account: &Address,
    context_rule_id: u32,
    config: &SimpleThresholdAccountParams,
    epoch: u32,
) {
    SimpleConfigUpdated {
        smart_account: smart_account.clone(),
        context_rule_id,
        config: config.clone(),
        epoch,
    }
    .publish(e);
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
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SimpleThresholdAccountParams {
    /// The minimum number of signers required for authorization.
    pub threshold: u32,
}

/// Replacement configuration and expected epoch for the simple threshold
/// policy.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SimpleThresholdUpdateParams {
    /// The configuration that will replace the current one.
    pub config: SimpleThresholdAccountParams,
    /// The epoch read when the update was prepared.
    pub expected_epoch: u32,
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
    /// The expected epoch does not match the stored epoch.
    StaleEpoch = 3204,
    /// The epoch has reached its maximum value.
    MathOverflow = 3205,
}

/// Storage keys for simple threshold policy data.
#[contracttype]
pub enum SimpleThresholdStorageKey {
    AccountContext(Address, u32),
    /// Configuration epoch retained across uninstall and reinstall.
    Epoch(Address, u32),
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

/// Returns the configuration epoch for a smart account and context rule.
/// Returns zero when no epoch has been recorded, including legacy installs.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `context_rule_id` - The ID of the context rule.
/// * `smart_account` - The address of the smart account.
pub fn get_epoch(e: &Env, context_rule_id: u32, smart_account: &Address) -> u32 {
    let key = SimpleThresholdStorageKey::Epoch(smart_account.clone(), context_rule_id);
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
        .unwrap_or(0)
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

/// Replaces the simple threshold configuration at the expected epoch.
/// Requires authorization from the smart account.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `params` - The replacement configuration and the expected epoch.
/// * `context_rule` - The current context rule for this policy.
/// * `smart_account` - The address of the smart account.
///
/// # Errors
///
/// * [`SimpleThresholdError::SmartAccountNotInstalled`] - When the policy is
///   not installed on this rule.
/// * [`SimpleThresholdError::StaleEpoch`] - When the expected epoch differs
///   from the stored epoch.
/// * [`SimpleThresholdError::InvalidThreshold`] - When the threshold is zero or
///   exceeds the number of the rule's signers.
/// * [`SimpleThresholdError::MathOverflow`] - When the epoch overflows.
///
/// # Events
///
/// * topics - `["simple_config_updated", smart_account: Address,
///   context_rule_id: u32]`
/// * data - `[config: SimpleThresholdAccountParams, epoch: u32]`
///
/// # Security Warning
///
/// Route the update through
/// [`crate::smart_account::SmartAccount::update_policy`] to validate it against
/// the stored rule. A direct call uses the supplied rule.
pub fn update(
    e: &Env,
    params: &SimpleThresholdUpdateParams,
    context_rule: &ContextRule,
    smart_account: &Address,
) {
    smart_account.require_auth();

    let key = SimpleThresholdStorageKey::AccountContext(smart_account.clone(), context_rule.id);
    if !e.storage().persistent().has(&key) {
        panic_with_error!(e, SimpleThresholdError::SmartAccountNotInstalled)
    }
    e.storage().persistent().extend_ttl(
        &key,
        SIMPLE_THRESHOLD_TTL_THRESHOLD,
        SIMPLE_THRESHOLD_EXTEND_AMOUNT,
    );

    let current_epoch = get_epoch(e, context_rule.id, smart_account);
    if params.expected_epoch != current_epoch {
        panic_with_error!(e, SimpleThresholdError::StaleEpoch)
    }

    validate_config(e, params.config.threshold, context_rule);
    let epoch = advance_epoch(e, context_rule.id, smart_account, current_epoch);
    e.storage().persistent().set(&key, &params.config.threshold);
    emit_simple_config_updated(e, smart_account, context_rule.id, &params.config, epoch);
}

/// Installs the simple threshold policy on a smart account.
/// Requires authorization from the smart account.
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
/// * [`SimpleThresholdError::MathOverflow`] - When the epoch would overflow.
///
/// # Events
///
/// * topics - `["simple_installed", smart_account: Address]`
/// * data - `[context_rule_id: u32, threshold: u32]`
///
/// # Security Warning
///
/// After installation, the threshold is **NOT automatically updated** when
/// signers are added or removed from the ContextRule. Administrators must
/// use `SmartAccount::update_policy` before or after modifying the signer set
/// to avoid DoS or security degradation. See module-level documentation for
/// details.
pub fn install(
    e: &Env,
    params: &SimpleThresholdAccountParams,
    context_rule: &ContextRule,
    smart_account: &Address,
) {
    // Require authorization from the smart_account
    smart_account.require_auth();

    let key = SimpleThresholdStorageKey::AccountContext(smart_account.clone(), context_rule.id);
    if e.storage().persistent().has(&key) {
        panic_with_error!(e, SimpleThresholdError::AlreadyInstalled)
    }

    validate_config(e, params.threshold, context_rule);
    advance_epoch(e, context_rule.id, smart_account, get_epoch(e, context_rule.id, smart_account));
    e.storage().persistent().set(&key, &params.threshold);

    SimpleInstalled {
        smart_account: smart_account.clone(),
        context_rule_id: context_rule.id,
        threshold: params.threshold,
    }
    .publish(e);
}

/// Uninstalls the simple threshold policy from a smart account.
/// Removes the threshold and retains the epoch for future installations.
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

/// Validates the threshold against the current signers.
fn validate_config(e: &Env, threshold: u32, context_rule: &ContextRule) {
    if threshold == 0 || threshold > context_rule.signers.len() {
        panic_with_error!(e, SimpleThresholdError::InvalidThreshold)
    }
}

/// Stores and returns the next epoch, preserving monotonicity on overflow.
fn advance_epoch(e: &Env, context_rule_id: u32, smart_account: &Address, epoch: u32) -> u32 {
    let next_epoch = epoch
        .checked_add(1)
        .unwrap_or_else(|| panic_with_error!(e, SimpleThresholdError::MathOverflow));
    let key = SimpleThresholdStorageKey::Epoch(smart_account.clone(), context_rule_id);
    e.storage().persistent().set(&key, &next_epoch);
    next_epoch
}
