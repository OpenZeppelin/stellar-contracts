use soroban_sdk::{
    auth::{ContractContext, InvokerContractAuthEntry, SubContractInvocation},
    contract, contractimpl,
    testutils::{Address as _, Events, Ledger},
    vec, Address, BytesN, Env, Event, IntoVal, String, Symbol, Val, Vec,
};

use crate::{
    governor::{
        get_proposal_core, hash_proposal, set_proposal_threshold, set_quorum, set_timelock,
        set_token_contract, set_voting_delay, set_voting_period,
        test::{action, set_mock_voting_power, setup_env, MockTokenContract},
        timelock_control, Action, Governor, GovernorQueries, GovernorSettings,
        GovernorTimelockControl, GovernorTimelockStorageKey, ProposalCancelled, ProposalCore,
        ProposalExecuted, ProposalQueued, ProposalState, ProposalStorageKey, VOTE_FOR,
    },
    timelock::{
        cancel_operation, execute_operation, schedule_operation, set_min_delay, Operation,
        OperationCancelled, OperationExecuted, OperationScheduled, OperationState, Timelock,
        TimelockClient,
    },
};

const MIN_DELAY: u32 = 50;

// ################## TEST CONTRACTS ##################

/// A timelock built on the library's timelock functions. `schedule` and
/// `cancel` require the authorization of `proposer` / `canceller` but no
/// role, and there is no executor restriction. It has no `__check_auth`, so
/// its address can only authorize calls it makes itself.
#[contract]
struct MockTimelock;

#[contractimpl]
impl MockTimelock {
    pub fn __constructor(e: &Env, min_delay: u32) {
        set_min_delay(e, min_delay);
    }
}

#[contractimpl(contracttrait)]
impl Timelock for MockTimelock {
    #[allow(clippy::too_many_arguments)]
    fn schedule(
        e: &Env,
        target: Address,
        function: Symbol,
        args: Vec<Val>,
        predecessor: BytesN<32>,
        salt: BytesN<32>,
        delay: u32,
        proposer: Address,
    ) -> BytesN<32> {
        proposer.require_auth();
        schedule_operation(e, &Operation { target, function, args, predecessor, salt }, delay)
    }

    fn execute(
        e: &Env,
        target: Address,
        function: Symbol,
        args: Vec<Val>,
        predecessor: BytesN<32>,
        salt: BytesN<32>,
        _executor: Option<Address>,
    ) -> Val {
        execute_operation(e, &Operation { target, function, args, predecessor, salt })
    }

    fn cancel(e: &Env, operation_id: BytesN<32>, canceller: Address) {
        canceller.require_auth();
        cancel_operation(e, &operation_id);
    }

    fn update_delay(e: &Env, new_delay: u32, _operator: Address) {
        set_min_delay(e, new_delay);
    }
}

/// A governor wired to the timelock through the helpers. `queue` and
/// `cancel` are open, so the tests exercise the helpers alone.
#[contract]
struct TimelockGovernor;

#[contractimpl]
impl TimelockGovernor {
    pub fn __constructor(e: &Env, token: Address, timelock: Address) {
        set_token_contract(e, &token);
        set_proposal_threshold(e, 100);
        set_voting_delay(e, 10);
        set_voting_period(e, 100);
        set_quorum(e, 50);
        set_timelock(e, &timelock);
    }
}

#[contractimpl(contracttrait)]
impl GovernorSettings for TimelockGovernor {
    fn proposals_need_queuing(_e: &Env) -> bool {
        true
    }
}

#[contractimpl(contracttrait)]
impl GovernorQueries for TimelockGovernor {}

#[contractimpl(contracttrait)]
impl GovernorTimelockControl for TimelockGovernor {}

#[contractimpl(contracttrait)]
impl Governor for TimelockGovernor {
    fn queue(
        e: &Env,
        actions: Vec<Action>,
        description_hash: BytesN<32>,
        delay: u32,
        _operator: Address,
    ) -> BytesN<32> {
        let proposal_id = hash_proposal(e, &actions, &description_hash);
        let state = Self::proposal_state(e, proposal_id);
        timelock_control::queue(e, actions, &description_hash, delay, state)
    }

