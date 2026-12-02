//! # Spending Limit Policy Contract
//!
//! A reusable policy contract that implements spending limit functionality.
//! This contract can be deployed once and used by multiple smart accounts,
//! with each account defining its own spending limit and time period for
//! different context rules. Enables transaction amount restrictions over
//! rolling time windows to prevent unauthorized large transactions.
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
use soroban_sdk::{auth::Context, contract, contractimpl, Address, Env, Vec};
use stellar_accounts::{
    policies::{spending_limit, Policy},
    smart_account::{ContextRule, Signer},
};

#[contract]
pub struct SpendingLimitPolicyContract;

#[contractimpl]
impl Policy for SpendingLimitPolicyContract {
    type AccountParams = spending_limit::SpendingLimitAccountParams;

    /// Enforce the spending limit policy.
    ///
    /// Validates that the transaction amount does not exceed the remaining
    /// spending limit and adds the transaction amount to the current bucket
    /// of the rolling window.
    fn enforce(
        e: &Env,
        context: Context,
        authenticated_signers: Vec<Signer>,
        context_rule: ContextRule,
        smart_account: Address,
    ) {
        spending_limit::enforce(e, &context, &authenticated_signers, &context_rule, &smart_account)
    }

    /// Install the spending limit policy for a smart account.
    ///
    /// Stores the spending limit configuration for the given context rule.
    fn install(
        e: &Env,
        install_params: Self::AccountParams,
        context_rule: ContextRule,
        smart_account: Address,
    ) {
        spending_limit::install(e, &install_params, &context_rule, &smart_account)
    }

    /// Uninstall the spending limit policy for a smart account.
    ///
    /// Removes the spending limit configuration and tracked spending for the
    /// given context rule.
    fn uninstall(e: &Env, context_rule: ContextRule, smart_account: Address) {
        spending_limit::uninstall(e, &context_rule, &smart_account)
    }
}

#[contractimpl]
impl SpendingLimitPolicyContract {
    /// Get the current spending limit data for a smart account
    pub fn get_spending_limit_data(
        e: Env,
        context_rule_id: u32,
        smart_account: Address,
    ) -> spending_limit::SpendingLimitData {
        spending_limit::get_spending_limit_data(&e, context_rule_id, &smart_account)
    }

    /// Get the total transfer amount a smart account has authorized in the
    /// current rolling window
    pub fn get_spent_in_period(e: Env, context_rule_id: u32, smart_account: Address) -> i128 {
        spending_limit::get_spent_in_period(&e, context_rule_id, &smart_account)
    }

    /// Set a new spending limit for a smart account
    pub fn set_spending_limit(
        e: Env,
        spending_limit: i128,
        context_rule: ContextRule,
        smart_account: Address,
    ) {
        spending_limit::set_spending_limit(&e, spending_limit, &context_rule, &smart_account)
    }
}
