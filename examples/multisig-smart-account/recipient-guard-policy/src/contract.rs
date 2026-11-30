//! # Recipient Guard Policy Contract
//!
//! A reusable policy contract that restricts a context rule to token transfers
//! to an allowlist of recipients. This contract can be deployed once and used
//! by any number of smart accounts, each configuring its own allowlist per
//! context rule.
//!
//! The contract has no constructor, admin or upgrade entry point, so its code
//! cannot change once deployed. An upgradeable deployment would let its
//! upgrader change the checks for every smart account that uses it.
use soroban_sdk::{auth::Context, contract, contractimpl, Address, Env, Vec};
use stellar_accounts::{
    policies::{
        recipient_guard::{self, Recipient, RecipientGuardAccountParams},
        Policy,
    },
    smart_account::{ContextRule, Signer},
};

#[contract]
pub struct RecipientGuardPolicyContract;

#[contractimpl]
impl Policy for RecipientGuardPolicyContract {
    type AccountParams = RecipientGuardAccountParams;

    /// Enforce the recipient guard policy.
    ///
    /// Admits only a transfer of the rule's token to a listed recipient, then
    /// emits an event.
    fn enforce(
        e: &Env,
        context: Context,
        authenticated_signers: Vec<Signer>,
        context_rule: ContextRule,
        smart_account: Address,
    ) {
        recipient_guard::enforce(e, &context, &authenticated_signers, &context_rule, &smart_account)
    }

    /// Install the recipient guard policy for a smart account.
    ///
    /// Stores the allowlist for the given context rule.
    fn install(
        e: &Env,
        install_params: Self::AccountParams,
        context_rule: ContextRule,
        smart_account: Address,
    ) {
        recipient_guard::install(e, &install_params, &context_rule, &smart_account)
    }

    /// Uninstall the recipient guard policy for a smart account.
    ///
    /// Removes the allowlist for the given context rule.
    fn uninstall(e: &Env, context_rule: ContextRule, smart_account: Address) {
        recipient_guard::uninstall(e, &context_rule, &smart_account)
    }
}

#[contractimpl]
impl RecipientGuardPolicyContract {
    /// Add a recipient to the allowlist of a smart account's context rule.
    pub fn add_recipient(
        e: &Env,
        recipient: Recipient,
        context_rule_id: u32,
        smart_account: Address,
    ) {
        recipient_guard::add_recipient(e, &recipient, context_rule_id, &smart_account)
    }

    /// Remove a recipient from the allowlist of a smart account's context
    /// rule.
    pub fn remove_recipient(
        e: &Env,
        recipient: Recipient,
        context_rule_id: u32,
        smart_account: Address,
    ) {
        recipient_guard::remove_recipient(e, &recipient, context_rule_id, &smart_account)
    }

    /// Get the allowlist of a smart account's context rule.
    pub fn get_recipients(e: &Env, context_rule_id: u32, smart_account: Address) -> Vec<Recipient> {
        recipient_guard::get_recipients(e, context_rule_id, &smart_account)
    }
}