    fn execute(
        e: &Env,
        actions: Vec<Action>,
        description_hash: BytesN<32>,
        executor: Address,
    ) -> BytesN<32> {
        let proposal_id = hash_proposal(e, &actions, &description_hash);
        let state = Self::proposal_state(e, proposal_id);
        timelock_control::execute(e, actions, &description_hash, &executor, state)
    }

    fn cancel(
        e: &Env,
        actions: Vec<Action>,
        description_hash: BytesN<32>,
        _operator: Address,
    ) -> BytesN<32> {
        timelock_control::cancel(e, actions, &description_hash)
    }
}

/// A proposal target. `do_something` counts its calls and fails while the
/// target is set to fail. `guarded` requires the authorization of `caller`.
#[contract]
struct Target;

#[contractimpl]
impl Target {
    pub fn do_something(e: &Env, _val: u32) {
        let failing: bool = e.storage().instance().get(&Symbol::new(e, "failing")).unwrap_or(false);
        assert!(!failing, "target is set to fail");
        Self::count(e);
    }

    pub fn guarded(e: &Env, caller: Address) {
        caller.require_auth();
        Self::count(e);
    }

    pub fn set_failing(e: &Env, failing: bool) {
        e.storage().instance().set(&Symbol::new(e, "failing"), &failing);
    }

    pub fn calls(e: &Env) -> u32 {
        e.storage().instance().get(&Symbol::new(e, "calls")).unwrap_or(0)
    }
}

impl Target {
    fn count(e: &Env) {
        let calls = Self::calls(e);
        e.storage().instance().set(&Symbol::new(e, "calls"), &(calls + 1));
    }
}

/// Calls `target.guarded(caller)`, so `caller`'s authorization is needed one
/// level below the call to `forward`.
#[contract]
struct Forwarder;

#[contractimpl]
impl Forwarder {
    pub fn forward(e: &Env, target: Address, caller: Address) {
        TargetClient::new(e, &target).guarded(&caller);
    }
}

// ################## HELPERS ##################

/// The parameters of a proposal, as passed to `queue`, `execute` and `cancel`.
#[derive(Clone)]
struct Proposal {
    actions: Vec<Action>,
    description: String,
    description_hash: BytesN<32>,
    id: BytesN<32>,
}

struct Setup<'a> {
    e: Env,
    governor: TimelockGovernorClient<'a>,
    timelock: TimelockClient<'a>,
    target: TargetClient<'a>,
    /// A `do_something(42)` proposal, created in `setup`.
    p: Proposal,
}

impl Setup<'_> {
    /// Creates a proposal calling `function` on the target with `call_args`.
    /// Every proposal created at the same ledger shares the same voting
    /// schedule.
    fn propose(&self, function: &str, call_args: Vec<Val>, description: &str) -> Proposal {
        propose(&self.e, &self.governor, &self.target.address, function, call_args, description)
    }

    /// Votes the given proposals through and ends their voting period. They
    /// must have been created at the same ledger.
    fn pass(&self, proposals: &[&Proposal]) {
        let snapshot = self.governor.proposal_snapshot(&proposals[0].id);
        self.e.ledger().set_sequence_number(snapshot + 1);
        for p in proposals {
            self.governor.cast_vote(
                &p.id,
                &VOTE_FOR,
                &String::from_str(&self.e, ""),
                &Address::generate(&self.e),
            );
        }
        let deadline = self.governor.proposal_deadline(&proposals[0].id);
        self.e.ledger().set_sequence_number(deadline + 1);
        for p in proposals {
            assert_eq!(self.governor.proposal_state(&p.id), ProposalState::Succeeded);
        }
    }

    /// The `execute` arguments of a proposal's callback operation.
    fn callback_args(&self, p: &Proposal) -> Vec<Val> {
        (p.actions.clone(), p.description_hash.clone(), self.timelock.address.clone())
            .into_val(&self.e)
    }

    /// The ID of a proposal's callback operation, as the timelock computes it.
    fn operation_id(&self, p: &Proposal) -> BytesN<32> {
        self.timelock.hash_operation(
            &self.governor.address,
            &Symbol::new(&self.e, "execute"),
            &self.callback_args(p),
            &zero(&self.e),
            &p.description_hash,
        )
    }

    fn queue(&self, p: &Proposal, delay: u32) {
        self.governor.queue(&p.actions, &p.description_hash, &delay, &Address::generate(&self.e));
    }

    /// Runs a proposal's callback operation on the timelock.
    fn execute_through_timelock(&self, p: &Proposal) {
        self.timelock.execute(
            &self.governor.address,
            &Symbol::new(&self.e, "execute"),
            &self.callback_args(p),
            &zero(&self.e),
            &p.description_hash,
            &None,
        );
    }

    /// Like `execute_through_timelock`, but returns whether the call failed
    /// instead of panicking.
    fn try_execute_through_timelock(&self, p: &Proposal) -> bool {
        self.timelock
            .try_execute(
                &self.governor.address,
                &Symbol::new(&self.e, "execute"),
                &self.callback_args(p),
                &zero(&self.e),
                &p.description_hash,
                &None,
            )
            .is_err()
    }

    fn cancel(&self, p: &Proposal) {
        self.governor.cancel(&p.actions, &p.description_hash, &Address::generate(&self.e));
    }

    fn state(&self, p: &Proposal) -> ProposalState {
        self.governor.proposal_state(&p.id)
    }

    fn operation_state(&self, p: &Proposal) -> OperationState {
        self.timelock.get_operation_state(&self.operation_id(p))
    }

    fn now(&self) -> u32 {
        self.e.ledger().sequence()
    }
}

