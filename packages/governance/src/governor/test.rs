extern crate std;

use soroban_sdk::{
    auth::{ContractContext, InvokerContractAuthEntry, SubContractInvocation},
    contract, contractimpl, panic_with_error,
    testutils::{Address as _, Events, Ledger},
    vec,
    xdr::{ScErrorCode, ScErrorType},
    Address, BytesN, Env, Event, IntoVal, String, Symbol, TryFromVal, Val, Vec,
};

use crate::governor::{
    cancel, cast_vote, count_vote, execute, get_proposal_deadline, get_proposal_proposer,
    get_proposal_snapshot, get_proposal_state, get_proposal_threshold, get_proposal_vote_counts,
    get_quorum, get_voting_delay, get_voting_period, has_voted, hash_proposal, outcome_pending,
    propose, queue, quorum_reached, set_name, set_proposal_threshold, set_quorum,
    set_token_contract, set_version, set_voting_delay, set_voting_period, tally_succeeded, Action,
    Governor, GovernorError, GovernorQueries, GovernorSettings, ProposalCore, ProposalCreated,
    ProposalQueued, ProposalSettings, ProposalState, ProposalStorageKey, VOTE_ABSTAIN,
    VOTE_AGAINST, VOTE_FOR,
};

#[contract]
pub(crate) struct MockContract;

/// A mock token contract that implements `get_votes_at_checkpoint`.
/// The voting power to return is stored under the `"power"` key. It is only
/// returned for ledgers at or after the one stored under `"since"` (0 if
/// unset), so tests can tell which ledger was queried.
#[contract]
pub(crate) struct MockTokenContract;

#[contractimpl]
impl MockTokenContract {
    pub fn get_votes_at_checkpoint(e: &Env, _account: Address, ledger: u32) -> u128 {
        let since: u32 = e.storage().instance().get(&Symbol::new(e, "since")).unwrap_or(0);
        if ledger < since {
            return 0;
        }
        e.storage().instance().get(&Symbol::new(e, "power")).unwrap_or(0)
    }
}

pub(crate) fn setup_env() -> (Env, Address) {
    let e = Env::default();
    e.mock_all_auths();
    let contract_address = e.register(MockContract, ());
    (e, contract_address)
}

/// Sets up a governor contract with a mock token contract.
/// Returns (env, governor_address, token_address).
pub(crate) fn setup_env_with_token() -> (Env, Address, Address) {
    let e = Env::default();
    e.mock_all_auths();
    // Start at ledger 100 so that `propose()` can safely compute
    // `snapshot = sequence - 1` without underflow.
    e.ledger().set_sequence_number(100);
    let contract_address = e.register(MockContract, ());
    let token_address = e.register(MockTokenContract, ());
    e.as_contract(&contract_address, || {
        set_token_contract(&e, &token_address);
    });
    (e, contract_address, token_address)
}

/// Builds the [`ProposalSettings`] from the stored configuration, the same
/// values the default `Governor::propose` passes when no getter is overridden.
pub(crate) fn stored_settings(e: &Env) -> ProposalSettings {
    ProposalSettings {
        threshold: get_proposal_threshold(e),
        voting_delay: get_voting_delay(e),
        voting_period: get_voting_period(e),
    }
}

/// Returns the proposal state exactly as the default
/// `GovernorQueries::proposal_state` computes it.
pub(crate) fn default_state(e: &Env, proposal_id: &BytesN<32>) -> ProposalState {
    let succeeded = outcome_pending(e, proposal_id) && {
        let quorum = get_quorum(e, get_proposal_snapshot(e, proposal_id));
        quorum_reached(e, proposal_id, quorum) && tally_succeeded(e, proposal_id)
    };
    get_proposal_state(e, proposal_id, succeeded)
}

/// Sets the voting power the mock token contract will return.
pub(crate) fn set_mock_voting_power(e: &Env, token_address: &Address, power: u128) {
    e.as_contract(token_address, || {
        e.storage().instance().set(&Symbol::new(e, "power"), &power);
    });
}

/// Makes the mock token contract return its voting power only for ledgers at
/// or after `since`, as if the votes were gained in ledger `since`.
pub(crate) fn set_mock_voting_power_since(e: &Env, token_address: &Address, since: u32) {
    e.as_contract(token_address, || {
        e.storage().instance().set(&Symbol::new(e, "since"), &since);
    });
}

/// Initializes a governor with standard config for proposal tests.
pub(crate) fn setup_governor_config(e: &Env, contract_address: &Address) {
    e.as_contract(contract_address, || {
        set_name(e, String::from_str(e, "TestGov"));
        set_version(e, String::from_str(e, "1.0.0"));
        set_proposal_threshold(e, 100);
        set_voting_delay(e, 10);
        set_voting_period(e, 100);
        set_quorum(e, 50);
    });
}

/// Builds an action without auth entries.
pub(crate) fn action(e: &Env, target: &Address, function: &str, args: Vec<Val>) -> Action {
    Action {
        target: target.clone(),
        function: Symbol::new(e, function),
        args,
        auth_entries: vec![e],
    }
}

/// Creates a simple single-action proposal parameter set.
pub(crate) fn simple_proposal(e: &Env) -> (Vec<Action>, String) {
    let target = Address::generate(e);
    let actions = vec![e, action(e, &target, "do_something", vec![e, 42u32.into_val(e)])];
    let description = String::from_str(e, "Test proposal");
    (actions, description)
}

pub(crate) fn proposal_id(e: &Env, seed: u8) -> BytesN<32> {
    BytesN::from_array(e, &[seed; 32])
}

/// Stores a minimal ProposalCore with the given quorum so that `quorum_reached`
/// can look it up.
pub(crate) fn store_proposal_with_quorum(e: &Env, proposal_id: &BytesN<32>) {
    let proposer = Address::generate(e);
    let core =
        ProposalCore { proposer, vote_snapshot: 0, vote_end: 0, state: ProposalState::Active };
    e.storage().persistent().set(&ProposalStorageKey::Proposal(proposal_id.clone()), &core);
}

// ################## COUNT VOTE TESTS ##################

#[test]
fn count_vote_for() {
    let (e, contract_address) = setup_env();
    let alice = Address::generate(&e);
    let pid = proposal_id(&e, 1);

    e.as_contract(&contract_address, || {
        count_vote(&e, &pid, &alice, VOTE_FOR, 100);

        let counts = get_proposal_vote_counts(&e, &pid);
        assert_eq!(counts.for_votes, 100);
        assert_eq!(counts.against_votes, 0);
        assert_eq!(counts.abstain_votes, 0);
    });
}

#[test]
fn count_vote_against() {
    let (e, contract_address) = setup_env();
    let alice = Address::generate(&e);
    let pid = proposal_id(&e, 1);

    e.as_contract(&contract_address, || {
        count_vote(&e, &pid, &alice, VOTE_AGAINST, 75);

        let counts = get_proposal_vote_counts(&e, &pid);
        assert_eq!(counts.against_votes, 75);
        assert_eq!(counts.for_votes, 0);
        assert_eq!(counts.abstain_votes, 0);
    });
}

#[test]
fn count_vote_abstain() {
    let (e, contract_address) = setup_env();
    let alice = Address::generate(&e);
    let pid = proposal_id(&e, 1);

    e.as_contract(&contract_address, || {
        count_vote(&e, &pid, &alice, VOTE_ABSTAIN, 50);

        let counts = get_proposal_vote_counts(&e, &pid);
        assert_eq!(counts.abstain_votes, 50);
        assert_eq!(counts.for_votes, 0);
        assert_eq!(counts.against_votes, 0);
    });
}

#[test]
fn count_vote_zero_weight() {
    let (e, contract_address) = setup_env();
    let alice = Address::generate(&e);
    let pid = proposal_id(&e, 1);

    e.as_contract(&contract_address, || {
        count_vote(&e, &pid, &alice, VOTE_FOR, 0);

        assert!(has_voted(&e, &pid, &alice));
        let counts = get_proposal_vote_counts(&e, &pid);
        assert_eq!(counts.for_votes, 0);
    });
}

// ################## MULTIPLE VOTERS TESTS ##################

#[test]
fn multiple_voters_on_same_proposal() {
    let (e, contract_address) = setup_env();
    let alice = Address::generate(&e);
    let bob = Address::generate(&e);
    let charlie = Address::generate(&e);
    let pid = proposal_id(&e, 1);

    e.as_contract(&contract_address, || {
        count_vote(&e, &pid, &alice, VOTE_FOR, 100);
        count_vote(&e, &pid, &bob, VOTE_AGAINST, 60);
        count_vote(&e, &pid, &charlie, VOTE_ABSTAIN, 40);

        let counts = get_proposal_vote_counts(&e, &pid);
        assert_eq!(counts.for_votes, 100);
        assert_eq!(counts.against_votes, 60);
        assert_eq!(counts.abstain_votes, 40);

        assert!(has_voted(&e, &pid, &alice));
        assert!(has_voted(&e, &pid, &bob));
        assert!(has_voted(&e, &pid, &charlie));
    });
}

#[test]
fn same_voter_different_proposals() {
    let (e, contract_address) = setup_env();
    let alice = Address::generate(&e);
    let pid1 = proposal_id(&e, 1);
    let pid2 = proposal_id(&e, 2);

    e.as_contract(&contract_address, || {
        count_vote(&e, &pid1, &alice, VOTE_FOR, 100);
        count_vote(&e, &pid2, &alice, VOTE_AGAINST, 100);

        let counts1 = get_proposal_vote_counts(&e, &pid1);
        assert_eq!(counts1.for_votes, 100);
        assert_eq!(counts1.against_votes, 0);

        let counts2 = get_proposal_vote_counts(&e, &pid2);
        assert_eq!(counts2.for_votes, 0);
        assert_eq!(counts2.against_votes, 100);
    });
}

#[test]
fn multiple_for_votes_accumulate() {
    let (e, contract_address) = setup_env();
    let alice = Address::generate(&e);
    let bob = Address::generate(&e);
    let charlie = Address::generate(&e);
    let pid = proposal_id(&e, 1);

    e.as_contract(&contract_address, || {
        count_vote(&e, &pid, &alice, VOTE_FOR, 100);
        count_vote(&e, &pid, &bob, VOTE_FOR, 200);
        count_vote(&e, &pid, &charlie, VOTE_FOR, 300);

        let counts = get_proposal_vote_counts(&e, &pid);
        assert_eq!(counts.for_votes, 600);
        assert_eq!(counts.against_votes, 0);
        assert_eq!(counts.abstain_votes, 0);
    });
}

// ################## ERROR TESTS ##################

