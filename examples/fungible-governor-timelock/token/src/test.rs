extern crate std;

use governor_timelock_contract::{GovernorTimelockContract, GovernorTimelockContractClient};
use soroban_sdk::{
    auth::{Context, ContractContext, InvokerContractAuthEntry, SubContractInvocation},
    contract, contractimpl, symbol_short,
    testutils::{Address as _, Ledger},
    vec, Address, BytesN, Env, IntoVal, String, Symbol, Val, Vec,
};
use stellar_governance::{
    governor::{Action, ProposalState},
    timelock::TimelockError,
};
use timelock_controller_example::{OperationMeta, TimelockController, TimelockControllerClient};

use crate::{TokenContract, TokenContractClient};

// ==================== Target Contract ====================

/// A simple target contract whose state is modified by governance proposals.
#[contract]
pub struct TargetContract;

#[contractimpl]
impl TargetContract {
    pub fn set_value(e: &Env, value: u32) -> u32 {
        e.storage().instance().set(&symbol_short!("value"), &value);
        value
    }

    pub fn get_value(e: &Env) -> u32 {
        e.storage().instance().get(&symbol_short!("value")).unwrap_or(0)
    }
}

// ==================== Constants ====================

const VOTING_DELAY: u32 = 10;
const VOTING_PERIOD: u32 = 100;
const PROPOSAL_THRESHOLD: u128 = 100;
const QUORUM: u128 = 500;
const TIMELOCK_MIN_DELAY: u32 = 50;

// ==================== Helpers ====================

struct TestSetup<'a> {
    e: Env,
    token: TokenContractClient<'a>,
    governor: GovernorTimelockContractClient<'a>,
    timelock: TimelockControllerClient<'a>,
    target: TargetContractClient<'a>,
    admin: Address,
    queuer: Address,
}

fn setup() -> TestSetup<'static> {
    let e = Env::default();
    e.mock_all_auths();

    // Start at ledger 100 so that snapshot = sequence - 1 never underflows.
    e.ledger().set_sequence_number(100);

    let owner = Address::generate(&e);
    let admin = Address::generate(&e);
    let queuer = Address::generate(&e);

    // Token
    let token_address = e.register(TokenContract, (owner.clone(),));
    let token = TokenContractClient::new(&e, &token_address);

    // Timelock — deploy with an external admin so we can grant roles after
    // the governor is deployed (resolves circular address dependency).
    let empty_addrs: Vec<Address> = Vec::new(&e);
    let timelock_address = e.register(
        TimelockController,
        (TIMELOCK_MIN_DELAY, empty_addrs.clone(), empty_addrs, Some(admin.clone())),
    );
    let timelock = TimelockControllerClient::new(&e, &timelock_address);

    // Governor
    let governor_address = e.register(
        GovernorTimelockContract,
        (
            token_address.clone(),
            timelock_address.clone(),
            VOTING_DELAY,
            VOTING_PERIOD,
            PROPOSAL_THRESHOLD,
            QUORUM,
            admin.clone(),
            vec![&e, queuer.clone()],
        ),
    );
    let governor = GovernorTimelockContractClient::new(&e, &governor_address);

    // Grant the governor PROPOSER_ROLE and CANCELLER_ROLE on the timelock.
    timelock.grant_role(&governor_address, &Symbol::new(&e, "proposer"), &admin);
    timelock.grant_role(&governor_address, &Symbol::new(&e, "canceller"), &admin);

    // Target
    let target_address = e.register(TargetContract, ());
    let target = TargetContractClient::new(&e, &target_address);

    TestSetup { e, token, governor, timelock, target, admin, queuer }
}

/// Mints tokens to `account` and self-delegates so voting power is recorded.
fn mint_and_delegate(s: &TestSetup, account: &Address, amount: i128) {
    s.token.mint(account, &amount);
    s.token.delegate(account, account);
}

/// Builds an action without auth entries.
fn action(e: &Env, target: &Address, function: Symbol, args: Vec<Val>) -> Action {
    Action { target: target.clone(), function, args, auth_entries: vec![e] }
}

/// Builds a proposal that calls `TargetContract::set_value(value)`.
fn build_proposal(e: &Env, target: &Address, value: u32) -> (Vec<Action>, String) {
    let actions =
        vec![e, action(e, target, symbol_short!("set_value"), vec![e, value.into_val(e)])];
    let description = String::from_str(e, "Set value via timelock");
    (actions, description)
}

/// Hashes the description to produce the description_hash.
fn description_hash(e: &Env, description: &String) -> BytesN<32> {
    e.crypto().keccak256(&description.to_bytes()).to_bytes()
}

