//! # Simple Threshold Policy Contract
//!
//! A reusable policy contract that implements simple threshold-based
//! authorization. This contract can be deployed once and used by multiple smart
//! accounts, with each account defining its own threshold value for different
//! context rules. Enables M-of-N multisig functionality where M signers out of
//! N total signers must authorize a transaction.
use soroban_sdk::{auth::Context, contract, contractimpl, Address, Env, FromVal, Val, Vec};
use stellar_accounts::{
    policies::{simple_threshold, Policy},
    smart_account::{ContextRule, Signer},
};

#[contract]
pub struct ThresholdPolicyContract;

#[contractimpl]
impl Policy for ThresholdPolicyContract {
    type AccountParams = simple_threshold::SimpleThresholdAccountParams;

    /// Enforce the threshold policy.
    ///
    /// Validates that the number of authenticated signers meets the
    /// configured threshold, records that authorization occurred and
    /// emits an event.
    fn enforce(
        e: &Env,
        context: Context,
        authenticated_signers: Vec<Signer>,
        context_rule: ContextRule,
        smart_account: Address,
    ) {
        simple_threshold::enforce(
            e,
            &context,
            &authenticated_signers,
            &context_rule,
            &smart_account,
        )
    }

    /// Install the threshold policy for a smart account.
    ///
    /// Stores the threshold configuration for the given context rule.
    fn install(
        e: &Env,
        install_params: Self::AccountParams,
        context_rule: ContextRule,
        smart_account: Address,
    ) {
        simple_threshold::install(e, &install_params, &context_rule, &smart_account)
    }

    /// Replace the configuration at the requested epoch.
    fn update(e: &Env, update_params: Val, context_rule: ContextRule, smart_account: Address) {
        let params = simple_threshold::SimpleThresholdUpdateParams::from_val(e, &update_params);
        simple_threshold::update(e, &params, &context_rule, &smart_account);
    }

    /// Uninstall the threshold policy for a smart account.
    ///
    /// Removes the threshold configuration for the given context rule.
    fn uninstall(e: &Env, context_rule: ContextRule, smart_account: Address) {
        simple_threshold::uninstall(e, &context_rule, &smart_account)
    }
}

#[contractimpl]
impl ThresholdPolicyContract {
    /// Get the current threshold for a smart account
    pub fn get_threshold(e: &Env, context_rule_id: u32, smart_account: Address) -> u32 {
        simple_threshold::get_threshold(e, context_rule_id, &smart_account)
    }

    /// Get the current configuration epoch for a smart account and rule.
    pub fn get_epoch(e: &Env, context_rule_id: u32, smart_account: Address) -> u32 {
        simple_threshold::get_epoch(e, context_rule_id, &smart_account)
    }
}