#[test]
#[should_panic(expected = "Error(Contract, #4215)")]
fn count_vote_fails_on_double_vote() {
    let (e, contract_address) = setup_env();
    let alice = Address::generate(&e);
    let pid = proposal_id(&e, 1);

    e.as_contract(&contract_address, || {
        count_vote(&e, &pid, &alice, VOTE_FOR, 100);
        count_vote(&e, &pid, &alice, VOTE_FOR, 50);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4215)")]
fn count_vote_fails_on_double_vote_different_type() {
    let (e, contract_address) = setup_env();
    let alice = Address::generate(&e);
    let pid = proposal_id(&e, 1);

    e.as_contract(&contract_address, || {
        count_vote(&e, &pid, &alice, VOTE_FOR, 100);
        // Changing vote type on second attempt is still disallowed
        count_vote(&e, &pid, &alice, VOTE_AGAINST, 100);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4216)")]
fn count_vote_fails_on_invalid_vote_type() {
    let (e, contract_address) = setup_env();
    let alice = Address::generate(&e);
    let pid = proposal_id(&e, 1);

    e.as_contract(&contract_address, || {
        count_vote(&e, &pid, &alice, 3, 100);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4216)")]
fn count_vote_fails_on_large_invalid_vote_type() {
    let (e, contract_address) = setup_env();
    let alice = Address::generate(&e);
    let pid = proposal_id(&e, 1);

    e.as_contract(&contract_address, || {
        count_vote(&e, &pid, &alice, u32::MAX, 100);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4214)")]
fn count_vote_overflow_for_votes() {
    let (e, contract_address) = setup_env();
    let alice = Address::generate(&e);
    let bob = Address::generate(&e);
    let pid = proposal_id(&e, 1);

    e.as_contract(&contract_address, || {
        count_vote(&e, &pid, &alice, VOTE_FOR, u128::MAX);
        count_vote(&e, &pid, &bob, VOTE_FOR, 1);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4214)")]
fn count_vote_overflow_against_votes() {
    let (e, contract_address) = setup_env();
    let alice = Address::generate(&e);
    let bob = Address::generate(&e);
    let pid = proposal_id(&e, 1);

    e.as_contract(&contract_address, || {
        count_vote(&e, &pid, &alice, VOTE_AGAINST, u128::MAX);
        count_vote(&e, &pid, &bob, VOTE_AGAINST, 1);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4214)")]
fn count_vote_overflow_abstain_votes() {
    let (e, contract_address) = setup_env();
    let alice = Address::generate(&e);
    let bob = Address::generate(&e);
    let pid = proposal_id(&e, 1);

    e.as_contract(&contract_address, || {
        count_vote(&e, &pid, &alice, VOTE_ABSTAIN, u128::MAX);
        count_vote(&e, &pid, &bob, VOTE_ABSTAIN, 1);
    });
}

// ################## EDGE CASES ##################

#[test]
fn large_voting_power() {
    let (e, contract_address) = setup_env();
    let alice = Address::generate(&e);
    let pid = proposal_id(&e, 1);
    let large_amount: u128 = u128::MAX / 2;

    e.as_contract(&contract_address, || {
        count_vote(&e, &pid, &alice, VOTE_FOR, large_amount);

        let counts = get_proposal_vote_counts(&e, &pid);
        assert_eq!(counts.for_votes, large_amount);
    });
}

#[test]
fn proposal_with_only_against_votes_not_succeeded() {
    let (e, contract_address) = setup_env();
    let alice = Address::generate(&e);
    let pid = proposal_id(&e, 1);

    e.as_contract(&contract_address, || {
        count_vote(&e, &pid, &alice, VOTE_AGAINST, 100);
        assert!(!tally_succeeded(&e, &pid));
    });
}

#[test]
fn proposal_with_only_abstain_votes_not_succeeded() {
    let (e, contract_address) = setup_env();
    let alice = Address::generate(&e);
    let pid = proposal_id(&e, 1);

    e.as_contract(&contract_address, || {
        count_vote(&e, &pid, &alice, VOTE_ABSTAIN, 100);

        // for (0) is not > against (0)
        assert!(!tally_succeeded(&e, &pid));
    });
}

#[test]
fn full_governance_scenario() {
    let (e, contract_address) = setup_env();
    let alice = Address::generate(&e);
    let bob = Address::generate(&e);
    let charlie = Address::generate(&e);
    let dave = Address::generate(&e);
    let pid = proposal_id(&e, 1);

    e.as_contract(&contract_address, || {
        set_quorum(&e, 200);
        store_proposal_with_quorum(&e, &pid);

        // Alice votes for with 100 weight
        count_vote(&e, &pid, &alice, VOTE_FOR, 100);
        assert!(!quorum_reached(&e, &pid, 200)); // 100 < 200

        // Bob votes against with 80 weight
        count_vote(&e, &pid, &bob, VOTE_AGAINST, 80);
        assert!(!quorum_reached(&e, &pid, 200)); // for + abstain = 100 < 200

        // Charlie votes for with 50 weight
        count_vote(&e, &pid, &charlie, VOTE_FOR, 50);
        assert!(!quorum_reached(&e, &pid, 200)); // for + abstain = 150 < 200

        // Dave abstains with 60 weight
        count_vote(&e, &pid, &dave, VOTE_ABSTAIN, 60);
        assert!(quorum_reached(&e, &pid, 200)); // for + abstain = 210 >= 200

        // for (150) > against (80)
        assert!(tally_succeeded(&e, &pid));

        // Verify final tallies
        let counts = get_proposal_vote_counts(&e, &pid);
        assert_eq!(counts.for_votes, 150);
        assert_eq!(counts.against_votes, 80);
        assert_eq!(counts.abstain_votes, 60);

        // Verify all voters are marked
        assert!(has_voted(&e, &pid, &alice));
        assert!(has_voted(&e, &pid, &bob));
        assert!(has_voted(&e, &pid, &charlie));
        assert!(has_voted(&e, &pid, &dave));
    });
}

#[test]
fn defeated_governance_scenario() {
    let (e, contract_address) = setup_env();
    let alice = Address::generate(&e);
    let bob = Address::generate(&e);
    let charlie = Address::generate(&e);
    let pid = proposal_id(&e, 1);

    e.as_contract(&contract_address, || {
        set_quorum(&e, 100);
        store_proposal_with_quorum(&e, &pid);

        count_vote(&e, &pid, &alice, VOTE_FOR, 50);
        count_vote(&e, &pid, &bob, VOTE_AGAINST, 80);
        count_vote(&e, &pid, &charlie, VOTE_ABSTAIN, 60);

        // Quorum: for + abstain = 110 >= 100
        assert!(quorum_reached(&e, &pid, 100));

        // But vote failed: for (50) < against (80)
        assert!(!tally_succeeded(&e, &pid));
    });
}

#[test]
fn independent_proposals_do_not_interfere() {
    let (e, contract_address) = setup_env();
    let alice = Address::generate(&e);
    let bob = Address::generate(&e);
    let pid1 = proposal_id(&e, 1);
    let pid2 = proposal_id(&e, 2);

    e.as_contract(&contract_address, || {
        set_quorum(&e, 50);
        store_proposal_with_quorum(&e, &pid1);
        store_proposal_with_quorum(&e, &pid2);

        // Proposal 1: alice votes for
        count_vote(&e, &pid1, &alice, VOTE_FOR, 100);
        // Proposal 2: alice votes against
        count_vote(&e, &pid2, &alice, VOTE_AGAINST, 100);

        // Proposal 1: bob votes against
        count_vote(&e, &pid1, &bob, VOTE_AGAINST, 200);
        // Proposal 2: bob votes for
        count_vote(&e, &pid2, &bob, VOTE_FOR, 200);

        // Proposal 1: for (100) < against (200) => failed
        assert!(!tally_succeeded(&e, &pid1));
        assert!(quorum_reached(&e, &pid1, 50)); // 100 >= 50

        // Proposal 2: for (200) > against (100) => succeeded
        assert!(tally_succeeded(&e, &pid2));
        assert!(quorum_reached(&e, &pid2, 50)); // 200 >= 50
    });
}

// ################## PROPOSE TESTS ##################

#[test]
fn propose_creates_proposal_successfully() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 1000);

    let proposer = Address::generate(&e);
    let (actions, description) = simple_proposal(&e);

    e.as_contract(&contract_address, || {
        let pid = propose(&e, actions, description, &proposer, &stored_settings(&e));

        // Proposal should exist and be in Pending state
        let state = default_state(&e, &pid);
        assert_eq!(state, ProposalState::Pending);

        // Proposer should be recorded
        assert_eq!(get_proposal_proposer(&e, &pid), proposer);
    });
}

#[test]
fn propose_sets_correct_voting_schedule() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 1000);

    let proposer = Address::generate(&e);
    let (actions, description) = simple_proposal(&e);
    let current_ledger = e.ledger().sequence();

    e.as_contract(&contract_address, || {
        let pid = propose(&e, actions, description, &proposer, &stored_settings(&e));

        // voting_delay = 10, voting_period = 100
        let snapshot = get_proposal_snapshot(&e, &pid);
        let deadline = get_proposal_deadline(&e, &pid);
        assert_eq!(snapshot, current_ledger + 10);
        assert_eq!(deadline, current_ledger + 10 + 100);
    });
}

#[test]
fn propose_emits_proposal_created_event() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 1000);

    let proposer = Address::generate(&e);
    let (actions, description) = simple_proposal(&e);

    e.as_contract(&contract_address, || {
        propose(&e, actions, description, &proposer, &stored_settings(&e));
    });

    // At least one event should be emitted (ProposalCreated)
    assert!(!e.events().all().events().is_empty());
}

#[test]
#[should_panic(expected = "Error(Contract, #4203)")]
fn propose_fails_with_empty_proposal() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 1000);

    let proposer = Address::generate(&e);
    let actions: Vec<Action> = vec![&e];
    let description = String::from_str(&e, "Empty");

    e.as_contract(&contract_address, || {
        propose(&e, actions, description, &proposer, &stored_settings(&e));
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4220)")]
fn propose_fails_with_description_too_long() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 1000);

    let proposer = Address::generate(&e);
    let (actions, _) = simple_proposal(&e);
    // Create a description that exceeds MAX_DESCRIPTION_LENGTH (8192 bytes)
    let long_desc = String::from_str(&e, &"a".repeat(8193));

    e.as_contract(&contract_address, || {
        propose(&e, actions, long_desc, &proposer, &stored_settings(&e));
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4202)")]
fn propose_fails_with_insufficient_voting_power() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    // threshold is 100, give proposer only 50
    set_mock_voting_power(&e, &token_address, 50);

    let proposer = Address::generate(&e);
    let (actions, description) = simple_proposal(&e);

    e.as_contract(&contract_address, || {
        propose(&e, actions, description, &proposer, &stored_settings(&e));
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4201)")]
fn propose_fails_with_duplicate_proposal() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 1000);

    let proposer = Address::generate(&e);
    let (actions, description) = simple_proposal(&e);

    e.as_contract(&contract_address, || {
        propose(&e, actions.clone(), description.clone(), &proposer, &stored_settings(&e));
        propose(&e, actions, description, &proposer, &stored_settings(&e));
    });
}

#[test]
fn propose_with_exact_threshold() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    // threshold is 100, give exactly 100
    set_mock_voting_power(&e, &token_address, 100);

    let proposer = Address::generate(&e);
    let (actions, description) = simple_proposal(&e);

    e.as_contract(&contract_address, || {
        let pid = propose(&e, actions, description, &proposer, &stored_settings(&e));
        assert_eq!(default_state(&e, &pid), ProposalState::Pending);
    });
}

#[test]
fn propose_counts_votes_from_the_previous_ledger() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    // Votes gained in ledger 99, the ledger before the proposal
    set_mock_voting_power(&e, &token_address, 100);
    set_mock_voting_power_since(&e, &token_address, e.ledger().sequence() - 1);

    let proposer = Address::generate(&e);
    let (actions, description) = simple_proposal(&e);

    e.as_contract(&contract_address, || {
        propose(&e, actions, description, &proposer, &stored_settings(&e));
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4202)")]
fn propose_ignores_votes_gained_in_the_same_ledger() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    // Votes gained in ledger 100, the proposal's own ledger, do not count
    set_mock_voting_power(&e, &token_address, 100);
    set_mock_voting_power_since(&e, &token_address, e.ledger().sequence());

    let proposer = Address::generate(&e);
    let (actions, description) = simple_proposal(&e);

    e.as_contract(&contract_address, || {
        propose(&e, actions, description, &proposer, &stored_settings(&e));
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4214)")]
fn propose_fails_on_voting_schedule_overflow() {
    let (e, contract_address, token_address) = setup_env_with_token();
    set_mock_voting_power(&e, &token_address, 1000);

    let proposer = Address::generate(&e);
    let (actions, description) = simple_proposal(&e);

    e.as_contract(&contract_address, || {
        set_name(&e, String::from_str(&e, "TestGov"));
        set_version(&e, String::from_str(&e, "1.0.0"));
        set_proposal_threshold(&e, 0);
        set_quorum(&e, 100);
        // Use max values to trigger overflow
        set_voting_delay(&e, u32::MAX);
        set_voting_period(&e, 100);

        propose(&e, actions, description, &proposer, &stored_settings(&e));
    });
}

// ################## CAST_VOTE TESTS ##################

#[test]
fn cast_vote_returns_weight_when_active() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 1000);

    let proposer = Address::generate(&e);
    let (actions, description) = simple_proposal(&e);

    let pid = e.as_contract(&contract_address, || {
        propose(&e, actions, description, &proposer, &stored_settings(&e))
    });

    let snapshot = e.as_contract(&contract_address, || get_proposal_snapshot(&e, &pid));
    e.ledger().set_sequence_number(snapshot + 1);

    e.as_contract(&contract_address, || {
        let voter = Address::generate(&e);
        let reason = String::from_str(&e, "");
        let weight = cast_vote(&e, &pid, VOTE_FOR, &reason, &voter, default_state(&e, &pid));
        assert_eq!(weight, 1000);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4204)")]
fn cast_vote_fails_when_defeated() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 1000);

    let proposer = Address::generate(&e);
    let (actions, description) = simple_proposal(&e);

    let pid = e.as_contract(&contract_address, || {
        propose(&e, actions, description, &proposer, &stored_settings(&e))
    });

    let deadline = e.as_contract(&contract_address, || get_proposal_deadline(&e, &pid));
    e.ledger().set_sequence_number(deadline + 1);

    e.as_contract(&contract_address, || {
        let voter = Address::generate(&e);
        let reason = String::from_str(&e, "");
        cast_vote(&e, &pid, VOTE_FOR, &reason, &voter, default_state(&e, &pid));
    });
}

#[test]
fn cast_vote_records_vote_and_returns_weight() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 500);

    let proposer = Address::generate(&e);
    let voter = Address::generate(&e);
    let (actions, description) = simple_proposal(&e);

    let pid = e.as_contract(&contract_address, || {
        propose(&e, actions, description, &proposer, &stored_settings(&e))
    });

    // Advance to active
    let snapshot = e.as_contract(&contract_address, || get_proposal_snapshot(&e, &pid));
    e.ledger().set_sequence_number(snapshot + 1);

    e.as_contract(&contract_address, || {
        let reason = String::from_str(&e, "I support this");
        let weight = cast_vote(&e, &pid, VOTE_FOR, &reason, &voter, default_state(&e, &pid));

        assert_eq!(weight, 500);
        assert!(has_voted(&e, &pid, &voter));

        let counts = get_proposal_vote_counts(&e, &pid);
        assert_eq!(counts.for_votes, 500);
    });
}

#[test]
fn cast_vote_emits_event() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 100);

    let proposer = Address::generate(&e);
    let voter = Address::generate(&e);
    let (actions, description) = simple_proposal(&e);

    let pid = e.as_contract(&contract_address, || {
        propose(&e, actions, description, &proposer, &stored_settings(&e))
    });

    let snapshot = e.as_contract(&contract_address, || get_proposal_snapshot(&e, &pid));
    e.ledger().set_sequence_number(snapshot + 1);

    let events_before = e.events().all().events().len();

    e.as_contract(&contract_address, || {
        let reason = String::from_str(&e, "Aye");
        cast_vote(&e, &pid, VOTE_FOR, &reason, &voter, default_state(&e, &pid));
    });

    // At least one new event (VoteCast)
    assert!(e.events().all().events().len() > events_before);
}

