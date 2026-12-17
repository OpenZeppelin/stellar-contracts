//! # Weighted Threshold Policy Module
//!
//! This policy implements weighted multisig functionality where different
//! signers have different voting weights, and a minimum total weight threshold
//! must be reached for authorization.
//!
//! # Security Warning: Signer Set Divergence
//!
//! This policy stores signer weights and a threshold value that are validated
//! against the rule's signers at installation and update. Signer changes leave
//! the stored configuration unchanged. This creates a state divergence that
//! can lead to:
//!
//! ## Denial of Service
//!
//! If signers are removed from the ContextRule after policy installation, the
//! total available weight may fall below the stored threshold. This makes it
//! **impossible to meet the weight requirement**, permanently blocking any
//! actions governed by this policy until weights are manually updated.
//!
//! **Example:** A rule with signers A(100), B(75), C(50) and threshold=150.
//! If signer A is removed, only 125 weight remains, making the threshold of 150
//! impossible to reach.
//!
//! ## Unintentional Security Degradation
//!
//! If signers are added to the ContextRule after policy installation, but their
//! weights are not configured in the policy, they contribute 0 weight. This can
//! create confusion about the actual security level. Additionally, if weights
//! are later added for these signers without adjusting the threshold, the
//! security guarantee may silently weaken.
//!
//! **Example:** A 150-of-250 weighted multisig. If a new signer with weight 100
//! is added, it becomes 150-of-350, reducing the required approval from 60% to
//! 43% of total weight.
//!
//! ## Updating the Configuration
//!
//! Call `SmartAccount::update_policy` with the rule and policy IDs and the
//! complete new configuration. The smart account passes the current rule,
//! so the threshold is checked against the weights of its current signers.
//! Weights may be assigned in advance, but count only for signers on the rule.
//!
//! Read [`get_epoch`] when building a proposal and include that value as
//! `expected_epoch`. Each successful update advances the epoch.
//!
//! Lower the threshold before removing signers if their removal would make
//! it unreachable. Add signers before relying on their weights in a higher
//! threshold. Signer changes alone do not advance the epoch.
//!
//! ## Example Usage
//!
//! ```rust,ignore
//! // CEO: weight 100, CTO: weight 75, CFO: weight 75, Manager: weight 25
//! // Threshold: 150 (requires CEO + one other, or CTO + CFO)
//! WeightedThresholdAccountParams {
//!     signer_weights: soroban_sdk::map![&env, (ceo, 100), (cto, 75), (cfo, 75), (manager, 25)],
//!     threshold: 150,
//! }
//! ```

use soroban_sdk::{
    auth::Context, contracterror, contractevent, contracttype, panic_with_error, Address, Env, Map,
    Vec,
};

// re-export
use crate::{
    policies::{authenticated_signer_ids, EnforcedContext},
    smart_account::{ContextRule, Signer},
};

/// Event emitted when a weighted threshold policy is enforced.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WeightedEnforced {
    #[topic]
    pub smart_account: Address,
    #[topic]
    pub context_rule_id: u32,
    pub context: EnforcedContext,
    pub signer_ids: Vec<u32>,
}

/// Event emitted when a weighted threshold policy is installed.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WeightedInstalled {
    #[topic]
    pub smart_account: Address,
    pub context_rule_id: u32,
    pub threshold: u32,
    pub signer_weights: Map<Signer, u32>,
}

/// Event emitted when a weighted threshold policy's configuration is replaced.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WeightedConfigUpdated {
    #[topic]
    pub smart_account: Address,
    #[topic]
    pub context_rule_id: u32,
    pub config: WeightedThresholdAccountParams,
    pub epoch: u32,
}

/// Emits the new configuration and epoch for a weighted threshold policy.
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
/// * topics - `["weighted_config_updated", smart_account: Address,
///   context_rule_id: u32]`
/// * data - `[config: WeightedThresholdAccountParams, epoch: u32]`
pub fn emit_weighted_config_updated(
    e: &Env,
    smart_account: &Address,
    context_rule_id: u32,
    config: &WeightedThresholdAccountParams,
    epoch: u32,
) {
    WeightedConfigUpdated {
        smart_account: smart_account.clone(),
        context_rule_id,
        config: config.clone(),
        epoch,
    }
    .publish(e);
}

/// Event emitted when a weighted threshold policy is uninstalled.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WeightedUninstalled {
    #[topic]
    pub smart_account: Address,
    pub context_rule_id: u32,
}

/// Installation parameters for the weighted threshold policy.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WeightedThresholdAccountParams {
    /// Mapping of signers to their respective weights.
    pub signer_weights: Map<Signer, u32>,
    /// The minimum total weight required for authorization.
    pub threshold: u32,
}

