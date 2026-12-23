use soroban_sdk::{
    contract, contractimpl, panic_with_error, Address, BytesN, Env, String, Symbol, Vec,
};
use stellar_governance::governor::{
    self as governor, Action, Governor, GovernorError, GovernorQueries, GovernorSettings,
    ProposalState,
};

#[contract]
pub struct GovernorContract;

#[contractimpl]
impl GovernorContract {
    pub fn __constructor(
        e: &Env,
        token_contract: Address,
        voting_delay: u32,
        voting_period: u32,
        proposal_threshold: u128,
        quorum: u128,
    ) {
        governor::set_name(e, String::from_str(e, "ExampleGovernor"));
        governor::set_version(e, String::from_str(e, "1.0.0"));
        governor::set_token_contract(e, &token_contract);
        governor::set_voting_delay(e, voting_delay);
        governor::set_voting_period(e, voting_period);
        governor::set_proposal_threshold(e, proposal_threshold);
        governor::set_quorum(e, quorum);
    }
}

#[contractimpl(contracttrait)]
impl GovernorSettings for GovernorContract {
    // Every setting uses the value stored in the constructor.
    // To enable queueing, override `proposals_need_queuing` to return `true`.
}

#[contractimpl(contracttrait)]
impl GovernorQueries for GovernorContract {}

#[contractimpl(contracttrait)]
impl Governor for GovernorContract {
    // `queue` uses the default open-queueing implementation.

    fn execute(
        e: &Env,
        actions: Vec<Action>,
        description_hash: BytesN<32>,
        executor: Address,
    ) -> BytesN<32> {
        // Open execution: any account can trigger a succeeded proposal,
        // as long as they authenticate themselves as `executor`.
        executor.require_auth();
        let proposal_id = governor::hash_proposal(e, &actions, &description_hash);
        let state = Self::proposal_state(e, proposal_id);
        governor::execute(e, actions, &description_hash, Self::proposals_need_queuing(e), state)
    }

    fn cancel(
        e: &Env,
        actions: Vec<Action>,
        description_hash: BytesN<32>,
        operator: Address,
    ) -> BytesN<32> {
        // Restricted cancellation: only the original proposer can cancel.
        let proposal_id = governor::hash_proposal(e, &actions, &description_hash);
        let proposer = governor::get_proposal_proposer(e, &proposal_id);
        if operator != proposer {
            panic_with_error!(e, GovernorError::UnauthorizedCanceller);
        }
        operator.require_auth();
        governor::cancel(e, actions, &description_hash)
    }
}