#[test]
#[should_panic(expected = "Error(Contract, #4204)")]
fn cast_vote_fails_when_proposal_not_active() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 500);

    let proposer = Address::generate(&e);
    let voter = Address::generate(&e);
    let (actions, description) = simple_proposal(&e);

    let pid = e.as_contract(&contract_address, || {
        propose(&e, actions, description, &proposer, &stored_settings(&e))
    });

    // Don't advance — still Pending
    e.as_contract(&contract_address, || {
        let reason = String::from_str(&e, "Early");
        cast_vote(&e, &pid, VOTE_FOR, &reason, &voter, default_state(&e, &pid));
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4215)")]
fn cast_vote_fails_on_double_vote() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 100);

    let proposer = Address::generate(&e);
    let voter = Address::generate(&e);
    let (actions, description) = simple_proposal(&e);

    let pid = e.as_contract(&contract_address, || {
        propose(&e, actions, description, &proposer, &stored_settings(&e))
    });

    let snapshot = e.as_contract(&contract_address, || get_proposal_snapshot(&e, &pid));
    e.ledger().set_sequence_number(snapshot + 1);

    e.as_contract(&contract_address, || {
        let reason = String::from_str(&e, "");
        cast_vote(&e, &pid, VOTE_FOR, &reason, &voter, default_state(&e, &pid));
        cast_vote(&e, &pid, VOTE_AGAINST, &reason, &voter, default_state(&e, &pid));
    });
}

#[test]
fn cast_vote_multiple_voters() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 200);

    let proposer = Address::generate(&e);
    let alice = Address::generate(&e);
    let bob = Address::generate(&e);
    let (actions, description) = simple_proposal(&e);

    let pid = e.as_contract(&contract_address, || {
        propose(&e, actions, description, &proposer, &stored_settings(&e))
    });

    let snapshot = e.as_contract(&contract_address, || get_proposal_snapshot(&e, &pid));
    e.ledger().set_sequence_number(snapshot + 1);

    e.as_contract(&contract_address, || {
        let reason = String::from_str(&e, "");
        cast_vote(&e, &pid, VOTE_FOR, &reason, &alice, default_state(&e, &pid));
        cast_vote(&e, &pid, VOTE_AGAINST, &reason, &bob, default_state(&e, &pid));

        let counts = get_proposal_vote_counts(&e, &pid);
        assert_eq!(counts.for_votes, 200);
        assert_eq!(counts.against_votes, 200);
        assert!(has_voted(&e, &pid, &alice));
        assert!(has_voted(&e, &pid, &bob));
    });
}

// ################## CANCEL TESTS ##################

#[test]
fn cancel_pending_proposal() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 1000);

    let proposer = Address::generate(&e);
    let (actions, description) = simple_proposal(&e);
    let desc_hash = e.crypto().keccak256(&description.to_bytes()).to_bytes();

    e.as_contract(&contract_address, || {
        let pid = propose(&e, actions.clone(), description, &proposer, &stored_settings(&e));
        assert_eq!(default_state(&e, &pid), ProposalState::Pending);

        let cancelled_pid = cancel(&e, actions, &desc_hash);
        assert_eq!(pid, cancelled_pid);
        assert_eq!(default_state(&e, &pid), ProposalState::Canceled);
    });
}

#[test]
fn cancel_active_proposal() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 1000);

    let proposer = Address::generate(&e);
    let (actions, description) = simple_proposal(&e);
    let desc_hash = e.crypto().keccak256(&description.to_bytes()).to_bytes();

    let pid = e.as_contract(&contract_address, || {
        propose(&e, actions.clone(), description, &proposer, &stored_settings(&e))
    });

    // Advance to active
    let snapshot = e.as_contract(&contract_address, || get_proposal_snapshot(&e, &pid));
    e.ledger().set_sequence_number(snapshot + 1);

    e.as_contract(&contract_address, || {
        assert_eq!(default_state(&e, &pid), ProposalState::Active);
        cancel(&e, actions, &desc_hash);
        assert_eq!(default_state(&e, &pid), ProposalState::Canceled);
    });
}

#[test]
fn cancel_defeated_proposal() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 1000);

    let proposer = Address::generate(&e);
    let (actions, description) = simple_proposal(&e);
    let desc_hash = e.crypto().keccak256(&description.to_bytes()).to_bytes();

    let pid = e.as_contract(&contract_address, || {
        propose(&e, actions.clone(), description, &proposer, &stored_settings(&e))
    });

    // Advance past deadline to get Defeated
    let deadline = e.as_contract(&contract_address, || get_proposal_deadline(&e, &pid));
    e.ledger().set_sequence_number(deadline + 1);

    e.as_contract(&contract_address, || {
        assert_eq!(default_state(&e, &pid), ProposalState::Defeated);
        cancel(&e, actions, &desc_hash);
        assert_eq!(default_state(&e, &pid), ProposalState::Canceled);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4208)")]
fn cancel_fails_when_already_canceled() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 1000);

    let proposer = Address::generate(&e);
    let (actions, description) = simple_proposal(&e);
    let desc_hash = e.crypto().keccak256(&description.to_bytes()).to_bytes();

    e.as_contract(&contract_address, || {
        propose(&e, actions.clone(), description, &proposer, &stored_settings(&e));
        cancel(&e, actions.clone(), &desc_hash);
        // Second cancel should fail
        cancel(&e, actions, &desc_hash);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4200)")]
fn cancel_fails_for_nonexistent_proposal() {
    let (e, contract_address) = setup_env();
    let desc_hash = BytesN::from_array(&e, &[0u8; 32]);
    let actions = vec![&e, action(&e, &Address::generate(&e), "foo", vec![&e])];

    e.as_contract(&contract_address, || {
        cancel(&e, actions, &desc_hash);
    });
}

#[test]
fn cancel_emits_event() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 1000);

    let proposer = Address::generate(&e);
    let (actions, description) = simple_proposal(&e);
    let desc_hash = e.crypto().keccak256(&description.to_bytes()).to_bytes();

    e.as_contract(&contract_address, || {
        propose(&e, actions.clone(), description, &proposer, &stored_settings(&e));
        cancel(&e, actions, &desc_hash);
    });

    // At least 2 events: ProposalCreated + ProposalCancelled
    assert!(e.events().all().events().len() >= 2);
}

// ################## EXECUTE TESTS ##################

/// Helper: creates a proposal for a mock target contract, advances to Succeeded
/// state by manually setting it, then returns the proposal ID and desc_hash.
#[contract]
struct TargetContract;

#[contractimpl]
impl TargetContract {
    pub fn do_something(_e: &Env, _val: u32) {}
}

/// Creates a proposal that reaches `Succeeded` through the normal lifecycle:
/// propose → advance to voting → cast a passing vote → advance past voting end.
///
/// Requires `setup_governor_config` (voting_delay=10, voting_period=100,
/// quorum=50) and `set_mock_voting_power` (≥ quorum) to have been called.
fn create_executable_proposal(
    e: &Env,
    contract_address: &Address,
) -> (BytesN<32>, BytesN<32>, Vec<Action>) {
    let target = e.register(TargetContract, ());
    let actions = vec![e, action(e, &target, "do_something", vec![e, 42u32.into_val(e)])];
    let description = String::from_str(e, "Executable proposal");
    let desc_hash = e.crypto().keccak256(&description.to_bytes()).to_bytes();

    let proposer = Address::generate(e);
    let voter = Address::generate(e);

    // Propose (at ledger 100 → vote_start=110, vote_end=210)
    let pid = e.as_contract(contract_address, || {
        propose(e, actions.clone(), description, &proposer, &stored_settings(e))
    });

    // Advance into the voting window and cast a passing vote
    e.ledger().set_sequence_number(111);
    e.as_contract(contract_address, || {
        cast_vote(e, &pid, VOTE_FOR, &String::from_str(e, ""), &voter, default_state(e, &pid));
    });

    // Advance past vote_end so the proposal derives as Succeeded
    e.ledger().set_sequence_number(211);

    (pid, desc_hash, actions)
}

#[test]
fn execute_succeeded_proposal() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 1000);

    let (pid, desc_hash, actions) = create_executable_proposal(&e, &contract_address);

    e.as_contract(&contract_address, || {
        let executed_pid = execute(&e, actions, &desc_hash, false, default_state(&e, &pid));
        assert_eq!(executed_pid, pid);
        assert_eq!(default_state(&e, &pid), ProposalState::Executed);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4205)")]
fn execute_fails_when_not_succeeded() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 1000);

    let proposer = Address::generate(&e);
    let (actions, description) = simple_proposal(&e);
    let desc_hash = e.crypto().keccak256(&description.to_bytes()).to_bytes();

    e.as_contract(&contract_address, || {
        let pid = propose(&e, actions.clone(), description, &proposer, &stored_settings(&e));
        // Proposal is Pending, not Succeeded
        execute(&e, actions, &desc_hash, false, default_state(&e, &pid));
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4207)")]
fn execute_fails_when_already_executed() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 1000);

    let (pid, desc_hash, actions) = create_executable_proposal(&e, &contract_address);

    e.as_contract(&contract_address, || {
        execute(&e, actions.clone(), &desc_hash, false, default_state(&e, &pid));
        // Second execution should fail
        execute(&e, actions, &desc_hash, false, default_state(&e, &pid));
    });
}

#[test]
fn execute_emits_event() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 1000);

    let (pid, desc_hash, actions) = create_executable_proposal(&e, &contract_address);

    e.as_contract(&contract_address, || {
        execute(&e, actions, &desc_hash, false, default_state(&e, &pid));
    });

    // Verify that a ProposalExecuted event was emitted for our proposal.
    let events = e.events().all();
    let has_executed_event = events.events().iter().any(|event| {
        let soroban_sdk::xdr::ContractEventBody::V0(ref body) = event.body;
        body.topics.iter().any(|t| {
            Symbol::try_from_val(&e, t)
                .map(|s| s == Symbol::new(&e, "proposal_executed"))
                .unwrap_or(false)
        })
    });
    assert!(has_executed_event, "Expected a ProposalExecuted event after execute");
}

