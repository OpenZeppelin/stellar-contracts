//! # Spending Limit Policy Module
//!
//! This policy caps the total amount of `transfer` calls a smart account
//! authorizes within a configurable rolling window of ledgers. It intercepts
//! transfer operations and rejects any that would take the total over the
//! limit.
//!
//! ## Signer requirements
//!
//! This policy requires at least one authenticated signer from the context
//! rule. Any single rule signer satisfies this requirement, even if the rule
//! lists multiple signers. An empty signer set is rejected with
//! [`SpendingLimitError::NotAllowed`]. For a rule with multiple signers,
//! pair this policy with
//! [`simple_threshold`](crate::policies::simple_threshold) to enforce the
//! intended quorum.
//!
//! ## Rolling window semantics
//!
//! Authorized amounts are tracked in a ring of fixed-width buckets, so the
//! stored data keeps the same size however many transfers are authorized. At
//! install, the period is split into buckets `W` ledgers wide, where `W` is
//! `period_ledgers` divided by [`MAX_PERIOD_BUCKETS`] and rounded up. The
//! ring gets the fewest buckets that keep every transfer counted for a whole
//! period, which is `period_ledgers - 1` divided by `W`, rounded up, plus one.
//! A transfer authorized at ledger `L` is added to bucket `L / W`, and the
//! total for the window is the sum of the buckets in the ring.
//!
//! A transfer counts against the limit for at least `period_ledgers` ledgers,
//! so no more than `spending_limit` is authorized within any `period_ledgers`
//! window. It is released when its bucket leaves the ring, which is less than
//! two buckets after `L + period_ledgers`, and at most one bucket after it
//! when `period_ledgers` is a multiple of [`MAX_PERIOD_BUCKETS`]. Periods of
//! up to [`MAX_PERIOD_BUCKETS`] ledgers use one-ledger buckets and release a
//! transfer exactly `period_ledgers` ledgers after it was authorized.
//!
//! Example with `period_ledgers = 100`, so `W = 5` and the ring holds 21
//! buckets:
//!
//! ```text
//!   bucket    200        201        ...  219        220        221
//!   ledgers   1000-1004  1005-1009  ...  1095-1099  1100-1104  1105-1109
//!             |<------------ ring at ledger 1102 ---------->|
//!                        |<------------ ring at ledger 1105 ---------->|
//! ```
//!
//! A transfer authorized at ledger 1000 still counts at ledger 1104 and is
//! released at ledger 1105, when bucket 221 replaces bucket 200.
//!
//! ## Budget is consumed at authorization
//!
//! The policy runs inside the smart account's `__check_auth`, before the root
//! invocation executes, and counts every `transfer` the authorization tree
//! declares. Nothing requires a declared sub-invocation to run, and the
//! account cannot observe whether it did, so a declared transfer that never
//! executes still uses budget until its bucket leaves the ring.
//!
//! A contract that calls a declared `transfer` only when its own mutable state
//! allows it should fail otherwise, rather than return successfully without
//! the transfer. Authorization entries handed to a relayer should carry a
//! short `signature_expiration_ledger`, so the relayer cannot hold an entry
//! until that state makes the root skip the transfer.
//!
//! [`set_spending_limit`] changes the cap but keeps the amounts already
//! counted. To start from an empty ring, add a context rule with the same
//! signers and the policy, then remove the old rule. Removing the policy and
//! adding it back would leave the rule's signers without a limit in between.
//!
//! ## Rules on this policy contract
//!
//! [`set_spending_limit`], [`install`] and [`uninstall`] change the entry of
//! the rule that the `context_rule` argument names, and require only the smart
//! account's authorization, which any rule admitting calls on this policy
//! contract (a `Default` rule, or a `CallContract` rule for this policy
//! contract) can give. Such a rule controls the limit of every rule of the
//! smart account that uses this policy: it can raise a rule's cap, reinstall
//! the policy on it with an empty window, or remove the entry so that every
//! transfer through that rule fails. It must be as strict as the admin rule.
//!
//! ## Example Usage
//!
//! ```rust,ignore
//! // Set a spending limit of 10,000,000 stroops (10 XLM) over 1 day (17280 ledgers)
//! SpendingLimitAccountParams {
//!     spending_limit: 10_000_000, // 10 XLM in stroops
//!     period_ledgers: 17280,      // ~1 day in ledgers
//! }
//! ```
use soroban_sdk::{
    auth::{Context, ContractContext},
    contracterror, contractevent, contracttype, panic_with_error, symbol_short, Address, Env,
    TryFromVal, Vec,
};