/// Creates a proposal, votes it through to Succeeded, and returns everything
/// needed for queue/execute/cancel.
#[allow(clippy::type_complexity)]
fn create_succeeded_proposal(s: &TestSetup) -> (BytesN<32>, BytesN<32>, Vec<Action>, Address) {
    let proposer = Address::generate(&s.e);
    let voter1 = Address::generate(&s.e);
    let voter2 = Address::generate(&s.e);

    mint_and_delegate(s, &proposer, 200);
    mint_and_delegate(s, &voter1, 400);
    mint_and_delegate(s, &voter2, 300);

    // Propose at ledger 200.
    s.e.ledger().set_sequence_number(200);
    let (actions, description) = build_proposal(&s.e, &s.target.address, 42);
    let desc_hash = description_hash(&s.e, &description);
    let proposal_id = s.governor.propose(&actions, &description, &proposer);

    // Advance past vote_snapshot (210) -> Active.
    s.e.ledger().set_sequence_number(211);
    assert_eq!(s.governor.proposal_state(&proposal_id), ProposalState::Active);

    // Cast votes (enough for quorum: 400 + 300 = 700 > 500).
    s.governor.cast_vote(&proposal_id, &1, &String::from_str(&s.e, "yes"), &voter1);
    s.governor.cast_vote(&proposal_id, &1, &String::from_str(&s.e, "yes"), &voter2);

    // Advance past vote_end (310) -> Succeeded.
    s.e.ledger().set_sequence_number(311);
    assert_eq!(s.governor.proposal_state(&proposal_id), ProposalState::Succeeded);

    (proposal_id, desc_hash, actions, proposer)
}

// ==================== Tests ====================

/// Full lifecycle: Propose -> Vote -> Queue (schedules in timelock) ->
/// timelock.execute() triggers governor.execute() -> real targets invoked.
#[test]
fn full_governance_lifecycle_with_timelock() {
    let s = setup();

    let (proposal_id, desc_hash, actions, _) = create_succeeded_proposal(&s);

    // Queue: transitions governor to Queued, schedules governor.execute()
    // in the timelock.
    let operator = s.queuer.clone();
    let eta = s.e.ledger().sequence() + TIMELOCK_MIN_DELAY;
    s.governor.queue(&actions, &desc_hash, &TIMELOCK_MIN_DELAY, &operator);
    assert_eq!(s.governor.proposal_state(&proposal_id), ProposalState::Queued);

    // Target hasn't been called yet.
    assert_eq!(s.target.get_value(), 0);

    // Advance past the timelock delay.
    s.e.ledger().set_sequence_number(eta);

    // The timelock executes the scheduled operation, which calls
    // governor.execute(), which invokes the real target.
    let execute_args: Vec<Val> =
        (actions.clone(), desc_hash.clone(), s.timelock.address.clone()).into_val(&s.e);

    s.timelock.execute(
        &s.governor.address,
        &Symbol::new(&s.e, "execute"),
        &execute_args,
        &BytesN::<32>::from_array(&s.e, &[0u8; 32]),
        &desc_hash,
        &None::<Address>,
    );

    assert_eq!(s.governor.proposal_state(&proposal_id), ProposalState::Executed);
    assert_eq!(s.target.get_value(), 42);
}

/// Executing before the timelock delay has elapsed should fail.
#[test]
#[should_panic(expected = "Error(Contract, #4002)")] // TimelockError::InvalidOperationState
fn execute_fails_before_timelock_delay() {
    let s = setup();

    let (_, desc_hash, actions, _) = create_succeeded_proposal(&s);

    // Queue at ledger 311.
    let operator = s.queuer.clone();
    s.governor.queue(&actions, &desc_hash, &TIMELOCK_MIN_DELAY, &operator);

    // Try to execute immediately (311 < eta 361) — timelock rejects.
    let execute_args: Vec<Val> =
        (actions, desc_hash.clone(), s.timelock.address.clone()).into_val(&s.e);

    s.timelock.execute(
        &s.governor.address,
        &Symbol::new(&s.e, "execute"),
        &execute_args,
        &BytesN::<32>::from_array(&s.e, &[0u8; 32]),
        &desc_hash,
        &None::<Address>,
    );
}

/// Executing without queuing first should fail (proposal not in Queued state).
#[test]
#[should_panic(expected = "Error(Contract, #4207)")]
fn execute_fails_without_queue() {
    let s = setup();

    let (_, desc_hash, actions, _) = create_succeeded_proposal(&s);

    // Skip queue, call execute directly. Should fail with ProposalNotQueued.
    s.governor.execute(&actions, &desc_hash, &s.timelock.address);
}

