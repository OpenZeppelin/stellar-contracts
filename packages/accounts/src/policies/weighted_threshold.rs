//! # Weighted Threshold Policy Module
//!
//! This policy implements weighted multisig functionality where different
//! signers have different voting weights, and a minimum total weight threshold
//! must be reached for authorization. `install()` rejects a signer weight of 0.
//!
//! # Security Warning: Signer Set Divergence
//!
//! This policy stores signer weights and a threshold value that are validated
//! at installation time. However, the policy is **NOT automatically notified**
//! when signers are added or removed from the parent ContextRule. This creates
//! a state divergence that can lead to:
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
//! ## Required Administrator Actions
//!
//! When modifying signers in a ContextRule with this policy:
//!
//! 1. **Review current weights** using `get_signer_weights()` and threshold
//!    using `get_threshold()`
//! 2. **Before removing signers or reducing weight**: Lower the threshold using
//!    `set_threshold()` first, then reduce weights using `set_signer_weight()`,
//!    so the threshold remains achievable; set a removed signer's weight to 0
//!    so the policy drops its entry
//! 3. **After adding signers**: Set weights for new signers using
//!    `set_signer_weight()` and adjust the threshold if needed to maintain the
//!    security level
//!
//! ## Required Operation Ordering
//!
//! Both `set_threshold()` and `set_signer_weight()` enforce the invariant
//! `threshold <= total signer weight` on **every individual call**, where the
//! total signer weight sums only the weights of the signers in the
//! `context_rule` passed to the call. Weights assigned to other signers are
//! stored but do not count until those signers join the ContextRule. The sum
//! of all stored weights, including those of other signers, must fit in a
//! `u32`. Because each call is validated in isolation, reconfiguration is
//! order-sensitive:
//!
//! - **When adding weight and raising the threshold**: call
//!   `set_signer_weight()` **first** to increase the total weight, then
//!   `set_threshold()`. Raising the threshold first reverts if the new
//!   threshold exceeds the current total weight.
//! - **When removing a signer or reducing weight**: call `set_threshold()`
//!   **first** to lower the threshold, then `set_signer_weight()`. Reducing the
//!   weight first reverts if it drops the total weight below the current
//!   threshold.
//!
//! A call reverts with [`WeightedThresholdError::InvalidThreshold`] (error
//! 3211) whenever it would leave `threshold > total signer weight`. A
//! wrong-order sequence therefore fails at the first step whose intermediate
//! state violates that invariant.
//!
//! **Failure to keep weights and threshold in sync with the ContextRule's
//! signer set may result in permanent DoS or silent security degradation.
//! Performing the updates in the wrong order additionally risks an
//! `InvalidThreshold` revert mid-sequence.**
//!
//! ## Unverified ContextRule Argument
//!
//! `set_threshold()` and `set_signer_weight()` take the ContextRule as an
//! argument and do not check it against the rule stored on the smart account.
//! A `context_rule` that still lists a signer already removed from the smart
//! account counts that signer's weight, so a threshold the remaining signers
//! cannot reach passes validation. The `context_rule` must be read from the
//! smart account when the call is built, and a call prepared earlier must be
//! discarded once the signer set changes.
//!
//! ## Example Usage
//!
//! ```rust,ignore
//! // CEO: weight 100, CTO: weight 75, CFO: weight 75, Manager: weight 25
//! // Threshold: 150 (requires CEO + one other, or CTO + CFO)
//! WeightedThresholdInstallParams {
//!     signer_weights: [(ceo_addr, 100), (cto_addr, 75), (cfo_addr, 75), (manager_addr, 25)],
//!     threshold: 150,
//! }
//! ```
//!
//! # Security Warning: Rules on This Policy Contract
//!
//! `set_threshold()`, `set_signer_weight()`, `install()` and `uninstall()`
//! change the entry of the rule that the `context_rule` argument names, and
//! require only the smart account's authorization, which any rule admitting
//! calls on this policy contract (a `Default` rule, or a `CallContract` rule
//! for this policy contract) can give. Such a rule controls the weights and
//! threshold of every rule of the smart account that uses this policy,
//! including an admin rule that does: it can give one signer enough weight to
//! meet the threshold alone, raise the threshold above the rule's total weight,
//! or remove the entry so that every authorization through that rule fails. It
//! must be as strict as the admin rule.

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