use crate::{
    policies::EnforcedContext,
    smart_account::{ContextRule, ContextRuleType, Signer},
};

/// Event emitted when a spending limit policy is enforced.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SpendingLimitEnforced {
    #[topic]
    pub smart_account: Address,
    #[topic]
    pub context_rule_id: u32,
    pub context: EnforcedContext,
    pub amount: i128,
    pub total_spent_in_period: i128,
}

/// Event emitted when a spending limit policy is installed.
#[contractevent]
#[derive(Clone, Debug)]
pub struct SpendingLimitInstalled {
    #[topic]
    pub smart_account: Address,
    pub context_rule_id: u32,
    pub spending_limit: i128,
    pub period_ledgers: u32,
}

/// Event emitted when the spending limit value is changed.
#[contractevent]
#[derive(Clone, Debug)]
pub struct SpendingLimitChanged {
    #[topic]
    pub smart_account: Address,
    pub context_rule_id: u32,
    pub spending_limit: i128,
}

/// Event emitted when a spending limit policy is uninstalled.
#[contractevent]
#[derive(Clone, Debug)]
pub struct SpendingLimitUninstalled {
    #[topic]
    pub smart_account: Address,
    pub context_rule_id: u32,
}

/// Installation parameters for the spending limit policy.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct SpendingLimitAccountParams {
    /// The maximum total amount of transfers the smart account can authorize
    /// within the specified period (in stroops).
    pub spending_limit: i128,
    /// The period in ledgers over which the spending limit applies.
    pub period_ledgers: u32,
}

/// Internal storage structure for spending limit tracking.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct SpendingLimitData {
    /// The spending limit for the period.
    pub spending_limit: i128,
    /// The period in ledgers over which the spending limit applies.
    pub period_ledgers: u32,
    /// The number of ledgers each bucket covers.
    pub bucket_width: u32,
    /// The transfer amount authorized in each bucket of the ring. Bucket `b`
    /// covers ledgers `b * bucket_width` to `(b + 1) * bucket_width - 1` and
    /// is stored at index `b % buckets.len()`.
    pub buckets: Vec<i128>,
    /// The most recent bucket in the ring. The ring holds buckets
    /// `latest_bucket - buckets.len() + 1` to `latest_bucket`.
    pub latest_bucket: u32,
}

/// Error codes for spending limit policy operations.
#[contracterror]
#[derive(Copy, Clone, Debug, PartialEq)]
#[repr(u32)]
pub enum SpendingLimitError {
    /// The smart account does not have a spending limit policy installed.
    SmartAccountNotInstalled = 3220,
    /// The spending limit has been exceeded.
    SpendingLimitExceeded = 3221,
    /// The spending limit or period is invalid.
    InvalidLimitOrPeriod = 3222,
    /// The transaction is not allowed by this policy.
    NotAllowed = 3223,
    /// The context rule for the smart account has been already installed.
    AlreadyInstalled = 3225,
    /// The transfer amount is negative.
    LessThanZero = 3226,
    /// Only the `CallContract` context rule type is allowed.
    OnlyCallContractAllowed = 3227,
    /// The spent amount calculation overflowed.
    MathOverflow = 3228,
}

/// Storage keys for spending limit policy data.
#[contracttype]
pub enum SpendingLimitStorageKey {
    /// Storage key for spending limit data of a smart account context rule.
    AccountContext(Address, u32),
}