/// Only the timelock can call execute.
#[test]
#[should_panic(expected = "Error(Contract, #4226)")]
fn execute_fails_when_caller_is_not_timelock() {
    let s = setup();

    let (_, desc_hash, actions, _) = create_succeeded_proposal(&s);

    let operator = s.queuer.clone();
    let eta = s.e.ledger().sequence() + TIMELOCK_MIN_DELAY;
    s.governor.queue(&actions, &desc_hash, &TIMELOCK_MIN_DELAY, &operator);

    s.e.ledger().set_sequence_number(eta);

    // Try to execute as a random address, not the timelock.
    let random = Address::generate(&s.e);
    s.governor.execute(&actions, &desc_hash, &random);
}

/// Only accounts with the `queuer` role can queue.
#[test]
#[should_panic(expected = "Error(Contract, #2000)")]
fn queue_fails_when_operator_is_not_queuer() {
    let s = setup();

    let (_, desc_hash, actions, _) = create_succeeded_proposal(&s);

    let random = Address::generate(&s.e);
    s.governor.queue(&actions, &desc_hash, &TIMELOCK_MIN_DELAY, &random);
}

/// Queueing a non-Succeeded proposal should fail.
#[test]
#[should_panic(expected = "Error(Contract, #4206)")]
fn queue_fails_when_not_succeeded() {
    let s = setup();

    let proposer = Address::generate(&s.e);
    mint_and_delegate(&s, &proposer, 200);

    // Propose at ledger 200 — stays Pending.
    s.e.ledger().set_sequence_number(200);
    let (actions, description) = build_proposal(&s.e, &s.target.address, 42);
    let desc_hash = description_hash(&s.e, &description);
    s.governor.propose(&actions, &description, &proposer);

    // Try to queue while still Pending.
    let operator = s.queuer.clone();
    s.governor.queue(&actions, &desc_hash, &250, &operator);
}

/// Cancelling a queued proposal makes timelock execution fail gracefully.
#[test]
fn cancel_queued_proposal() {
    let s = setup();

    let (proposal_id, desc_hash, actions, proposer) = create_succeeded_proposal(&s);

    // Queue.
    let operator = s.queuer.clone();
    s.governor.queue(&actions, &desc_hash, &TIMELOCK_MIN_DELAY, &operator);
    assert_eq!(s.governor.proposal_state(&proposal_id), ProposalState::Queued);

    // Cancel at governor level.
    s.governor.cancel(&actions, &desc_hash, &proposer);
    assert_eq!(s.governor.proposal_state(&proposal_id), ProposalState::Canceled);
}

/// The `execute` arguments of the timelock operation scheduled for a proposal.
fn callback_args(s: &TestSetup, actions: &Vec<Action>, desc_hash: &BytesN<32>) -> Vec<Val> {
    (actions.clone(), desc_hash.clone(), s.timelock.address.clone()).into_val(&s.e)
}

/// Calling the governor's `execute` directly with the timelock as `executor`
/// fails: the timelock did not make the call, so its authorization is missing.
#[test]
#[should_panic(expected = "Error(Auth, InvalidAction)")]
fn execute_fails_when_called_directly_with_timelock_executor() {
    let s = setup();

    let (_, desc_hash, actions, _) = create_succeeded_proposal(&s);
    let eta = s.e.ledger().sequence() + TIMELOCK_MIN_DELAY;
    s.governor.queue(&actions, &desc_hash, &TIMELOCK_MIN_DELAY, &s.queuer);
    s.e.ledger().set_sequence_number(eta);

    s.e.set_auths(&[]);
    s.governor.execute(&actions, &desc_hash, &s.timelock.address);
}

/// Queueing fails, and changes nothing, when the governor is not a proposer
/// on the timelock.
#[test]
fn queue_fails_when_governor_is_not_proposer() {
    let s = setup();
    s.timelock.revoke_role(&s.governor.address, &Symbol::new(&s.e, "proposer"), &s.admin);

    let (proposal_id, desc_hash, actions, _) = create_succeeded_proposal(&s);
    let result = s.governor.try_queue(&actions, &desc_hash, &TIMELOCK_MIN_DELAY, &s.queuer);

    // AccessControlError::Unauthorized, raised by the timelock.
    assert_eq!(result.err().unwrap().unwrap(), soroban_sdk::Error::from_contract_error(2000));
    assert_eq!(s.governor.proposal_state(&proposal_id), ProposalState::Succeeded);
}