/// Replacement configuration and expected epoch for the weighted threshold
/// policy.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WeightedThresholdUpdateParams {
    /// The configuration that will replace the current one.
    pub config: WeightedThresholdAccountParams,
    /// The epoch read when the update was prepared.
    pub expected_epoch: u32,
}

/// Error codes for weighted threshold policy operations.
#[contracterror]
#[derive(Copy, Clone, Debug, PartialEq)]
#[repr(u32)]
pub enum WeightedThresholdError {
    /// The smart account does not have a weighted threshold policy installed.
    SmartAccountNotInstalled = 3210,
    /// The threshold value is invalid.
    InvalidThreshold = 3211,
    /// A mathematical operation would overflow.
    MathOverflow = 3212,
    /// The transaction is not allowed by this policy.
    NotAllowed = 3213,
    /// The context rule for the smart account has been already installed.
    AlreadyInstalled = 3214,
    /// The expected epoch does not match the stored epoch.
    StaleEpoch = 3215,
}

/// Storage keys for weighted threshold policy data.
#[contracttype]
pub enum WeightedThresholdStorageKey {
    /// Storage key for the threshold value and signer weights of a smart
    /// account context rule. Maps to a `WeightedThresholdAccountParams`
    /// containing threshold and signer weights.
    AccountContext(Address, u32),
    /// Configuration epoch retained across uninstall and reinstall.
    Epoch(Address, u32),
}

// ################## CONSTANTS ##################

const DAY_IN_LEDGERS: u32 = 17280;
pub const WEIGHTED_THRESHOLD_EXTEND_AMOUNT: u32 = 30 * DAY_IN_LEDGERS;
pub const WEIGHTED_THRESHOLD_TTL_THRESHOLD: u32 = WEIGHTED_THRESHOLD_EXTEND_AMOUNT - DAY_IN_LEDGERS;

// ################## QUERY STATE ##################

/// Retrieves the threshold value for a smart account's weighted threshold
/// policy.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `context_rule_id` - The context rule ID for this policy.
/// * `smart_account` - The address of the smart account.
///
/// # Errors
///
/// * [`WeightedThresholdError::SmartAccountNotInstalled`] - When the smart
///   account does not have a weighted threshold policy installed.
pub fn get_threshold(e: &Env, context_rule_id: u32, smart_account: &Address) -> u32 {
    let key = WeightedThresholdStorageKey::AccountContext(smart_account.clone(), context_rule_id);
    let params: Option<WeightedThresholdAccountParams> =
        e.storage().persistent().get(&key).inspect(|_| {
            e.storage().persistent().extend_ttl(
                &key,
                WEIGHTED_THRESHOLD_TTL_THRESHOLD,
                WEIGHTED_THRESHOLD_EXTEND_AMOUNT,
            );
        });

    params
        .map(|p| p.threshold)
        .unwrap_or_else(|| panic_with_error!(e, WeightedThresholdError::SmartAccountNotInstalled))
}

/// Retrieves the signer weights mapping for a smart account's weighted
/// threshold policy. Returns a map of signers to their respective weights.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `context_rule` - The context rule for this policy.
/// * `smart_account` - The address of the smart account.
///
/// # Errors
///
/// * [`WeightedThresholdError::SmartAccountNotInstalled`] - When the smart
///   account does not have a weighted threshold policy installed.
pub fn get_signer_weights(
    e: &Env,
    context_rule: &ContextRule,
    smart_account: &Address,
) -> Map<Signer, u32> {
    let key = WeightedThresholdStorageKey::AccountContext(smart_account.clone(), context_rule.id);
    let params: Option<WeightedThresholdAccountParams> =
        e.storage().persistent().get(&key).inspect(|_| {
            e.storage().persistent().extend_ttl(
                &key,
                WEIGHTED_THRESHOLD_TTL_THRESHOLD,
                WEIGHTED_THRESHOLD_EXTEND_AMOUNT,
            );
        });

    params
        .map(|p| p.signer_weights)
        .unwrap_or_else(|| panic_with_error!(e, WeightedThresholdError::SmartAccountNotInstalled))
}

/// Calculates the total weight of the provided signers based on the smart
/// account's weighted threshold policy configuration. Returns the total weight
/// of all valid signers. Signers not in the policy configuration are ignored.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `signers` - The list of signers to calculate weight for.
/// * `context_rule` - The context rule for this policy.
/// * `smart_account` - The address of the smart account.
///
/// # Errors
///
/// * [`WeightedThresholdError::MathOverflow`] - When the total weight
///   calculation would overflow.
/// * [`WeightedThresholdError::SmartAccountNotInstalled`] - When the smart
///   account does not have a weighted threshold policy installed.
pub fn calculate_weight(
    e: &Env,
    signers: &Vec<Signer>,
    context_rule: &ContextRule,
    smart_account: &Address,
) -> u32 {
    let signer_weights = get_signer_weights(e, context_rule, smart_account);
    sum_signer_weights(e, signers, &signer_weights)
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
    let key = WeightedThresholdStorageKey::Epoch(smart_account.clone(), context_rule_id);
    e.storage()
        .persistent()
        .get(&key)
        .inspect(|_| {
            e.storage().persistent().extend_ttl(
                &key,
                WEIGHTED_THRESHOLD_TTL_THRESHOLD,
                WEIGHTED_THRESHOLD_EXTEND_AMOUNT,
            );
        })
        .unwrap_or(0)
}