#[test]
#[should_panic(expected = "Error(Contract, #4208)")]
fn cancel_fails_when_already_executed() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 1000);

    let (pid, desc_hash, actions) = create_executable_proposal(&e, &contract_address);

    e.as_contract(&contract_address, || {
        execute(&e, actions.clone(), &desc_hash, false, default_state(&e, &pid));
        // Cancel after execution should fail
        cancel(&e, actions, &desc_hash);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4200)")]
fn execute_fails_for_nonexistent_proposal() {
    let (e, contract_address) = setup_env();
    let desc_hash = BytesN::from_array(&e, &[0u8; 32]);
    let actions = vec![&e, action(&e, &Address::generate(&e), "foo", vec![&e])];

    e.as_contract(&contract_address, || {
        execute(&e, actions, &desc_hash, false, ProposalState::Succeeded);
    });
}

// ################## FULL LIFECYCLE TESTS ##################

#[test]
fn full_proposal_lifecycle_pending_to_active_to_defeated() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 1000);

    let proposer = Address::generate(&e);
    let (actions, description) = simple_proposal(&e);

    let pid = e.as_contract(&contract_address, || {
        propose(&e, actions, description, &proposer, &stored_settings(&e))
    });

    // Phase 1: Pending
    e.as_contract(&contract_address, || {
        assert_eq!(default_state(&e, &pid), ProposalState::Pending);
    });

    // Phase 2: Active
    let snapshot = e.as_contract(&contract_address, || get_proposal_snapshot(&e, &pid));
    e.ledger().set_sequence_number(snapshot + 1);
    e.as_contract(&contract_address, || {
        assert_eq!(default_state(&e, &pid), ProposalState::Active);
    });

    // Phase 3: Defeated (no votes, past deadline)
    let deadline = e.as_contract(&contract_address, || get_proposal_deadline(&e, &pid));
    e.ledger().set_sequence_number(deadline + 1);
    e.as_contract(&contract_address, || {
        assert_eq!(default_state(&e, &pid), ProposalState::Defeated);
    });
}

#[test]
fn full_proposal_lifecycle_to_executed() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 1000);

    let (pid, desc_hash, actions) = create_executable_proposal(&e, &contract_address);

    // Should be Succeeded
    e.as_contract(&contract_address, || {
        assert_eq!(default_state(&e, &pid), ProposalState::Succeeded);
    });

    // Execute
    e.as_contract(&contract_address, || {
        execute(&e, actions, &desc_hash, false, default_state(&e, &pid));
        assert_eq!(default_state(&e, &pid), ProposalState::Executed);
    });
}

#[test]
fn full_proposal_lifecycle_to_canceled() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 1000);

    let proposer = Address::generate(&e);
    let (actions, description) = simple_proposal(&e);
    let desc_hash = e.crypto().keccak256(&description.to_bytes()).to_bytes();

    let pid = e.as_contract(&contract_address, || {
        propose(&e, actions.clone(), description, &proposer, &stored_settings(&e))
    });

    // Cancel while pending
    e.as_contract(&contract_address, || {
        cancel(&e, actions, &desc_hash);
        assert_eq!(default_state(&e, &pid), ProposalState::Canceled);
    });
}

// ################## QUEUE TESTS ##################

#[test]
fn queue_succeeded_proposal() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 1000);

    let (pid, desc_hash, actions) = create_executable_proposal(&e, &contract_address);

    // Verify it's Succeeded first
    e.as_contract(&contract_address, || {
        assert_eq!(default_state(&e, &pid), ProposalState::Succeeded);
    });

    // Queue with queue_enabled = true
    e.as_contract(&contract_address, || {
        let queued_pid = queue(&e, actions, &desc_hash, 500, default_state(&e, &pid));
        assert_eq!(queued_pid, pid);
        assert_eq!(default_state(&e, &pid), ProposalState::Queued);
    });
}

#[test]
fn queue_emits_current_ledger_plus_delay_as_eta() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 1000);

    let (pid, desc_hash, actions) = create_executable_proposal(&e, &contract_address);

    e.as_contract(&contract_address, || {
        let eta = e.ledger().sequence() + 500;
        queue(&e, actions, &desc_hash, 500, default_state(&e, &pid));

        let events = e.events().all();
        assert_eq!(events.events().len(), 1);
        assert_eq!(
            events.events().first().unwrap(),
            &ProposalQueued { proposal_id: pid.clone(), eta }.to_xdr(&e, &contract_address)
        );
    });
}

#[test]
fn queue_eta_saturates_at_max_ledger() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 1000);

    let (pid, desc_hash, actions) = create_executable_proposal(&e, &contract_address);

    e.as_contract(&contract_address, || {
        queue(&e, actions, &desc_hash, u32::MAX, default_state(&e, &pid));

        let events = e.events().all();
        assert_eq!(
            events.events().first().unwrap(),
            &ProposalQueued { proposal_id: pid.clone(), eta: u32::MAX }
                .to_xdr(&e, &contract_address)
        );
    });
}

// NOTE: The `QueueNotEnabled` check is enforced by the `Governor` trait's
// default `queue` implementation (not by `queue`), so it is tested
// at the integration level in the example contracts.

#[test]
#[should_panic(expected = "Error(Contract, #4205)")]
fn queue_fails_when_not_succeeded() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 1000);

    let proposer = Address::generate(&e);
    let (actions, description) = simple_proposal(&e);
    let desc_hash = e.crypto().keccak256(&description.clone().to_bytes()).to_bytes();

    // Create proposal (stays Pending)
    let pid = e.as_contract(&contract_address, || {
        propose(&e, actions.clone(), description, &proposer, &stored_settings(&e))
    });

    // Trying to queue a Pending proposal should fail with ProposalNotSuccessful
    e.as_contract(&contract_address, || {
        queue(&e, actions, &desc_hash, 500, default_state(&e, &pid));
    });
}

#[test]
fn full_proposal_lifecycle_with_queue() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 1000);

    let (pid, desc_hash, actions) = create_executable_proposal(&e, &contract_address);

    // Queue
    e.as_contract(&contract_address, || {
        queue(&e, actions.clone(), &desc_hash, 500, default_state(&e, &pid));
        assert_eq!(default_state(&e, &pid), ProposalState::Queued);
    });

    // Execute with queue_enabled = true (requires Queued state)
    e.as_contract(&contract_address, || {
        execute(&e, actions, &desc_hash, true, default_state(&e, &pid));
        assert_eq!(default_state(&e, &pid), ProposalState::Executed);
    });
}

#[test]
fn cancel_queued_proposal() {
    let (e, contract_address, token_address) = setup_env_with_token();
    setup_governor_config(&e, &contract_address);
    set_mock_voting_power(&e, &token_address, 1000);

    let (pid, desc_hash, actions) = create_executable_proposal(&e, &contract_address);

    // Queue
    e.as_contract(&contract_address, || {
        queue(&e, actions.clone(), &desc_hash, 500, default_state(&e, &pid));
        assert_eq!(default_state(&e, &pid), ProposalState::Queued);
    });

    // Cancel a queued proposal should work
    e.as_contract(&contract_address, || {
        cancel(&e, actions, &desc_hash);
        assert_eq!(default_state(&e, &pid), ProposalState::Canceled);
    });
}

// ################## CONFIGURATION OVERRIDE TESTS ##################

const OVERRIDDEN_THRESHOLD: u128 = 500;
const OVERRIDDEN_VOTING_DELAY: u32 = 50;
const OVERRIDDEN_VOTING_PERIOD: u32 = 300;

/// A governor that overrides the proposal threshold, voting delay and voting
/// period with values different from the stored ones.
#[contract]
struct OverrideGovernor;

#[contractimpl(contracttrait)]
impl GovernorSettings for OverrideGovernor {
    fn proposal_threshold(_e: &Env) -> u128 {
        OVERRIDDEN_THRESHOLD
    }

    fn voting_delay(_e: &Env) -> u32 {
        OVERRIDDEN_VOTING_DELAY
    }

    fn voting_period(_e: &Env) -> u32 {
        OVERRIDDEN_VOTING_PERIOD
    }
}

#[contractimpl(contracttrait)]
impl GovernorQueries for OverrideGovernor {}

#[contractimpl(contracttrait)]
impl Governor for OverrideGovernor {
    fn execute(
        _e: &Env,
        _actions: Vec<Action>,
        _description_hash: BytesN<32>,
        _executor: Address,
    ) -> BytesN<32> {
        unimplemented!("not used in these tests")
    }

    fn cancel(
        _e: &Env,
        _actions: Vec<Action>,
        _description_hash: BytesN<32>,
        _operator: Address,
    ) -> BytesN<32> {
        unimplemented!("not used in these tests")
    }
}

/// Registers an `OverrideGovernor` wired to a mock token that reports
/// `voting_power` for every account. When `store_config` is true, the stored
/// configuration (threshold 100, delay 10, period 100) differs from the
/// overrides.
fn setup_override_governor(
    voting_power: u128,
    store_config: bool,
) -> (Env, OverrideGovernorClient<'static>) {
    let e = Env::default();
    e.mock_all_auths();
    e.ledger().set_sequence_number(100);
    let governor_address = e.register(OverrideGovernor, ());
    let token_address = e.register(MockTokenContract, ());
    e.as_contract(&governor_address, || {
        set_token_contract(&e, &token_address);
    });
    if store_config {
        setup_governor_config(&e, &governor_address);
    }
    set_mock_voting_power(&e, &token_address, voting_power);
    let client = OverrideGovernorClient::new(&e, &governor_address);
    (e, client)
}

#[test]
fn propose_enforces_overridden_voting_schedule() {
    let (e, governor) = setup_override_governor(1000, true);
    let proposer = Address::generate(&e);
    let (actions, description) = simple_proposal(&e);

    let pid = governor.propose(&actions, &description, &proposer);

    let snapshot = governor.proposal_snapshot(&pid);
    assert_eq!(snapshot, 100 + OVERRIDDEN_VOTING_DELAY);
    assert_eq!(governor.proposal_deadline(&pid), snapshot + OVERRIDDEN_VOTING_PERIOD);
}

#[test]
#[should_panic(expected = "Error(Contract, #4202)")]
fn propose_enforces_overridden_threshold() {
    // 200 clears the stored threshold (100) but not the overridden one (500).
    let (e, governor) = setup_override_governor(200, true);
    let proposer = Address::generate(&e);
    let (actions, description) = simple_proposal(&e);

    governor.propose(&actions, &description, &proposer);
}

#[test]
fn propose_with_overrides_needs_no_stored_config() {
    let (e, governor) = setup_override_governor(OVERRIDDEN_THRESHOLD, false);
    let proposer = Address::generate(&e);
    let (actions, description) = simple_proposal(&e);

    let pid = governor.propose(&actions, &description, &proposer);

    assert_eq!(governor.proposal_proposer(&pid), proposer);
    assert_eq!(governor.proposal_snapshot(&pid), 100 + OVERRIDDEN_VOTING_DELAY);
}

// ################## OUTCOME OVERRIDE TESTS ##################

/// At least two thirds of the `for` and `against` votes must be `for`, i.e.
/// `for / (for + against) >= 2 / 3`, multiplied out to avoid integer division.
/// At least one `for` vote is required: with no `for` and no `against` votes
/// the ratio check alone would read `0 >= 0` and pass.
fn two_thirds_in_favor(e: &Env, proposal_id: &BytesN<32>) -> bool {
    let counts = get_proposal_vote_counts(e, proposal_id);
    counts.for_votes > 0 && counts.for_votes * 3 >= (counts.for_votes + counts.against_votes) * 2
}

/// Executes through the storage helper, passing the state reported by
/// `GovernorQueries::proposal_state`, as the `Governor::execute` docs advise.
fn execute_with_reported_state<G: Governor>(
    e: &Env,
    actions: Vec<Action>,
    description_hash: BytesN<32>,
) -> BytesN<32> {
    let proposal_id = hash_proposal(e, &actions, &description_hash);
    let state = G::proposal_state(e, proposal_id);
    execute(e, actions, &description_hash, G::proposals_need_queuing(e), state)
}

/// A governor with a two-thirds rule set through the `proposal_succeeded`
/// hook, with queueing enabled.
#[contract]
struct SucceededHookGovernor;

#[contractimpl(contracttrait)]
impl GovernorSettings for SucceededHookGovernor {
    fn proposals_need_queuing(_e: &Env) -> bool {
        true
    }
}