fn zero(e: &Env) -> BytesN<32> {
    BytesN::from_array(e, &[0u8; 32])
}

fn propose(
    e: &Env,
    governor: &TimelockGovernorClient,
    target: &Address,
    function: &str,
    call_args: Vec<Val>,
    description: &str,
) -> Proposal {
    let actions = vec![e, action(e, target, function, call_args)];
    let description = String::from_str(e, description);
    let description_hash = e.crypto().keccak256(&description.to_bytes()).to_bytes();
    let id = governor.propose(&actions, &description, &Address::generate(e));
    Proposal { actions, description, description_hash, id }
}

/// Registers the contracts with a timelock of `min_delay`, and creates the
/// `do_something(42)` proposal at ledger 100, left `Pending`.
fn setup_with_min_delay(min_delay: u32) -> Setup<'static> {
    let e = Env::default();
    e.mock_all_auths();
    e.ledger().set_sequence_number(100);

    let token = e.register(MockTokenContract, ());
    set_mock_voting_power(&e, &token, 1000);
    let timelock = e.register(MockTimelock, (min_delay,));
    let governor = e.register(TimelockGovernor, (token, timelock.clone()));
    let target = e.register(Target, ());

    let governor = TimelockGovernorClient::new(&e, &governor);
    let timelock = TimelockClient::new(&e, &timelock);
    let target = TargetClient::new(&e, &target);

    let p = propose(
        &e,
        &governor,
        &target.address,
        "do_something",
        vec![&e, 42u32.into_val(&e)],
        "Timelocked proposal",
    );
    Setup { e, governor, timelock, target, p }
}

/// `setup_with_min_delay(MIN_DELAY)`. If `pass` is `true`, the proposal is
/// voted through and is `Succeeded`.
fn setup(pass: bool) -> Setup<'static> {
    let s = setup_with_min_delay(MIN_DELAY);
    if pass {
        s.pass(&[&s.p]);
    }
    s
}

/// Stores a proposal with the given parameters and state directly, for tests
/// that call the helpers inside a contract.
fn store_proposal(e: &Env, actions: &Vec<Action>, state: ProposalState) -> BytesN<32> {
    let id = hash_proposal(e, actions, &zero(e));
    let core =
        ProposalCore { proposer: Address::generate(e), vote_snapshot: 0, vote_end: 0, state };
    e.storage().persistent().set(&ProposalStorageKey::Proposal(id.clone()), &core);
    id
}

/// Writes a new timelock address directly, as a custom setter would.
fn switch_timelock(s: &Setup) {
    let new_timelock = s.e.register(MockTimelock, (MIN_DELAY,));
    s.e.as_contract(&s.governor.address, || {
        s.e.storage().instance().set(&GovernorTimelockStorageKey::Timelock, &new_timelock);
    });
}

// ################## TIMELOCK ADDRESS ##################