// ################## CHANGE STATE ##################

/// Enforces the weighted threshold policy if the weight requirements are met.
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
/// * [`WeightedThresholdError::SmartAccountNotInstalled`] - When the smart
///   account does not have a weighted threshold policy installed.
/// * [`WeightedThresholdError::NotAllowed`] - When the weight threshold is not
///   met.
///
/// # Events
///
/// * topics - `["weighted_enforced", smart_account: Address, context_rule_id:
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

    let key = WeightedThresholdStorageKey::AccountContext(smart_account.clone(), context_rule.id);
    let params: WeightedThresholdAccountParams =
        e.storage().persistent().get(&key).unwrap_or_else(|| {
            panic_with_error!(e, WeightedThresholdError::SmartAccountNotInstalled)
        });

    let total_weight = calculate_weight(e, authenticated_signers, context_rule, smart_account);

    if total_weight >= params.threshold {
        // emit event
        WeightedEnforced {
            smart_account: smart_account.clone(),
            context_rule_id: context_rule.id,
            context: EnforcedContext::new(e, context),
            signer_ids: authenticated_signer_ids(e, authenticated_signers, context_rule),
        }
        .publish(e);
    } else {
        panic_with_error!(e, WeightedThresholdError::NotAllowed)
    }
}

/// Replaces the weighted threshold configuration at the expected epoch.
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
/// * [`WeightedThresholdError::SmartAccountNotInstalled`] - When the policy is
///   not installed on this rule.
/// * [`WeightedThresholdError::StaleEpoch`] - When the expected epoch differs
///   from the stored epoch.
/// * [`WeightedThresholdError::InvalidThreshold`] - When the threshold is zero
///   or exceeds the combined weight of the rule's signers.
/// * [`WeightedThresholdError::MathOverflow`] - When the epoch or the sum of
///   signer weights overflows.
///
/// # Events
///
/// * topics - `["weighted_config_updated", smart_account: Address,
///   context_rule_id: u32]`
/// * data - `[config: WeightedThresholdAccountParams, epoch: u32]`
///
/// # Security Warning
///
/// Route the update through
/// [`crate::smart_account::SmartAccount::update_policy`] to validate it against
/// the stored rule. A direct call uses the supplied rule.
pub fn update(
    e: &Env,
    params: &WeightedThresholdUpdateParams,
    context_rule: &ContextRule,
    smart_account: &Address,
) {
    smart_account.require_auth();

    let key = WeightedThresholdStorageKey::AccountContext(smart_account.clone(), context_rule.id);
    if !e.storage().persistent().has(&key) {
        panic_with_error!(e, WeightedThresholdError::SmartAccountNotInstalled)
    }
    e.storage().persistent().extend_ttl(
        &key,
        WEIGHTED_THRESHOLD_TTL_THRESHOLD,
        WEIGHTED_THRESHOLD_EXTEND_AMOUNT,
    );

    let current_epoch = get_epoch(e, context_rule.id, smart_account);
    if params.expected_epoch != current_epoch {
        panic_with_error!(e, WeightedThresholdError::StaleEpoch)
    }

    validate_config(e, &params.config, context_rule);
    let epoch = advance_epoch(e, context_rule.id, smart_account, current_epoch);
    e.storage().persistent().set(&key, &params.config);
    emit_weighted_config_updated(e, smart_account, context_rule.id, &params.config, epoch);
}