#[contractimpl(contracttrait)]
impl GovernorQueries for SucceededHookGovernor {
    fn proposal_succeeded(e: &Env, proposal_id: BytesN<32>) -> bool {
        let quorum = Self::quorum(e, get_proposal_snapshot(e, &proposal_id));
        quorum_reached(e, &proposal_id, quorum) && two_thirds_in_favor(e, &proposal_id)
    }
}

#[contractimpl(contracttrait)]
impl Governor for SucceededHookGovernor {
    fn execute(
        e: &Env,
        actions: Vec<Action>,
        description_hash: BytesN<32>,
        _executor: Address,
    ) -> BytesN<32> {
        execute_with_reported_state::<Self>(e, actions, description_hash)
    }

    fn cancel(
        _e: &Env,
        _actions: Vec<Action>,
        _description_hash: BytesN<32>,
        _operator: Address,
    ) -> BytesN<32> {
        unimplemented!("not used in these tests")
    }
}

/// A governor with the same two-thirds rule set by overriding
/// `proposal_state`, with queueing disabled.
#[contract]
struct StateOverrideGovernor;

#[contractimpl(contracttrait)]
impl GovernorSettings for StateOverrideGovernor {}

#[contractimpl(contracttrait)]
impl GovernorQueries for StateOverrideGovernor {
    fn proposal_state(e: &Env, proposal_id: BytesN<32>) -> ProposalState {
        let quorum = Self::quorum(e, get_proposal_snapshot(e, &proposal_id));
        let succeeded =
            quorum_reached(e, &proposal_id, quorum) && two_thirds_in_favor(e, &proposal_id);
        get_proposal_state(e, &proposal_id, succeeded)
    }
}

#[contractimpl(contracttrait)]
impl Governor for StateOverrideGovernor {
    fn execute(
        e: &Env,
        actions: Vec<Action>,
        description_hash: BytesN<32>,
        _executor: Address,
    ) -> BytesN<32> {
        execute_with_reported_state::<Self>(e, actions, description_hash)
    }

    fn cancel(
        _e: &Env,
        _actions: Vec<Action>,
        _description_hash: BytesN<32>,
        _operator: Address,
    ) -> BytesN<32> {
        unimplemented!("not used in these tests")
    }
}

struct OutcomeSetup {
    e: Env,
    governor: Address,
    pid: BytesN<32>,
    actions: Vec<Action>,
    desc_hash: BytesN<32>,
}

/// Registers the governor returned by `register`, creates an executable
/// proposal, records `for_votes` and `against_votes`, and ends the voting
/// period. The quorum is 50.
fn setup_outcome(
    register: impl FnOnce(&Env) -> Address,
    for_votes: u128,
    against_votes: u128,
) -> OutcomeSetup {
    let e = Env::default();
    e.mock_all_auths();
    e.ledger().set_sequence_number(100);
    let governor = register(&e);
    let token_address = e.register(MockTokenContract, ());
    e.as_contract(&governor, || set_token_contract(&e, &token_address));
    setup_governor_config(&e, &governor);
    set_mock_voting_power(&e, &token_address, 1000);

    let target = e.register(TargetContract, ());
    let actions = vec![&e, action(&e, &target, "do_something", vec![&e, 42u32.into_val(&e)])];
    let description = String::from_str(&e, "Two-thirds proposal");
    let desc_hash = e.crypto().keccak256(&description.to_bytes()).to_bytes();

    let proposer = Address::generate(&e);
    let pid = e.as_contract(&governor, || {
        propose(&e, actions.clone(), description, &proposer, &stored_settings(&e))
    });

    let snapshot = e.as_contract(&governor, || get_proposal_snapshot(&e, &pid));
    e.ledger().set_sequence_number(snapshot + 1);
    e.as_contract(&governor, || {
        count_vote(&e, &pid, &Address::generate(&e), VOTE_FOR, for_votes);
        count_vote(&e, &pid, &Address::generate(&e), VOTE_AGAINST, against_votes);
    });
    let deadline = e.as_contract(&governor, || get_proposal_deadline(&e, &pid));
    e.ledger().set_sequence_number(deadline + 1);

    OutcomeSetup { e, governor, pid, actions, desc_hash }
}

#[test]
#[should_panic(expected = "Error(Contract, #4205)")]
fn succeeded_hook_defeated_proposal_cannot_be_queued() {
    // 60 / 100 is a simple majority, but below two thirds.
    let s = setup_outcome(|e| e.register(SucceededHookGovernor, ()), 60, 40);
    let governor = SucceededHookGovernorClient::new(&s.e, &s.governor);

    assert_eq!(governor.proposal_state(&s.pid), ProposalState::Defeated);
    let operator = Address::generate(&s.e);
    governor.queue(&s.actions, &s.desc_hash, &500, &operator);
}

/// With only `abstain` votes, `for` and `against` are both 0, so the
/// two-thirds ratio is `0 >= 0`. The quorum is reached (it counts `abstain`),
/// but a proposal nobody voted `for` must not pass.
#[test]
fn succeeded_hook_only_abstain_votes_is_defeated() {
    let s = setup_outcome(|e| e.register(SucceededHookGovernor, ()), 0, 0);
    s.e.as_contract(&s.governor, || {
        count_vote(&s.e, &s.pid, &Address::generate(&s.e), VOTE_ABSTAIN, 100);
        assert!(quorum_reached(&s.e, &s.pid, 50));
    });
    let governor = SucceededHookGovernorClient::new(&s.e, &s.governor);

    assert_eq!(governor.proposal_state(&s.pid), ProposalState::Defeated);
}

#[test]
fn succeeded_hook_succeeded_proposal_is_queued_and_executed() {
    let s = setup_outcome(|e| e.register(SucceededHookGovernor, ()), 70, 30);
    let governor = SucceededHookGovernorClient::new(&s.e, &s.governor);
    let operator = Address::generate(&s.e);

    assert_eq!(governor.proposal_state(&s.pid), ProposalState::Succeeded);
    governor.queue(&s.actions, &s.desc_hash, &500, &operator);
    assert_eq!(governor.proposal_state(&s.pid), ProposalState::Queued);
    governor.execute(&s.actions, &s.desc_hash, &operator);
    assert_eq!(governor.proposal_state(&s.pid), ProposalState::Executed);
}

#[test]
#[should_panic(expected = "Error(Contract, #4205)")]
fn proposal_state_override_defeated_proposal_cannot_be_executed() {
    let s = setup_outcome(|e| e.register(StateOverrideGovernor, ()), 60, 40);
    let governor = StateOverrideGovernorClient::new(&s.e, &s.governor);

    assert_eq!(governor.proposal_state(&s.pid), ProposalState::Defeated);
    let executor = Address::generate(&s.e);
    governor.execute(&s.actions, &s.desc_hash, &executor);
}

#[test]
fn proposal_state_override_succeeded_proposal_is_executed() {
    let s = setup_outcome(|e| e.register(StateOverrideGovernor, ()), 70, 30);
    let governor = StateOverrideGovernorClient::new(&s.e, &s.governor);

    assert_eq!(governor.proposal_state(&s.pid), ProposalState::Succeeded);
    let executor = Address::generate(&s.e);
    governor.execute(&s.actions, &s.desc_hash, &executor);
    assert_eq!(governor.proposal_state(&s.pid), ProposalState::Executed);
}

/// A governor that keeps every default of `GovernorSettings` and
/// `GovernorQueries`.
#[contract]
struct DefaultGovernor;

#[contractimpl(contracttrait)]
impl GovernorSettings for DefaultGovernor {}

#[contractimpl(contracttrait)]
impl GovernorQueries for DefaultGovernor {}

#[contractimpl(contracttrait)]
impl Governor for DefaultGovernor {
    fn execute(
        _e: &Env,
        _actions: Vec<Action>,
        _description_hash: BytesN<32>,
        _executor: Address,
    ) -> BytesN<32> {
        unimplemented!("not used in these tests")
    }

    fn cancel(
        _e: &Env,
        _actions: Vec<Action>,
        _description_hash: BytesN<32>,
        _operator: Address,
    ) -> BytesN<32> {
        unimplemented!("not used in these tests")
    }
}

/// A governor that keeps the default outcome rule but overrides the quorum
/// with a value above the stored one.
#[contract]
struct QuorumOverrideGovernor;

const OVERRIDDEN_QUORUM: u128 = 500;

#[contractimpl(contracttrait)]
impl GovernorSettings for QuorumOverrideGovernor {
    fn quorum(_e: &Env, _ledger: u32) -> u128 {
        OVERRIDDEN_QUORUM
    }
}

#[contractimpl(contracttrait)]
impl GovernorQueries for QuorumOverrideGovernor {}

#[contractimpl(contracttrait)]
impl Governor for QuorumOverrideGovernor {
    fn execute(
        _e: &Env,
        _actions: Vec<Action>,
        _description_hash: BytesN<32>,
        _executor: Address,
    ) -> BytesN<32> {
        unimplemented!("not used in these tests")
    }

    fn cancel(
        _e: &Env,
        _actions: Vec<Action>,
        _description_hash: BytesN<32>,
        _operator: Address,
    ) -> BytesN<32> {
        unimplemented!("not used in these tests")
    }
}

#[test]
fn default_rule_quorum_and_majority_is_succeeded() {
    let s = setup_outcome(|e| e.register(DefaultGovernor, ()), 60, 40);
    let governor = DefaultGovernorClient::new(&s.e, &s.governor);

    assert!(governor.proposal_succeeded(&s.pid));
    assert_eq!(governor.proposal_state(&s.pid), ProposalState::Succeeded);
}

#[test]
fn default_rule_more_against_than_for_is_defeated() {
    let s = setup_outcome(|e| e.register(DefaultGovernor, ()), 60, 70);
    let governor = DefaultGovernorClient::new(&s.e, &s.governor);

    assert!(!governor.proposal_succeeded(&s.pid));
    assert_eq!(governor.proposal_state(&s.pid), ProposalState::Defeated);
}

#[test]
fn default_rule_quorum_not_reached_is_defeated() {
    let s = setup_outcome(|e| e.register(DefaultGovernor, ()), 30, 0);
    let governor = DefaultGovernorClient::new(&s.e, &s.governor);

    assert!(!governor.proposal_succeeded(&s.pid));
    assert_eq!(governor.proposal_state(&s.pid), ProposalState::Defeated);
}

/// The stored quorum is 50, so 100 `for` votes would pass it. The overridden
/// quorum of 500 is the one enforced.
#[test]
fn default_rule_uses_overridden_quorum() {
    let s = setup_outcome(|e| e.register(QuorumOverrideGovernor, ()), 100, 0);
    let governor = QuorumOverrideGovernorClient::new(&s.e, &s.governor);

    assert!(!governor.proposal_succeeded(&s.pid));
    assert_eq!(governor.proposal_state(&s.pid), ProposalState::Defeated);
}

/// A governor whose `proposal_state` reports a state set by the test, falling
/// back to the default derivation when none is set.
#[contract]
struct ForcedStateGovernor;

const FORCED_STATE: &str = "forced";

#[contractimpl(contracttrait)]
impl GovernorSettings for ForcedStateGovernor {}

#[contractimpl(contracttrait)]
impl GovernorQueries for ForcedStateGovernor {
    fn proposal_state(e: &Env, proposal_id: BytesN<32>) -> ProposalState {
        e.storage()
            .instance()
            .get(&Symbol::new(e, FORCED_STATE))
            .unwrap_or_else(|| default_state(e, &proposal_id))
    }
}

#[contractimpl(contracttrait)]
impl Governor for ForcedStateGovernor {
    fn execute(
        _e: &Env,
        _actions: Vec<Action>,
        _description_hash: BytesN<32>,
        _executor: Address,
    ) -> BytesN<32> {
        unimplemented!("not used in these tests")
    }

    fn cancel(
        _e: &Env,
        _actions: Vec<Action>,
        _description_hash: BytesN<32>,
        _operator: Address,
    ) -> BytesN<32> {
        unimplemented!("not used in these tests")
    }
}