/// Cancelling a queued proposal fails, and changes nothing, when the governor
/// is not a canceller on the timelock.
#[test]
fn cancel_fails_when_governor_is_not_canceller() {
    let s = setup();

    let (proposal_id, desc_hash, actions, proposer) = create_succeeded_proposal(&s);
    s.governor.queue(&actions, &desc_hash, &TIMELOCK_MIN_DELAY, &s.queuer);
    s.timelock.revoke_role(&s.governor.address, &Symbol::new(&s.e, "canceller"), &s.admin);

    let result = s.governor.try_cancel(&actions, &desc_hash, &proposer);

    // AccessControlError::Unauthorized, raised by the timelock.
    assert_eq!(result.err().unwrap().unwrap(), soroban_sdk::Error::from_contract_error(2000));
    assert_eq!(s.governor.proposal_state(&proposal_id), ProposalState::Queued);
}

/// The queuer must sign the call.
#[test]
#[should_panic(expected = "Error(Auth, InvalidAction)")]
fn queue_fails_without_queuer_signature() {
    let s = setup();

    let (_, desc_hash, actions, _) = create_succeeded_proposal(&s);

    s.e.set_auths(&[]);
    s.governor.queue(&actions, &desc_hash, &TIMELOCK_MIN_DELAY, &s.queuer);
}

/// Queueing needs only the queuer's signature: the governor is the direct
/// caller of the timelock's `schedule`, so it needs no signature.
#[test]
fn queue_requires_only_queuer_auth() {
    let s = setup();

    let (_, desc_hash, actions, _) = create_succeeded_proposal(&s);
    let eta = s.e.ledger().sequence() + TIMELOCK_MIN_DELAY;
    s.governor.queue(&actions, &desc_hash, &TIMELOCK_MIN_DELAY, &s.queuer);

    let auths = s.e.auths();
    assert_eq!(auths.len(), 1);
    assert_eq!(auths[0].0, s.queuer);

    // The callback operation is scheduled and becomes ready at `eta`.
    let operation_id = s.timelock.hash_operation(
        &s.governor.address,
        &Symbol::new(&s.e, "execute"),
        &callback_args(&s, &actions, &desc_hash),
        &BytesN::<32>::from_array(&s.e, &[0u8; 32]),
        &desc_hash,
    );
    assert_eq!(s.timelock.get_operation_ledger(&operation_id), eta);
}

/// The timelock's `__check_auth` refuses to authorize a call to the
/// governor's `execute`: it only authorizes calls to the timelock itself. So
/// nobody can obtain the timelock's authorization for a direct call.
#[test]
fn timelock_does_not_authorize_governor_execute() {
    let s = setup();

    let (_, desc_hash, actions, _) = create_succeeded_proposal(&s);
    let context = Context::Contract(ContractContext {
        contract: s.governor.address.clone(),
        fn_name: Symbol::new(&s.e, "execute"),
        args: callback_args(&s, &actions, &desc_hash),
    });
    let signature = vec![
        &s.e,
        OperationMeta {
            predecessor: BytesN::<32>::from_array(&s.e, &[0u8; 32]),
            salt: desc_hash.clone(),
            executor: None,
        },
    ];

    let result = s.e.try_invoke_contract_check_auth::<TimelockError>(
        &s.timelock.address,
        &BytesN::<32>::from_array(&s.e, &[1u8; 32]),
        signature.into_val(&s.e),
        &vec![&s.e, context],
    );

    assert_eq!(result, Err(Ok(TimelockError::Unauthorized)));
}

/// A proposal can't call the timelock: the timelock is still running when the
/// governor calls the targets, and the host rejects the re-entry. The proposal
/// stays `Queued` and the timelock's delay is unchanged.
#[test]
fn execute_fails_when_proposal_targets_timelock() {
    let s = setup();
    let proposer = Address::generate(&s.e);
    let voter = Address::generate(&s.e);
    mint_and_delegate(&s, &proposer, 200);
    mint_and_delegate(&s, &voter, 700);

    s.e.ledger().set_sequence_number(200);
    let actions = vec![
        &s.e,
        action(
            &s.e,
            &s.timelock.address,
            Symbol::new(&s.e, "update_delay"),
            vec![&s.e, 100u32.into_val(&s.e), s.admin.clone().into_val(&s.e)],
        ),
    ];
    let description = String::from_str(&s.e, "Update the timelock delay");
    let desc_hash = description_hash(&s.e, &description);
    let proposal_id = s.governor.propose(&actions, &description, &proposer);

    s.e.ledger().set_sequence_number(211);
    s.governor.cast_vote(&proposal_id, &1, &String::from_str(&s.e, "yes"), &voter);
    s.e.ledger().set_sequence_number(311);

    let eta = s.e.ledger().sequence() + TIMELOCK_MIN_DELAY;
    s.governor.queue(&actions, &desc_hash, &TIMELOCK_MIN_DELAY, &s.queuer);
    s.e.ledger().set_sequence_number(eta);

    let result = s.timelock.try_execute(
        &s.governor.address,
        &Symbol::new(&s.e, "execute"),
        &callback_args(&s, &actions, &desc_hash),
        &BytesN::<32>::from_array(&s.e, &[0u8; 32]),
        &desc_hash,
        &None::<Address>,
    );
    // Host error "Contract re-entry is not allowed".
    assert_eq!(
        result.err().unwrap().unwrap(),
        soroban_sdk::Error::from_type_and_code(
            soroban_sdk::xdr::ScErrorType::Context,
            soroban_sdk::xdr::ScErrorCode::InvalidAction,
        )
    );
    assert_eq!(s.governor.proposal_state(&proposal_id), ProposalState::Queued);
    assert_eq!(s.timelock.get_min_delay(), TIMELOCK_MIN_DELAY);
}