// ################## CONSTANTS ##################

const DAY_IN_LEDGERS: u32 = 17280;
pub const SPENDING_LIMIT_EXTEND_AMOUNT: u32 = 30 * DAY_IN_LEDGERS;
pub const SPENDING_LIMIT_TTL_THRESHOLD: u32 = SPENDING_LIMIT_EXTEND_AMOUNT - DAY_IN_LEDGERS;

/// Maximum number of buckets a period is split into. The ring holds at most
/// one more, so [`SpendingLimitData::buckets`] never exceeds
/// `MAX_PERIOD_BUCKETS + 1` entries. A one-day period of 17,280 ledgers gets
/// 25 buckets of 720 ledgers (about an hour).
pub const MAX_PERIOD_BUCKETS: u32 = 24;

// ################## QUERY STATE ##################

/// Retrieves the spending limit data for a smart account's spending limit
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
/// * [`SpendingLimitError::SmartAccountNotInstalled`] - When the smart account
///   does not have a spending limit policy installed.
pub fn get_spending_limit_data(
    e: &Env,
    context_rule_id: u32,
    smart_account: &Address,
) -> SpendingLimitData {
    let key = SpendingLimitStorageKey::AccountContext(smart_account.clone(), context_rule_id);
    e.storage()
        .persistent()
        .get(&key)
        .inspect(|_| {
            e.storage().persistent().extend_ttl(
                &key,
                SPENDING_LIMIT_TTL_THRESHOLD,
                SPENDING_LIMIT_EXTEND_AMOUNT,
            );
        })
        .unwrap_or_else(|| panic_with_error!(e, SpendingLimitError::SmartAccountNotInstalled))
}

/// Returns the total transfer amount a smart account has authorized under a
/// context rule within the rolling window that ends at the current ledger.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `context_rule_id` - The context rule ID for this policy.
/// * `smart_account` - The address of the smart account.
///
/// # Errors
///
/// * refer to [`get_spending_limit_data`] errors.
pub fn get_spent_in_period(e: &Env, context_rule_id: u32, smart_account: &Address) -> i128 {
    let mut data = get_spending_limit_data(e, context_rule_id, smart_account);
    advance_window(&mut data, e.ledger().sequence());
    data.buckets.iter().sum()
}

// ################## CHANGE STATE ##################