#[test]
fn timelock_returns_stored_address() {
    let s = setup(false);
    assert_eq!(s.governor.timelock(), s.timelock.address);
    s.e.as_contract(&s.governor.address, || {
        assert!(s.e.storage().instance().has(&GovernorTimelockStorageKey::Timelock));
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4225)")] // GovernorError::TimelockAlreadySet
fn set_timelock_fails_when_already_set() {
    let s = setup(false);
    s.e.as_contract(&s.governor.address, || {
        set_timelock(&s.e, &Address::generate(&s.e));
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4224)")] // GovernorError::TimelockNotSet
fn get_timelock_fails_when_not_set() {
    let (e, contract) = setup_env();
    e.as_contract(&contract, || {
        timelock_control::get_timelock(&e);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4224)")] // GovernorError::TimelockNotSet
fn queue_fails_when_timelock_not_set() {
    let (e, contract) = setup_env();
    e.as_contract(&contract, || {
        timelock_control::queue(&e, Vec::new(&e), &zero(&e), 1000, ProposalState::Succeeded);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4224)")] // GovernorError::TimelockNotSet
fn execute_fails_when_timelock_not_set() {
    let (e, contract) = setup_env();
    e.as_contract(&contract, || {
        timelock_control::execute(
            &e,
            Vec::new(&e),
            &zero(&e),
            &Address::generate(&e),
            ProposalState::Queued,
        );
    });
}

#[test]
fn cancel_works_without_timelock_when_not_queued() {
    let (e, contract) = setup_env();
    e.as_contract(&contract, || {
        let actions = vec![&e, action(&e, &Address::generate(&e), "f", Vec::new(&e))];
        let id = store_proposal(&e, &actions, ProposalState::Pending);

        timelock_control::cancel(&e, actions, &zero(&e));

        assert_eq!(get_proposal_core(&e, &id).state, ProposalState::Canceled);
    });
}

// ################## EXECUTE: WHO MAY EXECUTE ##################

#[test]
#[should_panic(expected = "Error(Contract, #4226)")] // GovernorError::UnauthorizedExecutor
fn execute_fails_when_executor_is_not_the_timelock() {
    let s = setup(true);
    let eta = s.now() + MIN_DELAY;
    s.queue(&s.p, MIN_DELAY);
    s.e.ledger().set_sequence_number(eta);

    // `mock_all_auths` is on, so only the address comparison can reject this.
    s.governor.execute(&s.p.actions, &s.p.description_hash, &Address::generate(&s.e));
}

#[test]
#[should_panic(expected = "Error(Auth, InvalidAction)")]
fn execute_fails_when_timelock_does_not_authorize() {
    let s = setup(true);
    let eta = s.now() + MIN_DELAY;
    s.queue(&s.p, MIN_DELAY);
    s.e.ledger().set_sequence_number(eta);

    // Passing the timelock's address directly, without the timelock making
    // the call, must fail its authorization.
    s.e.set_auths(&[]);
    s.governor.execute(&s.p.actions, &s.p.description_hash, &s.timelock.address);
}

#[test]
fn full_lifecycle_needs_no_signatures() {
    let s = setup(true);

    // From here on no authorization is mocked. The governor is the direct
    // caller of the timelock's `schedule`, and the timelock is the direct
    // caller of the governor's `execute`, so neither needs a signature.
    s.e.set_auths(&[]);
    let eta = s.now() + MIN_DELAY;
    s.queue(&s.p, MIN_DELAY);
    s.e.ledger().set_sequence_number(eta);
    s.execute_through_timelock(&s.p);

    assert_eq!(s.state(&s.p), ProposalState::Executed);
    assert_eq!(s.target.calls(), 1);
}

#[test]
#[should_panic(expected = "Error(Contract, #4207)")] // GovernorError::ProposalNotQueued
fn execute_fails_when_not_queued() {
    let s = setup(true);
    s.governor.execute(&s.p.actions, &s.p.description_hash, &s.timelock.address);
}

#[test]
#[should_panic(expected = "Error(Contract, #4207)")] // GovernorError::ProposalNotQueued
fn execute_helper_fails_when_succeeded_but_not_queued() {
    let (e, contract) = setup_env();
    e.as_contract(&contract, || {
        let timelock = Address::generate(&e);
        set_timelock(&e, &timelock);
        let actions = vec![&e, action(&e, &Address::generate(&e), "f", Vec::new(&e))];
        store_proposal(&e, &actions, ProposalState::Pending);

        // The helper requires `Queued` whatever state it is given.
        timelock_control::execute(&e, actions, &zero(&e), &timelock, ProposalState::Succeeded);
    });
}

// ################## QUEUE / EXECUTE: BOTH SIDES ##################

#[test]
fn queue_emits_events_and_schedules_recomputable_id() {
    let s = setup(true);
    let eta = s.now() + MIN_DELAY;
    s.queue(&s.p, MIN_DELAY);

    // Read the events before any other call: `all()` returns the events of
    // the last top-level call only.
    let events = s.e.events().all();
    let operation_id = s.operation_id(&s.p);
    assert_eq!(events.events().len(), 2);
    assert_eq!(
        events.events().first().unwrap(),
        &ProposalQueued { proposal_id: s.p.id.clone(), eta }.to_xdr(&s.e, &s.governor.address)
    );
    assert_eq!(
        events.events().get(1).unwrap(),
        &OperationScheduled {
            id: operation_id.clone(),
            target: s.governor.address.clone(),
            function: Symbol::new(&s.e, "execute"),
            args: s.callback_args(&s.p),
            predecessor: zero(&s.e),
            salt: s.p.description_hash.clone(),
            delay: MIN_DELAY,
        }
        .to_xdr(&s.e, &s.timelock.address)
    );

    assert_eq!(s.state(&s.p), ProposalState::Queued);
    assert_eq!(s.timelock.get_operation_state(&operation_id), OperationState::Waiting);
    assert_eq!(s.timelock.get_operation_ledger(&operation_id), eta);
}

#[test]
fn execute_emits_events() {
    let s = setup(true);
    let eta = s.now() + MIN_DELAY;
    s.queue(&s.p, MIN_DELAY);
    s.e.ledger().set_sequence_number(eta);

    s.execute_through_timelock(&s.p);

    let events = s.e.events().all();
    assert_eq!(events.events().len(), 2);
    assert_eq!(
        events.events().first().unwrap(),
        &OperationExecuted {
            id: s.operation_id(&s.p),
            target: s.governor.address.clone(),
            function: Symbol::new(&s.e, "execute"),
            args: s.callback_args(&s.p),
            predecessor: zero(&s.e),
            salt: s.p.description_hash.clone(),
        }
        .to_xdr(&s.e, &s.timelock.address)
    );
    assert_eq!(
        events.events().get(1).unwrap(),
        &ProposalExecuted { proposal_id: s.p.id.clone() }.to_xdr(&s.e, &s.governor.address)
    );

    assert_eq!(s.state(&s.p), ProposalState::Executed);
    assert_eq!(s.operation_state(&s.p), OperationState::Done);
    assert_eq!(s.target.calls(), 1);
}

#[test]
fn operation_becomes_ready_exactly_at_eta() {
    let s = setup(true);
    let eta = s.now() + MIN_DELAY;
    s.queue(&s.p, MIN_DELAY);

    s.e.ledger().set_sequence_number(eta - 1);
    assert_eq!(s.operation_state(&s.p), OperationState::Waiting);
    assert!(s.try_execute_through_timelock(&s.p));

    s.e.ledger().set_sequence_number(eta);
    assert_eq!(s.operation_state(&s.p), OperationState::Ready);
    s.execute_through_timelock(&s.p);
    assert_eq!(s.state(&s.p), ProposalState::Executed);
}

#[test]
#[should_panic(expected = "Error(Contract, #4002)")] // TimelockError::InvalidOperationState
fn execute_fails_before_eta() {
    let s = setup(true);
    let eta = s.now() + MIN_DELAY;
    s.queue(&s.p, MIN_DELAY);

    s.e.ledger().set_sequence_number(eta - 1);
    s.execute_through_timelock(&s.p);
}

#[test]
#[should_panic(expected = "Error(Contract, #4002)")] // TimelockError::InvalidOperationState
fn execute_twice_fails() {
    let s = setup(true);
    let eta = s.now() + MIN_DELAY;
    s.queue(&s.p, MIN_DELAY);
    s.e.ledger().set_sequence_number(eta);
    s.execute_through_timelock(&s.p);

    s.execute_through_timelock(&s.p);
}

#[test]
fn execute_can_be_retried_after_target_failure() {
    let s = setup(true);
    let eta = s.now() + MIN_DELAY;
    s.queue(&s.p, MIN_DELAY);
    s.e.ledger().set_sequence_number(eta);

    s.target.set_failing(&true);
    assert!(s.try_execute_through_timelock(&s.p));
    // The failed call changed neither side.
    assert_eq!(s.state(&s.p), ProposalState::Queued);
    assert_eq!(s.operation_state(&s.p), OperationState::Ready);

    s.target.set_failing(&false);
    s.execute_through_timelock(&s.p);
    assert_eq!(s.state(&s.p), ProposalState::Executed);
    assert_eq!(s.operation_state(&s.p), OperationState::Done);
}

#[test]
fn targets_see_governor_as_caller() {
    let s = setup_with_min_delay(MIN_DELAY);
    let p = s.propose(
        "guarded",
        vec![&s.e, s.governor.address.clone().into_val(&s.e)],
        "Guarded proposal",
    );
    s.pass(&[&p]);
    let eta = s.now() + MIN_DELAY;
    s.queue(&p, MIN_DELAY);
    s.e.ledger().set_sequence_number(eta);

    // No authorization is mocked: the target's `require_auth` on the governor
    // passes only because the governor makes the call.
    s.e.set_auths(&[]);
    s.execute_through_timelock(&p);
    assert_eq!(s.target.calls(), 1);
}

// ################## QUEUE: DELAY ##################

#[test]
#[should_panic(expected = "Error(Contract, #4001)")] // TimelockError::InsufficientDelay
fn queue_fails_below_min_delay() {
    let s = setup(true);
    s.queue(&s.p, MIN_DELAY - 1);
}

#[test]
#[should_panic(expected = "Error(Contract, #4001)")] // TimelockError::InsufficientDelay
fn queue_fails_with_zero_delay() {
    let s = setup(true);
    s.queue(&s.p, 0);
}

#[test]
fn queue_counts_delay_from_the_queuing_ledger() {
    let s = setup(true);
    // The queuer reads the ledger, but the transaction lands a few ledgers
    // later. The delay is counted from the ledger in which `queue` runs.
    s.e.ledger().set_sequence_number(s.now() + 3);
    let queuing_ledger = s.now();
    s.queue(&s.p, MIN_DELAY);

    let events = s.e.events().all();
    assert_eq!(
        events.events().first().unwrap(),
        &ProposalQueued { proposal_id: s.p.id.clone(), eta: queuing_ledger + MIN_DELAY }
            .to_xdr(&s.e, &s.governor.address)
    );
    assert_eq!(s.timelock.get_operation_ledger(&s.operation_id(&s.p)), queuing_ledger + MIN_DELAY);
}

#[test]
fn queue_failure_leaves_proposal_succeeded() {
    let s = setup(true);
    let result = s.governor.try_queue(
        &s.p.actions,
        &s.p.description_hash,
        &(MIN_DELAY - 1),
        &Address::generate(&s.e),
    );
    assert!(result.is_err());
    assert_eq!(s.state(&s.p), ProposalState::Succeeded);
    assert_eq!(s.operation_state(&s.p), OperationState::Unset);
}

#[test]
fn queue_with_zero_delay_and_zero_min_delay_is_ready_now() {
    let s = setup_with_min_delay(0);
    s.pass(&[&s.p]);

    s.queue(&s.p, 0);

    assert_eq!(s.operation_state(&s.p), OperationState::Ready);
    s.execute_through_timelock(&s.p);
    assert_eq!(s.state(&s.p), ProposalState::Executed);
}

#[test]
fn queue_with_max_delay_stays_waiting_and_can_be_cancelled() {
    let s = setup(true);
    s.queue(&s.p, u32::MAX);
    assert_eq!(s.timelock.get_operation_ledger(&s.operation_id(&s.p)), u32::MAX);
    assert_eq!(s.operation_state(&s.p), OperationState::Waiting);

    s.cancel(&s.p);
    assert_eq!(s.state(&s.p), ProposalState::Canceled);
    assert_eq!(s.operation_state(&s.p), OperationState::Unset);
}

#[test]
fn queue_two_proposals_with_same_description() {
    let s = setup_with_min_delay(MIN_DELAY);
    let other = s.propose("do_something", vec![&s.e, 43u32.into_val(&s.e)], "Timelocked proposal");
    assert_eq!(other.description_hash, s.p.description_hash);
    s.pass(&[&s.p, &other]);

    s.queue(&s.p, MIN_DELAY);
    s.queue(&other, MIN_DELAY);

    assert_ne!(s.operation_id(&s.p), s.operation_id(&other));
    assert_eq!(s.operation_state(&s.p), OperationState::Waiting);
    assert_eq!(s.operation_state(&other), OperationState::Waiting);
}

// ################## CANCEL ##################

#[test]
fn cancel_queued_emits_events() {
    let s = setup(true);
    s.queue(&s.p, MIN_DELAY);
    let operation_id = s.operation_id(&s.p);

    s.cancel(&s.p);

    let events = s.e.events().all();
    assert_eq!(events.events().len(), 2);
    assert_eq!(
        events.events().first().unwrap(),
        &OperationCancelled { id: operation_id.clone() }.to_xdr(&s.e, &s.timelock.address)
    );
    assert_eq!(
        events.events().get(1).unwrap(),
        &ProposalCancelled { proposal_id: s.p.id.clone() }.to_xdr(&s.e, &s.governor.address)
    );

    assert_eq!(s.state(&s.p), ProposalState::Canceled);
    assert_eq!(s.timelock.get_operation_state(&operation_id), OperationState::Unset);
}

#[test]
fn cancel_pending_proposal_does_not_call_the_timelock() {
    let s = setup(false);
    s.cancel(&s.p);

    // Only the governor's event: the timelock was not called.
    let events = s.e.events().all();
    assert_eq!(events.events().len(), 1);
    assert_eq!(
        events.events().first().unwrap(),
        &ProposalCancelled { proposal_id: s.p.id.clone() }.to_xdr(&s.e, &s.governor.address)
    );
    assert_eq!(s.state(&s.p), ProposalState::Canceled);
}

#[test]
#[should_panic(expected = "Error(Contract, #4200)")] // GovernorError::ProposalNotFound
fn cancel_fails_when_proposal_not_found() {
    let s = setup(false);
    let unknown =
        Proposal { description_hash: BytesN::from_array(&s.e, &[1u8; 32]), ..s.p.clone() };
    s.cancel(&unknown);
}

#[test]
#[should_panic(expected = "Error(Contract, #4209)")] // GovernorError::ProposalNotCancellable
fn cancel_executed_proposal_fails() {
    let s = setup(true);
    let eta = s.now() + MIN_DELAY;
    s.queue(&s.p, MIN_DELAY);
    s.e.ledger().set_sequence_number(eta);
    s.execute_through_timelock(&s.p);

    s.cancel(&s.p);
}

#[test]
#[should_panic(expected = "Error(Contract, #4002)")] // TimelockError::InvalidOperationState
fn cancel_fails_when_operation_was_cancelled_in_the_timelock() {
    let s = setup(true);
    s.queue(&s.p, MIN_DELAY);
    s.timelock.cancel(&s.operation_id(&s.p), &Address::generate(&s.e));

    s.cancel(&s.p);
}

#[test]
fn cancel_failure_leaves_proposal_queued() {
    let s = setup(true);
    s.queue(&s.p, MIN_DELAY);
    s.timelock.cancel(&s.operation_id(&s.p), &Address::generate(&s.e));

    let result =
        s.governor.try_cancel(&s.p.actions, &s.p.description_hash, &Address::generate(&s.e));
    assert!(result.is_err());
    assert_eq!(s.state(&s.p), ProposalState::Queued);
}

#[test]
fn cancelled_proposal_cannot_be_revived() {
    let s = setup(true);
    let eta = s.now() + MIN_DELAY;
    s.queue(&s.p, MIN_DELAY);
    s.cancel(&s.p);
    s.e.ledger().set_sequence_number(eta);

    // Its operation is gone from the timelock.
    assert!(s.try_execute_through_timelock(&s.p));
    // It can't be queued again.
    assert!(s
        .governor
        .try_queue(&s.p.actions, &s.p.description_hash, &MIN_DELAY, &Address::generate(&s.e),)
        .is_err());
    // The same proposal can't be created again.
    assert!(s
        .governor
        .try_propose(&s.p.actions, &s.p.description, &Address::generate(&s.e),)
        .is_err());
    assert_eq!(s.state(&s.p), ProposalState::Canceled);
}

// ################## AUTH ENTRIES ##################

/// Creates and passes a proposal calling `forwarder.forward(target, governor)`
/// with the given auth entries. The proposal is `Succeeded`, and no
/// authorization is mocked from here on.
fn pass_forward_proposal(s: &Setup, auth_entries: Vec<InvokerContractAuthEntry>) -> Proposal {
    let forwarder = s.e.register(Forwarder, ());
    let mut forward = action(
        &s.e,
        &forwarder,
        "forward",
        (s.target.address.clone(), s.governor.address.clone()).into_val(&s.e),
    );
    forward.auth_entries = auth_entries;
    let actions = vec![&s.e, forward];
    let description = String::from_str(&s.e, "Forward through the timelock");
    let description_hash = s.e.crypto().keccak256(&description.to_bytes()).to_bytes();
    let id = s.governor.propose(&actions, &description, &Address::generate(&s.e));
    let p = Proposal { actions, description, description_hash, id };
    s.pass(&[&p]);
    s.e.set_auths(&[]);
    p
}

/// The entry authorizing `target.guarded(governor)`.
fn guarded_entry(s: &Setup) -> InvokerContractAuthEntry {
    InvokerContractAuthEntry::Contract(SubContractInvocation {
        context: ContractContext {
            contract: s.target.address.clone(),
            fn_name: Symbol::new(&s.e, "guarded"),
            args: vec![&s.e, s.governor.address.clone().into_val(&s.e)],
        },
        sub_invocations: vec![&s.e],
    })
}

#[test]
fn timelock_path_applies_auth_entries() {
    let s = setup(false);
    let p = pass_forward_proposal(&s, vec![&s.e, guarded_entry(&s)]);

    let eta = s.now() + MIN_DELAY;
    s.queue(&p, MIN_DELAY);
    s.e.ledger().set_sequence_number(eta);
    s.execute_through_timelock(&p);

    assert_eq!(s.state(&p), ProposalState::Executed);
    assert_eq!(s.target.calls(), 1);
}

#[test]
fn timelock_path_fails_without_auth_entries() {
    let s = setup(false);
    let p = pass_forward_proposal(&s, vec![&s.e]);

    let eta = s.now() + MIN_DELAY;
    s.queue(&p, MIN_DELAY);
    s.e.ledger().set_sequence_number(eta);

    assert!(s.try_execute_through_timelock(&p));
    assert_eq!(s.state(&p), ProposalState::Queued);
    assert_eq!(s.operation_state(&p), OperationState::Ready);
    assert_eq!(s.target.calls(), 0);
}

#[test]
fn cancel_queued_proposal_with_auth_entries() {
    let s = setup(false);
    let p = pass_forward_proposal(&s, vec![&s.e, guarded_entry(&s)]);
    s.queue(&p, MIN_DELAY);
    assert_eq!(s.operation_state(&p), OperationState::Waiting);

    s.cancel(&p);

    assert_eq!(s.state(&p), ProposalState::Canceled);
    assert_eq!(s.operation_state(&p), OperationState::Unset);
}

// ################## CHANGING THE TIMELOCK ##################

#[test]
#[should_panic(expected = "Error(Contract, #4226)")] // GovernorError::UnauthorizedExecutor
fn switching_timelock_strands_queued_execute() {
    let s = setup(true);
    let eta = s.now() + MIN_DELAY;
    s.queue(&s.p, MIN_DELAY);
    switch_timelock(&s);
    s.e.ledger().set_sequence_number(eta);

    // The old timelock runs the old operation, but it is no longer the
    // allowed executor.
    s.execute_through_timelock(&s.p);
}

#[test]
#[should_panic(expected = "Error(Contract, #4002)")] // TimelockError::InvalidOperationState
fn switching_timelock_strands_queued_cancel() {
    let s = setup(true);
    s.queue(&s.p, MIN_DELAY);
    switch_timelock(&s);

    // The recomputed ID goes to the new timelock, which has no such operation.
    s.cancel(&s.p);
}