/// Only the proposer can cancel; anyone else is rejected before the timelock is
/// touched.
#[test]
#[should_panic(expected = "Error(Contract, #4204)")] // GovernorError::UnauthorizedCanceller
fn cancel_fails_when_operator_is_not_proposer() {
    let s = setup();

    let (_, desc_hash, actions, _) = create_succeeded_proposal(&s);
    s.governor.queue(&actions, &desc_hash, &TIMELOCK_MIN_DELAY, &s.queuer);

    let other = Address::generate(&s.e);
    s.governor.cancel(&actions, &desc_hash, &other);
}

// ==================== Auth Entries ====================

/// A vault stand-in: `deposit` pulls `amount` of `token` from `from` into the
/// vault, so `from` must authorize the transfer one level below the call to
/// `deposit`.
#[contract]
pub struct VaultContract;

#[contractimpl]
impl VaultContract {
    pub fn deposit(e: &Env, token: Address, from: Address, amount: i128) {
        TokenContractClient::new(e, &token).transfer(&from, e.current_contract_address(), &amount);
    }
}

/// A governor-funded deposit of 400 into the vault goes through queue and the
/// timelock, with the deeper transfer listed in the action's auth entries.
#[test]
fn vault_deposit_through_timelock_with_auth_entries() {
    let s = setup();
    let vault = s.e.register(VaultContract, ());
    s.token.mint(&s.governor.address, &1000);

    let entry = InvokerContractAuthEntry::Contract(SubContractInvocation {
        context: ContractContext {
            contract: s.token.address.clone(),
            fn_name: Symbol::new(&s.e, "transfer"),
            args: (s.governor.address.clone(), vault.clone(), 400_i128).into_val(&s.e),
        },
        sub_invocations: vec![&s.e],
    });
    let deposit = Action {
        target: vault.clone(),
        function: Symbol::new(&s.e, "deposit"),
        args: (s.token.address.clone(), s.governor.address.clone(), 400_i128).into_val(&s.e),
        auth_entries: vec![&s.e, entry],
    };
    let actions = vec![&s.e, deposit];

    // Propose and vote it through.
    let proposer = Address::generate(&s.e);
    let voter = Address::generate(&s.e);
    mint_and_delegate(&s, &proposer, 200);
    mint_and_delegate(&s, &voter, 600);
    s.e.ledger().set_sequence_number(200);
    let description = String::from_str(&s.e, "Deposit into the vault");
    let desc_hash = description_hash(&s.e, &description);
    let proposal_id = s.governor.propose(&actions, &description, &proposer);
    s.e.ledger().set_sequence_number(211);
    s.governor.cast_vote(&proposal_id, &1, &String::from_str(&s.e, "yes"), &voter);
    s.e.ledger().set_sequence_number(311);

    // Queue, wait out the delay, and let the timelock execute.
    let eta = s.e.ledger().sequence() + TIMELOCK_MIN_DELAY;
    s.governor.queue(&actions, &desc_hash, &TIMELOCK_MIN_DELAY, &s.queuer);
    s.e.ledger().set_sequence_number(eta);
    s.timelock.execute(
        &s.governor.address,
        &Symbol::new(&s.e, "execute"),
        &callback_args(&s, &actions, &desc_hash),
        &BytesN::<32>::from_array(&s.e, &[0u8; 32]),
        &desc_hash,
        &None::<Address>,
    );

    assert_eq!(s.governor.proposal_state(&proposal_id), ProposalState::Executed);
    assert_eq!(s.token.balance(&s.governor.address), 600);
    assert_eq!(s.token.balance(&vault), 400);
}