/// Enforces the spending limit policy and adds the transfer amount to the
/// current bucket. The amount counts from authorization, whether or not the
/// transfer later executes. Requires authorization from the smart account.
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
/// * [`SpendingLimitError::SpendingLimitExceeded`] - When the transaction
///   amount is not within the spending limit for the rolling period.
/// * [`SpendingLimitError::LessThanZero`] - When the transfer amount is
///   negative.
/// * [`SpendingLimitError::NotAllowed`] - When there are no authenticated
///   signers, the context is not a transfer with well-formatted amount.
/// * [`SpendingLimitError::MathOverflow`] - When adding the transfer amount to
///   the amount spent in the rolling period overflows.
/// * refer to [`get_spending_limit_data`] errors.
///
/// # Events
///
/// * topics - `["spending_limit_enforced", smart_account: Address,
///   context_rule_id: u32]`
/// * data - `[context: EnforcedContext, amount: i128, total_spent_in_period:
///   i128]`
pub fn enforce(
    e: &Env,
    context: &Context,
    authenticated_signers: &Vec<Signer>,
    context_rule: &ContextRule,
    smart_account: &Address,
) {
    // Require authorization from the smart_account
    smart_account.require_auth();

    if authenticated_signers.is_empty() {
        panic_with_error!(e, SpendingLimitError::NotAllowed)
    }

    let key = SpendingLimitStorageKey::AccountContext(smart_account.clone(), context_rule.id);
    let mut data = get_spending_limit_data(e, context_rule.id, smart_account);
    let current_ledger = e.ledger().sequence();

    match context {
        Context::Contract(ContractContext { fn_name, args, .. }) => {
            if fn_name == &symbol_short!("transfer") {
                if let Some(amount_val) = args.get(2) {
                    if let Ok(amount) = i128::try_from_val(e, &amount_val) {
                        if amount < 0 {
                            panic_with_error!(e, SpendingLimitError::LessThanZero)
                        }

                        // A zero-amount transfer moves no funds and has no
                        // effect on the spending budget, so it is always
                        // permitted, even after `set_spending_limit` lowers
                        // the limit below the amount already spent in the
                        // window.
                        if amount == 0 {
                            return;
                        }

                        advance_window(&mut data, current_ledger);

                        let total_spent = data
                            .buckets
                            .iter()
                            .try_fold(amount, |total, spent| total.checked_add(spent))
                            .unwrap_or_else(|| {
                                panic_with_error!(e, SpendingLimitError::MathOverflow)
                            });
                        if total_spent > data.spending_limit {
                            panic_with_error!(e, SpendingLimitError::SpendingLimitExceeded)
                        }

                        let index = data.latest_bucket % data.buckets.len();
                        let bucket =
                            data.buckets.get_unchecked(index).checked_add(amount).unwrap_or_else(
                                || panic_with_error!(e, SpendingLimitError::MathOverflow),
                            );
                        data.buckets.set(index, bucket);

                        e.storage().persistent().set(&key, &data);

                        SpendingLimitEnforced {
                            smart_account: smart_account.clone(),
                            context_rule_id: context_rule.id,
                            context: EnforcedContext::new(e, context),
                            amount,
                            total_spent_in_period: total_spent,
                        }
                        .publish(e);

                        return;
                    }
                }
            }
        }
        _ => {
            panic_with_error!(e, SpendingLimitError::NotAllowed)
        }
    }
    panic_with_error!(e, SpendingLimitError::NotAllowed)
}

/// Sets the spending limit for a smart account's spending limit policy.
/// Requires authorization from the smart account.
///
/// # Security Warning
///
/// A `Default` rule, or a `CallContract` rule for this policy contract, can set
/// the spending limit of every rule of the smart account that uses this policy.
/// See the module-level "Rules on this policy contract" section for details.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `spending_limit` - The new spending limit.
/// * `context_rule` - The context rule for this policy.
/// * `smart_account` - The address of the smart account.
///
/// # Errors
///
/// * [`SpendingLimitError::InvalidLimitOrPeriod`] - When spending_limit is not
///   positive.
///
/// # Events
///
/// * topics - `["spending_limit_changed", smart_account: Address]`
/// * data - `[context_rule_id: u32, spending_limit: i128]`
pub fn set_spending_limit(
    e: &Env,
    spending_limit: i128,
    context_rule: &ContextRule,
    smart_account: &Address,
) {
    // Require authorization from the smart_account
    smart_account.require_auth();

    if spending_limit <= 0 {
        panic_with_error!(e, SpendingLimitError::InvalidLimitOrPeriod)
    }

    let key = SpendingLimitStorageKey::AccountContext(smart_account.clone(), context_rule.id);
    let mut data = get_spending_limit_data(e, context_rule.id, smart_account);
    data.spending_limit = spending_limit;

    e.storage().persistent().set(&key, &data);

    SpendingLimitChanged {
        smart_account: smart_account.clone(),
        context_rule_id: context_rule.id,
        spending_limit,
    }
    .publish(e);
}