fn force_state(s: &OutcomeSetup, state: ProposalState) {
    s.e.as_contract(&s.governor, || {
        s.e.storage().instance().set(&Symbol::new(&s.e, FORCED_STATE), &state);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4204)")]
fn cast_vote_rejected_when_reported_state_is_not_active() {
    let s = setup_outcome(|e| e.register(ForcedStateGovernor, ()), 0, 0);
    let governor = ForcedStateGovernorClient::new(&s.e, &s.governor);

    // Inside the voting window, so the default state would be `Active`.
    let snapshot = governor.proposal_snapshot(&s.pid);
    s.e.ledger().set_sequence_number(snapshot + 1);
    assert_eq!(s.e.as_contract(&s.governor, || default_state(&s.e, &s.pid)), ProposalState::Active);

    force_state(&s, ProposalState::Canceled);
    let voter = Address::generate(&s.e);
    governor.cast_vote(&s.pid, &VOTE_FOR, &String::from_str(&s.e, ""), &voter);
}

#[test]
fn cast_vote_accepted_when_reported_state_is_active() {
    let s = setup_outcome(|e| e.register(ForcedStateGovernor, ()), 0, 0);
    let governor = ForcedStateGovernorClient::new(&s.e, &s.governor);

    // Voting has ended, so the default state would not be `Active`.
    assert_ne!(s.e.as_contract(&s.governor, || default_state(&s.e, &s.pid)), ProposalState::Active);

    force_state(&s, ProposalState::Active);
    let voter = Address::generate(&s.e);
    let weight = governor.cast_vote(&s.pid, &VOTE_FOR, &String::from_str(&s.e, ""), &voter);
    assert_eq!(weight, 1000);
    assert!(governor.has_voted(&s.pid, &voter));
}

/// A governor whose `proposal_succeeded` always panics, standing in for a
/// failing outcome check (e.g. a missing quorum checkpoint or a buggy
/// override).
#[contract]
struct FailingOutcomeGovernor;

#[contractimpl(contracttrait)]
impl GovernorSettings for FailingOutcomeGovernor {}

#[contractimpl(contracttrait)]
impl GovernorQueries for FailingOutcomeGovernor {
    fn proposal_succeeded(e: &Env, _proposal_id: BytesN<32>) -> bool {
        panic_with_error!(e, GovernorError::QuorumNotSet)
    }
}

#[contractimpl(contracttrait)]
impl Governor for FailingOutcomeGovernor {
    fn execute(
        _e: &Env,
        _actions: Vec<Action>,
        _description_hash: BytesN<32>,
        _executor: Address,
    ) -> BytesN<32> {
        unimplemented!("not used in these tests")
    }

    fn cancel(
        _e: &Env,
        _actions: Vec<Action>,
        _description_hash: BytesN<32>,
        _operator: Address,
    ) -> BytesN<32> {
        unimplemented!("not used in these tests")
    }
}

#[test]
fn failing_outcome_check_does_not_block_voting() {
    let s = setup_outcome(|e| e.register(FailingOutcomeGovernor, ()), 0, 0);
    let governor = FailingOutcomeGovernorClient::new(&s.e, &s.governor);

    // Back inside the voting window.
    let snapshot = governor.proposal_snapshot(&s.pid);
    s.e.ledger().set_sequence_number(snapshot + 1);

    assert_eq!(governor.proposal_state(&s.pid), ProposalState::Active);
    let voter = Address::generate(&s.e);
    let weight = governor.cast_vote(&s.pid, &VOTE_FOR, &String::from_str(&s.e, ""), &voter);
    assert_eq!(weight, 1000);
}

#[test]
fn failing_outcome_check_does_not_block_recorded_state() {
    let s = setup_outcome(|e| e.register(FailingOutcomeGovernor, ()), 0, 0);
    let governor = FailingOutcomeGovernorClient::new(&s.e, &s.governor);

    // Voting has ended, but the recorded state takes precedence.
    s.e.as_contract(&s.governor, || cancel(&s.e, s.actions.clone(), &s.desc_hash));
    assert_eq!(governor.proposal_state(&s.pid), ProposalState::Canceled);
}

#[test]
#[should_panic(expected = "Error(Contract, #4217)")]
fn failing_outcome_check_fails_once_outcome_is_needed() {
    let s = setup_outcome(|e| e.register(FailingOutcomeGovernor, ()), 0, 0);
    let governor = FailingOutcomeGovernorClient::new(&s.e, &s.governor);

    // Voting has ended and nothing is recorded, so the outcome is needed.
    governor.proposal_state(&s.pid);
}

/// A governor that counts every vote type (including `against`) toward the
/// quorum, by overriding `proposal_succeeded`.
#[contract]
struct AllVotesQuorumGovernor;

#[contractimpl(contracttrait)]
impl GovernorSettings for AllVotesQuorumGovernor {}

#[contractimpl(contracttrait)]
impl GovernorQueries for AllVotesQuorumGovernor {
    fn proposal_succeeded(e: &Env, proposal_id: BytesN<32>) -> bool {
        let quorum = Self::quorum(e, get_proposal_snapshot(e, &proposal_id));
        let counts = get_proposal_vote_counts(e, &proposal_id);
        let participation = counts.for_votes + counts.against_votes + counts.abstain_votes;
        participation >= quorum && tally_succeeded(e, &proposal_id)
    }
}

#[contractimpl(contracttrait)]
impl Governor for AllVotesQuorumGovernor {
    fn execute(
        e: &Env,
        actions: Vec<Action>,
        description_hash: BytesN<32>,
        _executor: Address,
    ) -> BytesN<32> {
        execute_with_reported_state::<Self>(e, actions, description_hash)
    }

    fn cancel(
        _e: &Env,
        _actions: Vec<Action>,
        _description_hash: BytesN<32>,
        _operator: Address,
    ) -> BytesN<32> {
        unimplemented!("not used in these tests")
    }
}

#[test]
fn succeeded_hook_can_count_against_votes_toward_quorum() {
    // `for` alone (30) misses the quorum of 50, but `for` + `against` (55)
    // reaches it, and `for` still exceeds `against`.
    let s = setup_outcome(|e| e.register(AllVotesQuorumGovernor, ()), 30, 25);
    let governor = AllVotesQuorumGovernorClient::new(&s.e, &s.governor);

    assert_eq!(governor.proposal_state(&s.pid), ProposalState::Succeeded);
    let executor = Address::generate(&s.e);
    governor.execute(&s.actions, &s.desc_hash, &executor);
    assert_eq!(governor.proposal_state(&s.pid), ProposalState::Executed);

    // The same votes are `Defeated` under the default rule.
    s.e.as_contract(&s.governor, || {
        let quorum = get_quorum(&s.e, get_proposal_snapshot(&s.e, &s.pid));
        assert!(!quorum_reached(&s.e, &s.pid, quorum));
    });
}

// ################## AUTH ENTRIES TESTS ##################

/// A token stand-in: `transfer` requires the authorization of `from` and
/// records what each recipient received.
#[contract]
struct MockAsset;

#[contractimpl]
impl MockAsset {
    pub fn transfer(e: &Env, from: Address, to: Address, amount: i128) {
        from.require_auth();
        let received: i128 = e.storage().instance().get(&to).unwrap_or(0);
        e.storage().instance().set(&to, &(received + amount));
    }

    pub fn received(e: &Env, account: Address) -> i128 {
        e.storage().instance().get(&account).unwrap_or(0)
    }
}

/// A vault stand-in: `pull` moves `amount` of `asset` from `from` to itself,
/// `times` times. The transfer needs the authorization of `from` one level
/// below the call to `pull`.
#[contract]
struct MockVault;

#[contractimpl]
impl MockVault {
    pub fn pull(e: &Env, asset: Address, from: Address, amount: i128, times: u32) {
        let client = MockAssetClient::new(e, &asset);
        for _ in 0..times {
            client.transfer(&from, &e.current_contract_address(), &amount);
        }
    }
}

/// A governor with open execution and no other customization.
#[contract]
struct OpenGovernor;

#[contractimpl(contracttrait)]
impl GovernorSettings for OpenGovernor {}

#[contractimpl(contracttrait)]
impl GovernorQueries for OpenGovernor {}

#[contractimpl(contracttrait)]
impl Governor for OpenGovernor {
    fn execute(
        e: &Env,
        actions: Vec<Action>,
        description_hash: BytesN<32>,
        _executor: Address,
    ) -> BytesN<32> {
        let proposal_id = hash_proposal(e, &actions, &description_hash);
        let state = Self::proposal_state(e, proposal_id);
        execute(e, actions, &description_hash, false, state)
    }

    fn cancel(
        _e: &Env,
        _actions: Vec<Action>,
        _description_hash: BytesN<32>,
        _operator: Address,
    ) -> BytesN<32> {
        unimplemented!("not used in these tests")
    }
}

struct AuthSetup<'a> {
    e: Env,
    governor: OpenGovernorClient<'a>,
    asset: MockAssetClient<'a>,
    vault: Address,
}

/// Registers an `OpenGovernor`, a `MockAsset` and a `MockVault`. No
/// authorization is mocked: the governor's authorization comes only from its
/// direct calls and its auth entries.
fn setup_auth() -> AuthSetup<'static> {
    let e = Env::default();
    e.ledger().set_sequence_number(100);
    let governor = e.register(OpenGovernor, ());
    let votes = e.register(MockTokenContract, ());
    e.as_contract(&governor, || set_token_contract(&e, &votes));
    setup_governor_config(&e, &governor);
    set_mock_voting_power(&e, &votes, 1000);
    let asset = e.register(MockAsset, ());
    let vault = e.register(MockVault, ());
    AuthSetup {
        governor: OpenGovernorClient::new(&e, &governor),
        asset: MockAssetClient::new(&e, &asset),
        vault,
        e,
    }
}

/// Proposes `actions`, votes them through and returns the proposal ID and the
/// description hash, with the proposal in the `Succeeded` state.
fn pass_proposal(s: &AuthSetup, actions: &Vec<Action>) -> (BytesN<32>, BytesN<32>) {
    let e = &s.e;
    let description = String::from_str(e, "Auth entries proposal");
    let desc_hash = e.crypto().keccak256(&description.to_bytes()).to_bytes();
    let proposer = Address::generate(e);
    let pid = e.as_contract(&s.governor.address, || {
        propose(e, actions.clone(), description, &proposer, &stored_settings(e))
    });
    e.ledger().set_sequence_number(111);
    e.as_contract(&s.governor.address, || {
        let voter = Address::generate(e);
        cast_vote(e, &pid, VOTE_FOR, &String::from_str(e, ""), &voter, default_state(e, &pid));
    });
    e.ledger().set_sequence_number(211);
    (pid, desc_hash)
}

/// The entry authorizing `asset.transfer(from, to, amount)` one level down.
fn transfer_entry(
    e: &Env,
    asset: &Address,
    from: &Address,
    to: &Address,
    amount: i128,
) -> InvokerContractAuthEntry {
    InvokerContractAuthEntry::Contract(SubContractInvocation {
        context: ContractContext {
            contract: asset.clone(),
            fn_name: Symbol::new(e, "transfer"),
            args: (from.clone(), to.clone(), amount).into_val(e),
        },
        sub_invocations: vec![e],
    })
}

/// An action calling `vault.pull(asset, governor, amount, times)`.
fn pull_action(
    s: &AuthSetup,
    amount: i128,
    times: u32,
    auth_entries: Vec<InvokerContractAuthEntry>,
) -> Action {
    let e = &s.e;
    Action {
        target: s.vault.clone(),
        function: Symbol::new(e, "pull"),
        args: (s.asset.address.clone(), s.governor.address.clone(), amount, times).into_val(e),
        auth_entries,
    }
}

/// The entry for one pull of `amount` from the governor into the vault.
fn pull_entry(s: &AuthSetup, amount: i128) -> InvokerContractAuthEntry {
    transfer_entry(&s.e, &s.asset.address, &s.governor.address, &s.vault, amount)
}

/// The error a client's `try_*` call returns when a nested call fails on
/// authorization. The host reports `Error(Auth, InvalidAction)` where the
/// check fails, but turns errors that are not contract errors into
/// `Error(Context, InvalidAction)` when they leave a contract call. Tests that
/// pin the authorization cause use `should_panic` instead.
fn failed_call() -> soroban_sdk::Error {
    soroban_sdk::Error::from_type_and_code(ScErrorType::Context, ScErrorCode::InvalidAction)
}

#[test]
#[should_panic(expected = "Error(Auth, InvalidAction)")]
fn execute_fails_for_deeper_call_without_auth_entries() {
    let s = setup_auth();
    let actions = vec![&s.e, pull_action(&s, 100, 1, vec![&s.e])];
    let (_, desc_hash) = pass_proposal(&s, &actions);

    s.governor.execute(&actions, &desc_hash, &Address::generate(&s.e));
}