/// Installs the weighted threshold policy on a smart account.
/// Requires authorization from the smart account.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `params` - Installation parameters containing signer weights and
///   threshold.
/// * `context_rule` - The context rule for this policy.
/// * `smart_account` - The address of the smart account.
///
/// # Errors
///
/// * [`WeightedThresholdError::InvalidThreshold`] - When threshold is 0 or
///   exceeds the total weight of the context rule's signers.
/// * [`WeightedThresholdError::MathOverflow`] - When the total weight
///   calculation or epoch would overflow.
/// * [`WeightedThresholdError::AlreadyInstalled`] - When policy was already
///   installed for a given smart account and context rule.
///
/// # Events
///
/// * topics - `["weighted_installed", smart_account: Address]`
/// * data - `[context_rule_id: u32, threshold: u32, signer_weights: Map<Signer,
///   u32>]`
///
/// # Security Warning
///
/// After installation, signer weights and threshold are **NOT automatically
/// updated** when signers are added or removed from the ContextRule.
/// Administrators must use `SmartAccount::update_policy` when modifying the
/// signer set to avoid DoS or security degradation. See module-level
/// documentation for details.
pub fn install(
    e: &Env,
    params: &WeightedThresholdAccountParams,
    context_rule: &ContextRule,
    smart_account: &Address,
) {
    // Require authorization from the smart_account
    smart_account.require_auth();

    let key = WeightedThresholdStorageKey::AccountContext(smart_account.clone(), context_rule.id);

    if e.storage().persistent().has(&key) {
        panic_with_error!(e, WeightedThresholdError::AlreadyInstalled)
    }

    validate_config(e, params, context_rule);
    advance_epoch(e, context_rule.id, smart_account, get_epoch(e, context_rule.id, smart_account));
    e.storage().persistent().set(&key, params);

    WeightedInstalled {
        smart_account: smart_account.clone(),
        context_rule_id: context_rule.id,
        threshold: params.threshold,
        signer_weights: params.signer_weights.clone(),
    }
    .publish(e);
}

/// Uninstalls the weighted threshold policy from a smart account.
/// Removes the configuration and retains the epoch for future installations.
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
/// * [`WeightedThresholdError::SmartAccountNotInstalled`] - When the policy is
///   not installed for the given smart account and context rule.
///
/// # Events
///
/// * topics - `["weighted_uninstalled", smart_account: Address]`
/// * data - `[context_rule_id: u32]`
pub fn uninstall(e: &Env, context_rule: &ContextRule, smart_account: &Address) {
    // Require authorization from the smart_account
    smart_account.require_auth();

    let key = WeightedThresholdStorageKey::AccountContext(smart_account.clone(), context_rule.id);

    if !e.storage().persistent().has(&key) {
        panic_with_error!(e, WeightedThresholdError::SmartAccountNotInstalled)
    }

    e.storage().persistent().remove(&key);

    WeightedUninstalled { smart_account: smart_account.clone(), context_rule_id: context_rule.id }
        .publish(e);
}

/// Validates weight bounds and threshold reachability for the current rule.
fn validate_config(e: &Env, params: &WeightedThresholdAccountParams, context_rule: &ContextRule) {
    validate_total_weight(e, &params.signer_weights);

    let total_weight = sum_signer_weights(e, &context_rule.signers, &params.signer_weights);

    if params.threshold == 0 || params.threshold > total_weight {
        panic_with_error!(e, WeightedThresholdError::InvalidThreshold);
    }
}

/// Helper to sum the weights of the given signers. Signers without a weight in
/// `signer_weights` are skipped.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `signers` - The signers whose weights are summed.
/// * `signer_weights` - Map of signers to their weights.
///
/// # Errors
///
/// * [`WeightedThresholdError::MathOverflow`] - When the total weight
///   calculation would overflow.
fn sum_signer_weights(e: &Env, signers: &Vec<Signer>, signer_weights: &Map<Signer, u32>) -> u32 {
    let mut total_weight: u32 = 0;
    for signer in signers.iter() {
        if let Some(weight) = signer_weights.get(signer) {
            total_weight = total_weight
                .checked_add(weight)
                .unwrap_or_else(|| panic_with_error!(e, WeightedThresholdError::MathOverflow));
        }
    }
    total_weight
}

/// Helper to ensure the sum of all weights in `signer_weights` fits in a `u32`,
/// which keeps the weights of any set of distinct signers summable.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `signer_weights` - Map of signers to their weights.
///
/// # Errors
///
/// * [`WeightedThresholdError::MathOverflow`] - When the sum of all weights
///   would overflow.
fn validate_total_weight(e: &Env, signer_weights: &Map<Signer, u32>) {
    let total_weight =
        signer_weights.values().iter().try_fold(0u32, |total, weight| total.checked_add(weight));

    if total_weight.is_none() {
        panic_with_error!(e, WeightedThresholdError::MathOverflow)
    }
}

/// Stores and returns the next epoch, preserving monotonicity on overflow.
fn advance_epoch(e: &Env, context_rule_id: u32, smart_account: &Address, epoch: u32) -> u32 {
    let next_epoch = epoch
        .checked_add(1)
        .unwrap_or_else(|| panic_with_error!(e, WeightedThresholdError::MathOverflow));
    let key = WeightedThresholdStorageKey::Epoch(smart_account.clone(), context_rule_id);
    e.storage().persistent().set(&key, &next_epoch);
    next_epoch
}