/// Installs the spending limit policy on a smart account. Only the
/// `CallContract` context type is allowed, and its target must be a token
/// contract, which `install` does not check: the policy admits only `transfer`
/// calls, so on a rule for any other contract it rejects every call. Pinning
/// the rule to one token keeps every tracked transfer in that token. Requires
/// authorization from the smart account.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `params` - Installation parameters containing the spending limit and
///   period.
/// * `context_rule` - The context rule for this policy.
/// * `smart_account` - The address of the smart account.
///
/// # Errors
///
/// * [`SpendingLimitError::OnlyCallContractAllowed`] - When the context rule
///   type is not `CallContract`.
/// * [`SpendingLimitError::InvalidLimitOrPeriod`] - When spending_limit is not
///   positive or period_ledgers is zero.
/// * [`SpendingLimitError::AlreadyInstalled`] - When policy was already
///   installed for a given smart account and context rule.
///
/// # Events
///
/// * topics - `["spending_limit_installed", smart_account: Address]`
/// * data - `[context_rule_id: u32, spending_limit: i128, period_ledgers: u32]`
pub fn install(
    e: &Env,
    params: &SpendingLimitAccountParams,
    context_rule: &ContextRule,
    smart_account: &Address,
) {
    // Require authorization from the smart_account
    smart_account.require_auth();

    if !matches!(context_rule.context_type, ContextRuleType::CallContract(_)) {
        panic_with_error!(e, SpendingLimitError::OnlyCallContractAllowed)
    }

    if params.spending_limit <= 0 || params.period_ledgers == 0 {
        panic_with_error!(e, SpendingLimitError::InvalidLimitOrPeriod)
    }
    let key = SpendingLimitStorageKey::AccountContext(smart_account.clone(), context_rule.id);

    if e.storage().persistent().has(&key) {
        panic_with_error!(e, SpendingLimitError::AlreadyInstalled)
    }

    let bucket_width = params.period_ledgers.div_ceil(MAX_PERIOD_BUCKETS);
    let bucket_count = (params.period_ledgers - 1).div_ceil(bucket_width) + 1;
    let mut buckets = Vec::new(e);
    for _ in 0..bucket_count {
        buckets.push_back(0);
    }

    let data = SpendingLimitData {
        spending_limit: params.spending_limit,
        period_ledgers: params.period_ledgers,
        bucket_width,
        buckets,
        latest_bucket: e.ledger().sequence() / bucket_width,
    };

    e.storage().persistent().set(&key, &data);

    SpendingLimitInstalled {
        smart_account: smart_account.clone(),
        context_rule_id: context_rule.id,
        spending_limit: params.spending_limit,
        period_ledgers: params.period_ledgers,
    }
    .publish(e);
}

/// Uninstalls the spending limit policy from a smart account.
/// Removes all stored spending limit data for the account and context rule.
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
/// * [`SpendingLimitError::SmartAccountNotInstalled`] - When the policy is not
///   installed for the given smart account and context rule.
///
/// # Events
///
/// * topics - `["spending_limit_uninstalled", smart_account: Address]`
/// * data - `[context_rule_id: u32]`
pub fn uninstall(e: &Env, context_rule: &ContextRule, smart_account: &Address) {
    // Require authorization from the smart_account
    smart_account.require_auth();

    let key = SpendingLimitStorageKey::AccountContext(smart_account.clone(), context_rule.id);

    if !e.storage().persistent().has(&key) {
        panic_with_error!(e, SpendingLimitError::SmartAccountNotInstalled)
    }

    e.storage().persistent().remove(&key);

    SpendingLimitUninstalled {
        smart_account: smart_account.clone(),
        context_rule_id: context_rule.id,
    }
    .publish(e);
}

// ################## HELPER FUNCTIONS ##################

/// Moves the ring forward to the bucket that holds `ledger`, clearing the
/// buckets that leave the window.
///
/// # Arguments
///
/// * `data` - The spending limit data whose ring is advanced.
/// * `ledger` - The ledger sequence the window ends at.
fn advance_window(data: &mut SpendingLimitData, ledger: u32) {
    let len = data.buckets.len();
    let bucket = ledger / data.bucket_width;
    let start = data.latest_bucket % len;
    let expired = bucket.saturating_sub(data.latest_bucket).min(len);

    for i in 1..=expired {
        data.buckets.set((start + i) % len, 0);
    }

    data.latest_bucket = data.latest_bucket.max(bucket);
}
