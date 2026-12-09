use soroban_sdk::{auth::Context, contract, contractimpl, Address, Env, FromVal, Map, Val, Vec};
use stellar_accounts::{
    policies::{weighted_threshold, Policy},
    smart_account::{ContextRule, Signer},
};

#[contract]
pub struct WeightedThresholdPolicyContract;

#[contractimpl]
impl Policy for WeightedThresholdPolicyContract {
    type AccountParams = weighted_threshold::WeightedThresholdAccountParams;

    fn enforce(
        e: &Env,
        context: Context,
        authenticated_signers: Vec<Signer>,
        context_rule: ContextRule,
        smart_account: Address,
    ) {
        weighted_threshold::enforce(
            e,
            &context,
            &authenticated_signers,
            &context_rule,
            &smart_account,
        )
    }

    fn install(
        e: &Env,
        install_params: Self::AccountParams,
        context_rule: ContextRule,
        smart_account: Address,
    ) {
        weighted_threshold::install(e, &install_params, &context_rule, &smart_account)
    }

    /// Replace the configuration at the requested epoch.
    fn update(e: &Env, update_params: Val, context_rule: ContextRule, smart_account: Address) {
        let params = weighted_threshold::WeightedThresholdUpdateParams::from_val(e, &update_params);
        weighted_threshold::update(e, &params, &context_rule, &smart_account);
    }

    fn uninstall(e: &Env, context_rule: ContextRule, smart_account: Address) {
        weighted_threshold::uninstall(e, &context_rule, &smart_account)
    }
}

#[contractimpl]
impl WeightedThresholdPolicyContract {
    pub fn get_threshold(e: &Env, context_rule_id: u32, smart_account: Address) -> u32 {
        weighted_threshold::get_threshold(e, context_rule_id, &smart_account)
    }

    pub fn get_signer_weights(
        e: &Env,
        context_rule: ContextRule,
        smart_account: Address,
    ) -> Map<Signer, u32> {
        weighted_threshold::get_signer_weights(e, &context_rule, &smart_account)
    }

    /// Get the current configuration epoch for a smart account and rule.
    pub fn get_epoch(e: &Env, context_rule_id: u32, smart_account: Address) -> u32 {
        weighted_threshold::get_epoch(e, context_rule_id, &smart_account)
    }
}
