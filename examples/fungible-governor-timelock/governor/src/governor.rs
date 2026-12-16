use soroban_sdk::{
    contract, contractimpl, panic_with_error, symbol_short, Address, BytesN, Env, String, Symbol,
    Val, Vec,
};
use stellar_access::access_control::{grant_role_no_auth, set_admin, AccessControl};
use stellar_governance::governor::{
    self as governor, timelock_control, Governor, GovernorError, GovernorQueries, GovernorSettings,
    GovernorTimelockControl, ProposalState,
};
use stellar_macros::only_role;

/// Role allowed to queue proposals.
const QUEUER_ROLE: Symbol = symbol_short!("queuer");

#[contract]
pub struct GovernorTimelockContract;

#[contractimpl]
impl GovernorTimelockContract {
    /// Initializes the governor.
    ///
    /// `admin` manages roles on the governor, and every address in `queuers`
    /// is granted the `queuer` role, which is required to call `queue`.
    #[allow(clippy::too_many_arguments)]
    pub fn __constructor(
        e: &Env,
        token_contract: Address,
        timelock_contract: Address,
        voting_delay: u32,
        voting_period: u32,
        proposal_threshold: u128,
        quorum: u128,
        admin: Address,
        queuers: Vec<Address>,
    ) {
        governor::set_name(e, String::from_str(e, "GovernorTimelock"));
        governor::set_version(e, String::from_str(e, "1.0.0"));
        governor::set_token_contract(e, &token_contract);
        governor::set_voting_delay(e, voting_delay);
        governor::set_voting_period(e, voting_period);
        governor::set_proposal_threshold(e, proposal_threshold);
        governor::set_quorum(e, quorum);
        governor::set_timelock(e, &timelock_contract);

        set_admin(e, &admin);
        for queuer in queuers.iter() {
            grant_role_no_auth(e, &queuer, &QUEUER_ROLE, &admin);
        }
    }
}

#[contractimpl(contracttrait)]
impl GovernorSettings for GovernorTimelockContract {
    /// Enables the queuing step in the proposal lifecycle.
    fn proposals_need_queuing(_e: &Env) -> bool {
        true
    }
}

#[contractimpl(contracttrait)]
impl GovernorQueries for GovernorTimelockContract {}

#[contractimpl(contracttrait)]
impl GovernorTimelockControl for GovernorTimelockContract {}

#[contractimpl(contracttrait)]
impl AccessControl for GovernorTimelockContract {}

#[contractimpl(contracttrait)]
impl Governor for GovernorTimelockContract {
    /// Queues a succeeded proposal and schedules it in the timelock. After
    /// the delay, the timelock calls back into `execute`.
    ///
    /// Only accounts with the `queuer` role can queue. This is an example
    /// setup: the RBAC is meant to be adjusted to the business needs of each
    /// deployment. Whoever can queue chooses the timelock delay through `eta`,
    /// and there is no upper bound, so the role should only be granted to
    /// trusted accounts.
    #[only_role(operator, "queuer")]
    fn queue(
        e: &Env,
        targets: Vec<Address>,
        functions: Vec<Symbol>,
        args: Vec<Vec<Val>>,
        description_hash: BytesN<32>,
        eta: u32,
        operator: Address,
    ) -> BytesN<32> {
        let proposal_id =
            governor::hash_proposal(e, &targets, &functions, &args, &description_hash);
        let state = Self::proposal_state(e, proposal_id);
        timelock_control::queue(e, targets, functions, args, &description_hash, eta, state)
    }

    /// Executes a queued proposal by invoking the real target contracts.
    ///
    /// Only the timelock can execute, after the delay has elapsed.
    fn execute(
        e: &Env,
        targets: Vec<Address>,
        functions: Vec<Symbol>,
        args: Vec<Vec<Val>>,
        description_hash: BytesN<32>,
        executor: Address,
    ) -> BytesN<32> {
        let proposal_id =
            governor::hash_proposal(e, &targets, &functions, &args, &description_hash);
        let state = Self::proposal_state(e, proposal_id);
        timelock_control::execute(e, targets, functions, args, &description_hash, &executor, state)
    }

    /// Restricted cancellation: only the original proposer can cancel. If the
    /// proposal is queued, its timelock operation is cancelled as well.
    fn cancel(
        e: &Env,
        targets: Vec<Address>,
        functions: Vec<Symbol>,
        args: Vec<Vec<Val>>,
        description_hash: BytesN<32>,
        operator: Address,
    ) -> BytesN<32> {
        let proposal_id =
            governor::hash_proposal(e, &targets, &functions, &args, &description_hash);
        let proposer = governor::get_proposal_proposer(e, &proposal_id);
        if operator != proposer {
            panic_with_error!(e, GovernorError::UnauthorizedCanceller);
        }
        operator.require_auth();

        timelock_control::cancel(e, targets, functions, args, &description_hash)
    }
}