#[test]
fn failed_deeper_call_leaves_proposal_succeeded() {
    let s = setup_auth();
    let actions = vec![&s.e, pull_action(&s, 100, 1, vec![&s.e])];
    let (pid, desc_hash) = pass_proposal(&s, &actions);

    let result = s.governor.try_execute(&actions, &desc_hash, &Address::generate(&s.e));

    assert_eq!(result.err().unwrap().unwrap(), failed_call());
    assert_eq!(s.governor.proposal_state(&pid), ProposalState::Succeeded);
    assert_eq!(s.asset.received(&s.vault), 0);
}

#[test]
fn execute_authorizes_deeper_call_listed_in_auth_entries() {
    let s = setup_auth();
    let actions = vec![&s.e, pull_action(&s, 100, 1, vec![&s.e, pull_entry(&s, 100)])];
    let (pid, desc_hash) = pass_proposal(&s, &actions);

    s.governor.execute(&actions, &desc_hash, &Address::generate(&s.e));

    assert_eq!(s.governor.proposal_state(&pid), ProposalState::Executed);
    assert_eq!(s.asset.received(&s.vault), 100);
}

#[test]
#[should_panic(expected = "Error(Auth, InvalidAction)")]
fn execute_fails_when_deeper_call_amount_differs_from_entry() {
    let s = setup_auth();
    // Authorizes a pull of 99, but the vault pulls 100.
    let actions = vec![&s.e, pull_action(&s, 100, 1, vec![&s.e, pull_entry(&s, 99)])];
    let (_, desc_hash) = pass_proposal(&s, &actions);

    s.governor.execute(&actions, &desc_hash, &Address::generate(&s.e));
}

#[test]
#[should_panic(expected = "Error(Auth, InvalidAction)")]
fn execute_fails_when_deeper_call_recipient_differs_from_entry() {
    let s = setup_auth();
    let other = Address::generate(&s.e);
    let entry = transfer_entry(&s.e, &s.asset.address, &s.governor.address, &other, 100);
    let actions = vec![&s.e, pull_action(&s, 100, 1, vec![&s.e, entry])];
    let (_, desc_hash) = pass_proposal(&s, &actions);

    s.governor.execute(&actions, &desc_hash, &Address::generate(&s.e));
}

#[test]
#[should_panic(expected = "Error(Auth, InvalidAction)")]
fn auth_entry_authorizes_only_one_call() {
    let s = setup_auth();
    // Two identical pulls, one entry: the second pull is not authorized.
    let actions = vec![&s.e, pull_action(&s, 100, 2, vec![&s.e, pull_entry(&s, 100)])];
    let (_, desc_hash) = pass_proposal(&s, &actions);

    s.governor.execute(&actions, &desc_hash, &Address::generate(&s.e));
}

#[test]
fn repeated_deeper_call_needs_entry_listed_per_call() {
    let s = setup_auth();
    let twice =
        vec![&s.e, pull_action(&s, 100, 2, vec![&s.e, pull_entry(&s, 100), pull_entry(&s, 100)])];
    let (pid, desc_hash) = pass_proposal(&s, &twice);
    s.governor.execute(&twice, &desc_hash, &Address::generate(&s.e));
    assert_eq!(s.governor.proposal_state(&pid), ProposalState::Executed);
    assert_eq!(s.asset.received(&s.vault), 200);
}

#[test]
fn unused_auth_entries_are_ignored() {
    let s = setup_auth();
    let target = s.e.register(TargetContract, ());
    let mut unused = action(&s.e, &target, "do_something", vec![&s.e, 42u32.into_val(&s.e)]);
    unused.auth_entries = vec![&s.e, pull_entry(&s, 100)];
    let actions = vec![
        &s.e,
        // An action that makes no deeper call, with an entry.
        unused,
        // An action that uses one of its two entries.
        pull_action(&s, 100, 1, vec![&s.e, pull_entry(&s, 100), pull_entry(&s, 7)]),
    ];
    let (pid, desc_hash) = pass_proposal(&s, &actions);

    s.governor.execute(&actions, &desc_hash, &Address::generate(&s.e));

    assert_eq!(s.governor.proposal_state(&pid), ProposalState::Executed);
    assert_eq!(s.asset.received(&s.vault), 100);
}

#[test]
#[should_panic(expected = "Error(Auth, InvalidAction)")]
fn auth_entries_apply_only_to_their_action() {
    let s = setup_auth();
    let target = s.e.register(TargetContract, ());
    let mut first = action(&s.e, &target, "do_something", vec![&s.e, 42u32.into_val(&s.e)]);
    // Listed on the first action, which never uses it.
    first.auth_entries = vec![&s.e, pull_entry(&s, 100)];
    let actions = vec![&s.e, first, pull_action(&s, 100, 1, vec![&s.e])];
    let (_, desc_hash) = pass_proposal(&s, &actions);

    s.governor.execute(&actions, &desc_hash, &Address::generate(&s.e));
}

#[test]
fn each_action_applies_its_own_auth_entries() {
    let s = setup_auth();
    let actions = vec![
        &s.e,
        pull_action(&s, 100, 1, vec![&s.e, pull_entry(&s, 100)]),
        pull_action(&s, 30, 1, vec![&s.e, pull_entry(&s, 30)]),
    ];
    let (pid, desc_hash) = pass_proposal(&s, &actions);

    s.governor.execute(&actions, &desc_hash, &Address::generate(&s.e));

    assert_eq!(s.governor.proposal_state(&pid), ProposalState::Executed);
    assert_eq!(s.asset.received(&s.vault), 130);
}

#[test]
fn execute_failure_in_later_action_reverts_earlier_actions() {
    let s = setup_auth();
    let recipient = Address::generate(&s.e);
    let direct_transfer = Action {
        target: s.asset.address.clone(),
        function: Symbol::new(&s.e, "transfer"),
        args: (s.governor.address.clone(), recipient.clone(), 5_i128).into_val(&s.e),
        auth_entries: vec![&s.e],
    };
    let actions = vec![&s.e, direct_transfer, pull_action(&s, 100, 1, vec![&s.e])];
    let (pid, desc_hash) = pass_proposal(&s, &actions);

    for _ in 0..2 {
        let result = s.governor.try_execute(&actions, &desc_hash, &Address::generate(&s.e));
        assert_eq!(result.err().unwrap().unwrap(), failed_call());
        assert_eq!(s.asset.received(&recipient), 0);
        assert_eq!(s.governor.proposal_state(&pid), ProposalState::Succeeded);
    }
}

#[test]
fn execute_fails_when_auth_entry_removed() {
    let s = setup_auth();
    let proposed = vec![&s.e, pull_action(&s, 100, 1, vec![&s.e, pull_entry(&s, 100)])];
    let (_, desc_hash) = pass_proposal(&s, &proposed);

    let without_entry = vec![&s.e, pull_action(&s, 100, 1, vec![&s.e])];
    let result = s.governor.try_execute(&without_entry, &desc_hash, &Address::generate(&s.e));

    assert_eq!(result, Err(Ok(GovernorError::ProposalNotFound.into())));
}

#[test]
fn execute_fails_when_auth_entry_changed() {
    let s = setup_auth();
    let proposed = vec![&s.e, pull_action(&s, 100, 1, vec![&s.e, pull_entry(&s, 100)])];
    let (_, desc_hash) = pass_proposal(&s, &proposed);

    // Same call, but the entry lets the vault take more.
    let changed = vec![&s.e, pull_action(&s, 100, 1, vec![&s.e, pull_entry(&s, 1_000)])];
    let result = s.governor.try_execute(&changed, &desc_hash, &Address::generate(&s.e));
    assert_eq!(result, Err(Ok(GovernorError::ProposalNotFound.into())));

    // Same call, with an extra entry appended.
    let extra =
        vec![&s.e, pull_action(&s, 100, 1, vec![&s.e, pull_entry(&s, 100), pull_entry(&s, 100)])];
    let result = s.governor.try_execute(&extra, &desc_hash, &Address::generate(&s.e));
    assert_eq!(result, Err(Ok(GovernorError::ProposalNotFound.into())));
}

#[test]
fn propose_emits_actions_with_auth_entries() {
    let s = setup_auth();
    let actions = vec![&s.e, pull_action(&s, 100, 1, vec![&s.e, pull_entry(&s, 100)])];
    let description = String::from_str(&s.e, "Auth entries proposal");
    let proposer = Address::generate(&s.e);

    let pid = s.e.as_contract(&s.governor.address, || {
        propose(&s.e, actions.clone(), description.clone(), &proposer, &stored_settings(&s.e))
    });

    let events = s.e.events().all();
    assert_eq!(events.events().len(), 1);
    let expected = ProposalCreated {
        proposal_id: pid.clone(),
        proposer,
        actions: actions.clone(),
        vote_snapshot: 110,
        vote_end: 210,
        description: description.clone(),
    };
    assert_eq!(events.events()[0], expected.to_xdr(&s.e, &s.governor.address));

    // The ID can be recomputed from the event's fields alone.
    let desc_hash = s.e.crypto().keccak256(&description.to_bytes()).to_bytes();
    assert_eq!(hash_proposal(&s.e, &actions, &desc_hash), pid);
}

#[test]
fn error_codes_are_contiguous() {
    let codes = [
        (GovernorError::ProposalNotFound, 4200),
        (GovernorError::ProposalAlreadyExists, 4201),
        (GovernorError::InsufficientProposerVotes, 4202),
        (GovernorError::EmptyProposal, 4203),
        (GovernorError::ProposalNotActive, 4204),
        (GovernorError::ProposalNotSuccessful, 4205),
        (GovernorError::ProposalNotQueued, 4206),
        (GovernorError::ProposalAlreadyExecuted, 4207),
        (GovernorError::ProposalNotCancellable, 4208),
        (GovernorError::VotingDelayNotSet, 4209),
        (GovernorError::VotingPeriodNotSet, 4210),
        (GovernorError::ProposalThresholdNotSet, 4211),
        (GovernorError::NameNotSet, 4212),
        (GovernorError::VersionNotSet, 4213),
        (GovernorError::MathOverflow, 4214),
        (GovernorError::AlreadyVoted, 4215),
        (GovernorError::InvalidVoteType, 4216),
        (GovernorError::QuorumNotSet, 4217),
        (GovernorError::TokenContractAlreadySet, 4218),
        (GovernorError::TokenContractNotSet, 4219),
        (GovernorError::DescriptionTooLong, 4220),
        (GovernorError::QueueNotEnabled, 4221),
        (GovernorError::InvalidVotingPeriod, 4222),
        (GovernorError::TimelockNotSet, 4223),
        (GovernorError::TimelockAlreadySet, 4224),
        (GovernorError::UnauthorizedExecutor, 4225),
        (GovernorError::UnauthorizedCanceller, 4226),
    ];
    for (error, code) in codes {
        assert_eq!(error as u32, code);
    }
}

#[test]
fn action_debug_shows_auth_entry_count() {
    let s = setup_auth();
    let action = pull_action(&s, 100, 1, vec![&s.e, pull_entry(&s, 100), pull_entry(&s, 1)]);
    let debug = std::format!("{action:?}");
    assert!(debug.starts_with("Action { target: "));
    assert!(debug.ends_with("auth_entries: 2 }"));
}

/// Calls `vault.pull(asset, from, amount, 1)`, so the transfer that needs
/// `from`'s authorization happens two levels below the call to `route`.
#[contract]
struct MockRouter;

#[contractimpl]
impl MockRouter {
    pub fn route(e: &Env, vault: Address, asset: Address, from: Address, amount: i128) {
        MockVaultClient::new(e, &vault).pull(&asset, &from, &amount, &1);
    }
}

/// A vault whose `pull_guarded` needs `from`'s authorization itself, and then
/// transfers from `from`, which needs it again one level further down.
#[contract]
struct MockGuardedVault;

#[contractimpl]
impl MockGuardedVault {
    pub fn pull_guarded(e: &Env, asset: Address, from: Address, amount: i128) {
        from.require_auth();
        MockAssetClient::new(e, &asset).transfer(&from, &e.current_contract_address(), &amount);
    }
}

/// Calls `guarded_vault.pull_guarded(asset, from, amount)`, so both of the
/// guarded vault's authorization checks happen below the call to `route`.
#[contract]
struct MockGuardedRouter;