/// Event emitted when the threshold of a weighted threshold policy is changed.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WeightedThresholdChanged {
    #[topic]
    pub smart_account: Address,
    pub context_rule_id: u32,
    pub threshold: u32,
}

/// Event emitted when a signer weight is changed in a weighted threshold
/// policy.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WeightedSignerWeightChanged {
    #[topic]
    pub smart_account: Address,
    pub context_rule_id: u32,
    pub signer: Signer,
    pub weight: u32,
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
#[derive(Clone, Debug, PartialEq)]
pub struct WeightedThresholdAccountParams {
    /// Mapping of signers to their respective weights, each greater than 0.
    pub signer_weights: Map<Signer, u32>,
    /// The minimum total weight required for authorization.
    pub threshold: u32,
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
    /// A signer weight is 0.
    InvalidWeight = 3215,
}

/// Storage keys for weighted threshold policy data.
#[contracttype]
pub enum WeightedThresholdStorageKey {
    /// Storage key for the threshold value and signer weights of a smart
    /// account context rule. Maps to a `WeightedThresholdAccountParams`
    /// containing threshold and signer weights.
    AccountContext(Address, u32),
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

/// Sets the threshold value for a smart account's weighted threshold policy.
/// Requires authorization from the smart account.
///
/// # Security Warning
///
/// **Call this function when modifying the signer set** to maintain the desired
/// security level and avoid DoS or security degradation. Update BEFORE removing
/// signers to ensure the threshold remains achievable, or AFTER adding signers
/// to maintain the intended approval percentage.
///
/// The new threshold must not exceed the current total signer weight, so when
/// raising the threshold and adding weight, call `set_signer_weight()` first.
/// See the module-level "Required Operation Ordering" section for details.
///
/// `context_rule` is not checked against the rule stored on the smart account.
/// See the module-level "Unverified ContextRule Argument" section for details.
///
/// A `Default` rule, or a `CallContract` rule for this policy contract, can set
/// the threshold of every rule of the smart account that uses this policy. See
/// the module-level "Security Warning: Rules on This Policy Contract" section
/// for details.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `threshold` - The minimum total weight required for authorization.
/// * `context_rule` - The context rule for this policy. The threshold is
///   checked against its signers, so it must match the context rule stored on
///   the smart account.
/// * `smart_account` - The address of the smart account.
///
/// # Errors
///
/// * [`WeightedThresholdError::InvalidThreshold`] - When threshold is 0, or
///   when it exceeds the total weight of the context rule's signers.
/// * [`WeightedThresholdError::MathOverflow`] - When the total weight
///   calculation would overflow.
/// * [`WeightedThresholdError::SmartAccountNotInstalled`] - When the policy is
///   not installed.
///
/// # Events
///
/// * topics - `["weighted_threshold_changed", smart_account: Address]`
/// * data - `[context_rule_id: u32, threshold: u32]`
pub fn set_threshold(e: &Env, threshold: u32, context_rule: &ContextRule, smart_account: &Address) {
    // Require authorization from the smart_account
    smart_account.require_auth();

    if threshold == 0 {
        panic_with_error!(e, WeightedThresholdError::InvalidThreshold)
    }

    let key = WeightedThresholdStorageKey::AccountContext(smart_account.clone(), context_rule.id);
    let mut params: WeightedThresholdAccountParams =
        e.storage().persistent().get(&key).unwrap_or_else(|| {
            panic_with_error!(e, WeightedThresholdError::SmartAccountNotInstalled)
        });

    params.threshold = threshold;

    // Check if threshold is reachable with current signer weights
    let total_weight = sum_signer_weights(e, &context_rule.signers, &params.signer_weights);

    if threshold > total_weight {
        panic_with_error!(e, WeightedThresholdError::InvalidThreshold);
    }

    e.storage().persistent().set(&key, &params);

    WeightedThresholdChanged {
        smart_account: smart_account.clone(),
        context_rule_id: context_rule.id,
        threshold,
    }
    .publish(e);
}

/// Sets the weight for a specific signer in the weighted threshold policy, or
/// removes the signer from the policy's signer weights when the weight is 0.
/// Requires authorization from the smart account.
///
/// # Security Warning
///
/// **Call this function AFTER adding new signers** to the ContextRule to assign
/// them appropriate weights. Signers without configured weights contribute 0
/// weight, which may create confusion about the actual security level.
///
/// The updated total weight must not drop below the current threshold, so when
/// removing a signer or reducing weight, call `set_threshold()` first. See the
/// module-level "Required Operation Ordering" section for details.
///
/// `context_rule` is not checked against the rule stored on the smart account.
/// See the module-level "Unverified ContextRule Argument" section for details.
///
/// A `Default` rule, or a `CallContract` rule for this policy contract, can set
/// the signer weights of every rule of the smart account that uses this policy.
/// See the module-level "Security Warning: Rules on This Policy Contract"
/// section for details.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `signer` - The signer to set the weight for.
/// * `weight` - The weight value to assign to the signer, or 0 to remove it.
/// * `context_rule` - The context rule for this policy. The threshold is
///   checked against its signers, so it must match the context rule stored on
///   the smart account.
/// * `smart_account` - The address of the smart account.
///
/// # Errors
///
/// * [`WeightedThresholdError::SmartAccountNotInstalled`] - When the smart
///   account does not have a weighted threshold policy installed.
/// * [`WeightedThresholdError::InvalidThreshold`] - When the threshold would
///   exceed the new total weight of the context rule's signers.
/// * [`WeightedThresholdError::MathOverflow`] - When the total weight
///   calculation would overflow.
///
/// # Events
///
/// * topics - `["weighted_signer_weight_changed", smart_account: Address]`
/// * data - `[context_rule_id: u32, signer: Signer, weight: u32]`, where a
///   removed signer carries the weight 0. A weight of 0 for a signer without an
///   entry changes nothing and emits no event.
pub fn set_signer_weight(
    e: &Env,
    signer: &Signer,
    weight: u32,
    context_rule: &ContextRule,
    smart_account: &Address,
) {
    // Require authorization from the smart_account
    smart_account.require_auth();

    let key = WeightedThresholdStorageKey::AccountContext(smart_account.clone(), context_rule.id);
    let mut params: WeightedThresholdAccountParams =
        e.storage().persistent().get(&key).unwrap_or_else(|| {
            panic_with_error!(e, WeightedThresholdError::SmartAccountNotInstalled)
        });

    if weight == 0 {
        if params.signer_weights.remove(signer.clone()).is_none() {
            return;
        }
    } else {
        params.signer_weights.set(signer.clone(), weight);
    }

    validate_total_weight(e, &params.signer_weights);

    // Check if threshold is still reachable with updated signer weights
    let total_weight = sum_signer_weights(e, &context_rule.signers, &params.signer_weights);

    if params.threshold > total_weight {
        panic_with_error!(e, WeightedThresholdError::InvalidThreshold);
    }

    e.storage().persistent().set(&key, &params);

    WeightedSignerWeightChanged {
        smart_account: smart_account.clone(),
        context_rule_id: context_rule.id,
        signer: signer.clone(),
        weight,
    }
    .publish(e);
}

/// Installs the weighted threshold policy on a smart account.
/// Requires authorization from the smart account.
///
/// # Security Warning
///
/// After installation, signer weights and threshold are **NOT automatically
/// updated** when signers are added or removed from the ContextRule.
/// Administrators must manually call `set_signer_weight()` and
/// `set_threshold()` when modifying the signer set to avoid DoS or security
/// degradation. See module-level documentation for details.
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
/// * [`WeightedThresholdError::InvalidWeight`] - When any weight in
///   `params.signer_weights` is 0.
/// * [`WeightedThresholdError::MathOverflow`] - When the total weight
///   calculation would overflow.
/// * [`WeightedThresholdError::AlreadyInstalled`] - When policy was already
///   installed for a given smart account and context rule.
///
/// # Events
///
/// * topics - `["weighted_installed", smart_account: Address]`
/// * data - `[context_rule_id: u32, threshold: u32, signer_weights: Map<Signer,
///   u32>]`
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

    if params.signer_weights.values().contains(0) {
        panic_with_error!(e, WeightedThresholdError::InvalidWeight)
    }

    validate_total_weight(e, &params.signer_weights);

    let total_weight = sum_signer_weights(e, &context_rule.signers, &params.signer_weights);

    if params.threshold == 0 || params.threshold > total_weight {
        panic_with_error!(e, WeightedThresholdError::InvalidThreshold);
    }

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
