//! # Recipient Guard Policy Contract
//!
//! Restricts a context rule to token transfers to an allowlist of recipients.
//! It has no admin or upgrade entry point, so its checks cannot change once
//! deployed.
use soroban_sdk::{auth::Context, contract, contractimpl, Address, Env, MuxedAddress, Vec};
use stellar_accounts::{
    policies::{
        recipient_guard::{self, RecipientGuardAccountParams},
        Policy,
    },
    smart_account::{ContextRule, Signer},
};

#[contract]
pub struct RecipientGuardPolicyContract;

#[contractimpl]
impl Policy for RecipientGuardPolicyContract {
    type AccountParams = RecipientGuardAccountParams;

    /// Admits only a transfer of the rule's token to a listed recipient.
    fn enforce(
        e: &Env,
        context: Context,
        authenticated_signers: Vec<Signer>,
        context_rule: ContextRule,
        smart_account: Address,
    ) {
        recipient_guard::enforce(e, &context, &authenticated_signers, &context_rule, &smart_account)
    }

    /// Stores the allowlist for the given context rule.
    fn install(
        e: &Env,
        install_params: Self::AccountParams,
        context_rule: ContextRule,
        smart_account: Address,
    ) {
        recipient_guard::install(e, &install_params, &context_rule, &smart_account)
    }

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
        recipient: MuxedAddress,
        context_rule_id: u32,
        smart_account: Address,
    ) {
        recipient_guard::add_recipient(e, &recipient, context_rule_id, &smart_account)
    }

    /// Remove a recipient from the allowlist of a smart account's context
    /// rule.
    pub fn remove_recipient(
        e: &Env,
        recipient: MuxedAddress,
        context_rule_id: u32,
        smart_account: Address,
    ) {
        recipient_guard::remove_recipient(e, &recipient, context_rule_id, &smart_account)
    }

    /// Get the allowlist of a smart account's context rule.
    pub fn get_recipients(
        e: &Env,
        context_rule_id: u32,
        smart_account: Address,
    ) -> Vec<MuxedAddress> {
        recipient_guard::get_recipients(e, context_rule_id, &smart_account)
    }
}