#[contractimpl]
impl MockGuardedRouter {
    pub fn route(e: &Env, guarded_vault: Address, asset: Address, from: Address, amount: i128) {
        MockGuardedVaultClient::new(e, &guarded_vault).pull_guarded(&asset, &from, &amount);
    }
}

#[test]
fn get_proposal_id_matches_proposed_id() {
    let s = setup_auth();
    let actions = vec![&s.e, pull_action(&s, 100, 1, vec![&s.e, pull_entry(&s, 100)])];
    let (pid, desc_hash) = pass_proposal(&s, &actions);

    assert_eq!(s.governor.get_proposal_id(&actions, &desc_hash), pid);
}

#[test]
fn deeper_call_two_levels_down_uses_top_level_entry() {
    let s = setup_auth();
    let router = s.e.register(MockRouter, ());
    let route = Action {
        target: router,
        function: Symbol::new(&s.e, "route"),
        args: (s.vault.clone(), s.asset.address.clone(), s.governor.address.clone(), 100_i128)
            .into_val(&s.e),
        // Only the transfer needs the governor's authorization, so it is the
        // only entry, even though the router and the vault sit in between.
        auth_entries: vec![&s.e, pull_entry(&s, 100)],
    };
    let actions = vec![&s.e, route];
    let (pid, desc_hash) = pass_proposal(&s, &actions);

    s.governor.execute(&actions, &desc_hash, &Address::generate(&s.e));

    assert_eq!(s.governor.proposal_state(&pid), ProposalState::Executed);
    assert_eq!(s.asset.received(&s.vault), 100);
}

/// The entry for `guarded_vault.pull_guarded(asset, governor, 100)`, with the
/// transfer it makes nested inside when `nested` is `true`.
fn pull_guarded_entry(
    s: &AuthSetup,
    guarded_vault: &Address,
    nested: bool,
) -> InvokerContractAuthEntry {
    let e = &s.e;
    let sub_invocations = if nested {
        vec![e, transfer_entry(e, &s.asset.address, &s.governor.address, guarded_vault, 100)]
    } else {
        vec![e]
    };
    InvokerContractAuthEntry::Contract(SubContractInvocation {
        context: ContractContext {
            contract: guarded_vault.clone(),
            fn_name: Symbol::new(e, "pull_guarded"),
            args: (s.asset.address.clone(), s.governor.address.clone(), 100_i128).into_val(e),
        },
        sub_invocations,
    })
}

/// An action calling `router.route(guarded_vault, asset, governor, 100)`.
fn guarded_route_action(
    s: &AuthSetup,
    router: &Address,
    guarded_vault: &Address,
    auth_entries: Vec<InvokerContractAuthEntry>,
) -> Action {
    Action {
        target: router.clone(),
        function: Symbol::new(&s.e, "route"),
        args: (
            guarded_vault.clone(),
            s.asset.address.clone(),
            s.governor.address.clone(),
            100_i128,
        )
            .into_val(&s.e),
        auth_entries,
    }
}

#[test]
fn nested_auth_entry_authorizes_sub_invocation() {
    let s = setup_auth();
    let router = s.e.register(MockGuardedRouter, ());
    let guarded_vault = s.e.register(MockGuardedVault, ());
    let entry = pull_guarded_entry(&s, &guarded_vault, true);
    let actions = vec![&s.e, guarded_route_action(&s, &router, &guarded_vault, vec![&s.e, entry])];
    let (pid, desc_hash) = pass_proposal(&s, &actions);

    s.governor.execute(&actions, &desc_hash, &Address::generate(&s.e));

    assert_eq!(s.governor.proposal_state(&pid), ProposalState::Executed);
    assert_eq!(s.asset.received(&guarded_vault), 100);
}

#[test]
#[should_panic(expected = "Error(Auth, InvalidAction)")]
fn auth_entry_without_nested_entry_fails_sub_invocation() {
    let s = setup_auth();
    let router = s.e.register(MockGuardedRouter, ());
    let guarded_vault = s.e.register(MockGuardedVault, ());
    // The entry covers `pull_guarded` but not the transfer inside it.
    let entry = pull_guarded_entry(&s, &guarded_vault, false);
    let actions = vec![&s.e, guarded_route_action(&s, &router, &guarded_vault, vec![&s.e, entry])];
    let (_, desc_hash) = pass_proposal(&s, &actions);

    s.governor.execute(&actions, &desc_hash, &Address::generate(&s.e));
}

#[test]
#[should_panic(expected = "Error(Auth, InvalidAction)")]
fn auth_entry_for_the_action_call_itself_is_not_used() {
    let s = setup_auth();
    let guarded_vault = s.e.register(MockGuardedVault, ());
    // The governor calls `pull_guarded` directly, so that call is authorized
    // without an entry and the entry naming it is never matched. The transfer
    // nested inside the entry is then not authorized either; it would need its
    // own top-level entry.
    let args: Vec<Val> =
        (s.asset.address.clone(), s.governor.address.clone(), 100_i128).into_val(&s.e);
    let direct = Action {
        target: guarded_vault.clone(),
        function: Symbol::new(&s.e, "pull_guarded"),
        args,
        auth_entries: vec![&s.e, pull_guarded_entry(&s, &guarded_vault, true)],
    };
    let actions = vec![&s.e, direct];
    let (_, desc_hash) = pass_proposal(&s, &actions);

    s.governor.execute(&actions, &desc_hash, &Address::generate(&s.e));
}

#[test]
fn action_call_needs_entries_only_for_deeper_calls() {
    let s = setup_auth();
    let guarded_vault = s.e.register(MockGuardedVault, ());
    // Same direct call as above, listing only the transfer below it.
    let entry = transfer_entry(&s.e, &s.asset.address, &s.governor.address, &guarded_vault, 100);
    let direct = Action {
        target: guarded_vault.clone(),
        function: Symbol::new(&s.e, "pull_guarded"),
        args: (s.asset.address.clone(), s.governor.address.clone(), 100_i128).into_val(&s.e),
        auth_entries: vec![&s.e, entry],
    };
    let actions = vec![&s.e, direct];
    let (pid, desc_hash) = pass_proposal(&s, &actions);

    s.governor.execute(&actions, &desc_hash, &Address::generate(&s.e));

    assert_eq!(s.governor.proposal_state(&pid), ProposalState::Executed);
    assert_eq!(s.asset.received(&guarded_vault), 100);
}

#[test]
#[should_panic(expected = "Error(Contract, #4200)")] // GovernorError::ProposalNotFound
fn queue_fails_when_auth_entry_changed() {
    let s = setup_auth();
    let proposed = vec![&s.e, pull_action(&s, 100, 1, vec![&s.e, pull_entry(&s, 100)])];
    let (pid, desc_hash) = pass_proposal(&s, &proposed);
    let changed = vec![&s.e, pull_action(&s, 100, 1, vec![&s.e, pull_entry(&s, 1_000)])];

    s.e.as_contract(&s.governor.address, || {
        queue(&s.e, changed, &desc_hash, 10, default_state(&s.e, &pid));
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4200)")] // GovernorError::ProposalNotFound
fn cancel_fails_when_auth_entry_changed() {
    let s = setup_auth();
    let proposed = vec![&s.e, pull_action(&s, 100, 1, vec![&s.e, pull_entry(&s, 100)])];
    let (_, desc_hash) = pass_proposal(&s, &proposed);
    let changed = vec![&s.e, pull_action(&s, 100, 1, vec![&s.e, pull_entry(&s, 1_000)])];

    s.e.as_contract(&s.governor.address, || {
        cancel(&s.e, changed, &desc_hash);
    });
}

#[test]
fn propose_allows_same_calls_with_different_auth_entries() {
    let s = setup_auth();
    let description = String::from_str(&s.e, "Same calls");
    let small = vec![&s.e, pull_action(&s, 100, 1, vec![&s.e, pull_entry(&s, 100)])];
    let large = vec![&s.e, pull_action(&s, 100, 1, vec![&s.e, pull_entry(&s, 1_000)])];

    let (small_id, large_id) = s.e.as_contract(&s.governor.address, || {
        let settings = stored_settings(&s.e);
        let proposer = Address::generate(&s.e);
        (
            propose(&s.e, small, description.clone(), &proposer, &settings),
            propose(&s.e, large, description.clone(), &proposer, &settings),
        )
    });

    assert_ne!(small_id, large_id);
    assert_eq!(s.governor.proposal_state(&small_id), ProposalState::Pending);
    assert_eq!(s.governor.proposal_state(&large_id), ProposalState::Pending);
}

// ################## STORAGE KEY COMPATIBILITY TESTS ##################

/// `GovernorStorageKey` was split into `GovernorSettingsStorageKey` and
/// `ProposalStorageKey`. The enum name is not part of the encoded key, only
/// the variant name and its fields are, so a governor upgraded across the
/// split keeps reading its existing entries. This module writes every entry
/// with a copy of the old enum and reads it back through the current getters.
/// Renaming a variant (or changing its fields) makes this test fail instead of
/// silently orphaning live proposals and settings.
mod storage_key_compatibility {
    use soroban_sdk::{contracttype, testutils::Address as _, Address, BytesN, String};

    use crate::governor::{
        get_name, get_proposal_core, get_proposal_threshold, get_proposal_vote_counts, get_quorum,
        get_token_contract, get_version, get_voting_delay, get_voting_period, has_voted,
        test::setup_env, ProposalCore, ProposalState, ProposalVoteCounts, QuorumCheckpoint,
    };

    /// Copy of the storage key enum from before the split.
    #[derive(Clone)]
    #[contracttype]
    enum GovernorStorageKey {
        Name,
        Version,
        VotingDelay,
        VotingPeriod,
        ProposalThreshold,
        Proposal(BytesN<32>),
        NumQuorumCheckpoints,
        QuorumCheckpoint(u32),
        ProposalVote(BytesN<32>),
        HasVoted(BytesN<32>, Address),
        TokenContract,
    }

    #[test]
    fn entries_written_with_old_keys_are_read_by_new_getters() {
        let (e, contract_address) = setup_env();
        let pid = BytesN::from_array(&e, &[7; 32]);
        let proposer = Address::generate(&e);
        let voter = Address::generate(&e);
        let token = Address::generate(&e);

        e.as_contract(&contract_address, || {
            let instance = e.storage().instance();
            instance.set(&GovernorStorageKey::Name, &String::from_str(&e, "Old Governor"));
            instance.set(&GovernorStorageKey::Version, &String::from_str(&e, "1.0.0"));
            instance.set(&GovernorStorageKey::VotingDelay, &11u32);
            instance.set(&GovernorStorageKey::VotingPeriod, &22u32);
            instance.set(&GovernorStorageKey::ProposalThreshold, &33u128);
            instance.set(&GovernorStorageKey::NumQuorumCheckpoints, &1u32);
            instance.set(&GovernorStorageKey::TokenContract, &token);

            let persistent = e.storage().persistent();
            persistent.set(
                &GovernorStorageKey::Proposal(pid.clone()),
                &ProposalCore {
                    proposer: proposer.clone(),
                    vote_snapshot: 5,
                    vote_end: 6,
                    state: ProposalState::Queued,
                },
            );
            persistent.set(
                &GovernorStorageKey::ProposalVote(pid.clone()),
                &ProposalVoteCounts { against_votes: 1, for_votes: 2, abstain_votes: 3 },
            );
            persistent.set(&GovernorStorageKey::HasVoted(pid.clone(), voter.clone()), &true);
            persistent.set(
                &GovernorStorageKey::QuorumCheckpoint(0),
                &QuorumCheckpoint { ledger: 0, quorum: 44 },
            );

            assert_eq!(get_name(&e), String::from_str(&e, "Old Governor"));
            assert_eq!(get_version(&e), String::from_str(&e, "1.0.0"));
            assert_eq!(get_voting_delay(&e), 11);
            assert_eq!(get_voting_period(&e), 22);
            assert_eq!(get_proposal_threshold(&e), 33);
            assert_eq!(get_quorum(&e, 0), 44);
            assert_eq!(get_token_contract(&e), token);

            let core = get_proposal_core(&e, &pid);
            assert_eq!(core.proposer, proposer);
            assert_eq!(core.vote_snapshot, 5);
            assert_eq!(core.vote_end, 6);
            assert_eq!(core.state, ProposalState::Queued);

            let counts = get_proposal_vote_counts(&e, &pid);
            assert_eq!((counts.against_votes, counts.for_votes, counts.abstain_votes), (1, 2, 3));
            assert!(has_voted(&e, &pid, &voter));
        });
    }
}
