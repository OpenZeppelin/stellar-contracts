extern crate std;

use soroban_sdk::{
    auth::{ContractContext, InvokerContractAuthEntry, SubContractInvocation},
    contract, contractimpl, symbol_short,
    testutils::{Address as _, Events, Ledger},
    vec,
    xdr::{ScErrorCode, ScErrorType},
    Address, BytesN, Env, Event, IntoVal, Symbol, Val, Vec,
};

use crate::timelock::{
    cancel_operation, execute_operation, get_min_delay, get_operation_ledger, get_operation_state,
    hash_operation, is_operation_done, is_operation_pending, is_operation_ready, operation_exists,
    schedule_operation, set_min_delay, Operation, OperationExecuted, OperationScheduled,
    OperationState, Timelock, TimelockClient,
};

#[contract]
struct MockContract;

#[contract]
struct TargetContract;

#[contractimpl]
impl TargetContract {
    pub fn set_counter(e: &Env, counter: u32) {
        e.storage().instance().set(&symbol_short!("key"), &counter);
    }
}

fn create_operation(e: &Env) -> Operation {
    let target = e.register(TargetContract, ());
    Operation {
        target: target.clone(),
        function: Symbol::new(e, "set_counter"),
        args: vec![e, 1u32.into_val(e)],
        auth_entries: vec![e],
        predecessor: empty(e),
        salt: empty(e),
    }
}

fn empty(e: &Env) -> BytesN<32> {
    BytesN::<32>::from_array(e, &[0u8; 32])
}

#[test]
fn set_and_get_min_delay() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());

    e.as_contract(&contract_address, || {
        set_min_delay(&e, 100);
        assert_eq!(get_min_delay(&e), 100);

        set_min_delay(&e, 200);
        assert_eq!(get_min_delay(&e), 200);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4005)")]
fn get_min_delay_not_set() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());

    e.as_contract(&contract_address, || {
        get_min_delay(&e);
    });
}

#[test]
fn hash_operation_deterministic() {
    let e = Env::default();
    let operation = create_operation(&e);

    let hash1 = hash_operation(&e, &operation);
    let hash2 = hash_operation(&e, &operation);

    assert_eq!(hash1, hash2);
}

#[test]
fn hash_operation_different_with_salt() {
    let e = Env::default();
    let operation1 = create_operation(&e);
    let mut operation2 = operation1.clone();

    operation2.salt = BytesN::from_array(&e, &[1u8; 32]);

    let hash1 = hash_operation(&e, &operation1);
    let hash2 = hash_operation(&e, &operation2);

    assert_ne!(hash1, hash2);
}

#[test]
fn initial_operation_state() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());

    e.as_contract(&contract_address, || {
        let operation = create_operation(&e);
        let id = hash_operation(&e, &operation);

        assert_eq!(get_operation_state(&e, &id), OperationState::Unset);
        assert_eq!(get_operation_ledger(&e, &id), 0);
        assert!(!operation_exists(&e, &id));
        assert!(!is_operation_pending(&e, &id));
        assert!(!is_operation_ready(&e, &id));
        assert!(!is_operation_done(&e, &id));
    });
}

#[test]
fn schedule_operation_success() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    e.ledger().set_sequence_number(1000);

    e.as_contract(&contract_address, || {
        set_min_delay(&e, 100);
        let operation = create_operation(&e);

        let id = schedule_operation(&e, &operation, 150);

        assert_eq!(id, hash_operation(&e, &operation));
        assert_eq!(get_operation_state(&e, &id), OperationState::Waiting);
        assert_eq!(get_operation_ledger(&e, &id), 1150); // 1000 + 150
        assert!(operation_exists(&e, &id));
        assert!(is_operation_pending(&e, &id));
        assert!(!is_operation_ready(&e, &id));
        assert!(!is_operation_done(&e, &id));
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4005)")]
fn schedule_operation_min_delay_not_set() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());

    e.as_contract(&contract_address, || {
        let operation = create_operation(&e);
        schedule_operation(&e, &operation, 100);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4001)")]
fn schedule_operation_insufficient_delay() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());

    e.as_contract(&contract_address, || {
        set_min_delay(&e, 100);
        let operation = create_operation(&e);
        schedule_operation(&e, &operation, 50);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4000)")]
fn schedule_operation_already_scheduled() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());

    e.as_contract(&contract_address, || {
        set_min_delay(&e, 100);
        let operation = create_operation(&e);
        schedule_operation(&e, &operation, 100);
        schedule_operation(&e, &operation, 100);
    });
}

#[test]
fn operation_state_transitions() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    e.ledger().set_sequence_number(1000);

    e.as_contract(&contract_address, || {
        set_min_delay(&e, 100);
        let operation = create_operation(&e);

        let id = schedule_operation(&e, &operation, 100);

        // Initially waiting
        assert_eq!(get_operation_state(&e, &id), OperationState::Waiting);

        // Still waiting before delay
        e.ledger().set_sequence_number(1050);
        assert_eq!(get_operation_state(&e, &id), OperationState::Waiting);

        // Ready after delay
        e.ledger().set_sequence_number(1100);
        assert_eq!(get_operation_state(&e, &id), OperationState::Ready);
        assert!(is_operation_ready(&e, &id));

        // Execute
        execute_operation(&e, &operation);
        assert_eq!(get_operation_state(&e, &id), OperationState::Done);
        assert!(is_operation_done(&e, &id));
        assert!(!is_operation_pending(&e, &id));
    });
}

#[test]
fn execute_operation_success() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    e.ledger().set_sequence_number(1000);

    let target = e.as_contract(&contract_address, || {
        set_min_delay(&e, 100);
        let operation = create_operation(&e);
        schedule_operation(&e, &operation, 100);
        e.ledger().set_sequence_number(1100);

        execute_operation(&e, &operation);
        operation.target
    });

    e.as_contract(&target, || {
        assert_eq!(e.storage().instance().get(&symbol_short!("key")), Some(1u32))
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4002)")]
fn execute_operation_not_ready() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    e.ledger().set_sequence_number(1000);

    e.as_contract(&contract_address, || {
        set_min_delay(&e, 100);
        let operation = create_operation(&e);
        schedule_operation(&e, &operation, 100);

        // Try to execute before delay
        execute_operation(&e, &operation);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4002)")]
fn execute_operation_already_done() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    e.ledger().set_sequence_number(1000);

    e.as_contract(&contract_address, || {
        set_min_delay(&e, 100);
        let operation = create_operation(&e);
        schedule_operation(&e, &operation, 100);
        e.ledger().set_sequence_number(1100);

        execute_operation(&e, &operation);
        execute_operation(&e, &operation); // Try to execute again
    });
}

#[test]
fn cancel_operation_success() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    e.ledger().set_sequence_number(1000);

    e.as_contract(&contract_address, || {
        set_min_delay(&e, 100);
        let operation = create_operation(&e);

        let id = schedule_operation(&e, &operation, 100);
        assert!(is_operation_pending(&e, &id));

        cancel_operation(&e, &id);

        assert_eq!(get_operation_state(&e, &id), OperationState::Unset);
        assert!(!operation_exists(&e, &id));
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4002)")]
fn cancel_operation_not_pending() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());

    e.as_contract(&contract_address, || {
        let operation = create_operation(&e);
        let id = hash_operation(&e, &operation);
        cancel_operation(&e, &id);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4002)")]
fn cancel_operation_already_done() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    e.ledger().set_sequence_number(1000);

    e.as_contract(&contract_address, || {
        set_min_delay(&e, 100);
        let operation = create_operation(&e);
        let id = schedule_operation(&e, &operation, 100);
        e.ledger().set_sequence_number(1100);

        execute_operation(&e, &operation);
        cancel_operation(&e, &id);
    });
}

#[test]
fn predecessor_dependency() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    e.ledger().set_sequence_number(1000);

    e.as_contract(&contract_address, || {
        set_min_delay(&e, 100);

        // Create first operation
        let operation1 = create_operation(&e);
        let id1 = schedule_operation(&e, &operation1, 100);

        // Create second operation that depends on first
        let mut operation2 = create_operation(&e);
        operation2.predecessor = id1.clone();
        operation2.salt = BytesN::from_array(&e, &[1u8; 32]); // Different salt

        let id2 = schedule_operation(&e, &operation2, 100);

        e.ledger().set_sequence_number(1100);

        // Execute operation1 first
        execute_operation(&e, &operation1);

        // Now operation2 can be executed
        execute_operation(&e, &operation2);

        assert!(is_operation_done(&e, &id1));
        assert!(is_operation_done(&e, &id2));
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #4003)")]
fn predecessor_dependency_fails_when_not_executed() {
    let e = Env::default();
    let contract_address = e.register(MockContract, ());
    e.ledger().set_sequence_number(1000);

    e.as_contract(&contract_address, || {
        set_min_delay(&e, 100);

        // Create first operation
        let operation1 = create_operation(&e);
        let id1 = schedule_operation(&e, &operation1, 100);

        // Create second operation that depends on first
        let mut operation2 = create_operation(&e);
        operation2.predecessor = id1.clone();
        operation2.salt = BytesN::from_array(&e, &[1u8; 32]);

        schedule_operation(&e, &operation2, 100);

        e.ledger().set_sequence_number(1100);

        // Try to execute operation2 before operation1 - should panic
        execute_operation(&e, &operation2);
    });
}

// ################## AUTH ENTRIES TESTS ##################

const MIN_DELAY: u32 = 10;

/// A timelock built on the library's functions, with no roles: anyone can
/// schedule, execute and cancel. It has no `__check_auth`, so its address can
/// only authorize the calls it makes itself and those its operations list.
#[contract]
struct OpenTimelock;

#[contractimpl]
impl OpenTimelock {
    pub fn __constructor(e: &Env, min_delay: u32) {
        set_min_delay(e, min_delay);
    }
}

#[contractimpl(contracttrait)]
impl Timelock for OpenTimelock {
    fn schedule(e: &Env, operation: Operation, delay: u32, _proposer: Address) -> BytesN<32> {
        schedule_operation(e, &operation, delay)
    }

    fn execute(e: &Env, operation: Operation, _executor: Option<Address>) -> Val {
        execute_operation(e, &operation)
    }

    fn cancel(e: &Env, operation_id: BytesN<32>, _canceller: Address) {
        cancel_operation(e, &operation_id);
    }

    fn update_delay(e: &Env, new_delay: u32, _operator: Address) {
        set_min_delay(e, new_delay);
    }
}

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

struct AuthSetup<'a> {
    e: Env,
    timelock: TimelockClient<'a>,
    asset: MockAssetClient<'a>,
    vault: Address,
}

/// Registers an `OpenTimelock`, a `MockAsset` and a `MockVault`. No
/// authorization is mocked: the timelock's authorization comes only from its
/// direct calls and its auth entries.
fn setup_auth() -> AuthSetup<'static> {
    let e = Env::default();
    e.ledger().set_sequence_number(100);
    let timelock = e.register(OpenTimelock, (MIN_DELAY,));
    let asset = e.register(MockAsset, ());
    let vault = e.register(MockVault, ());
    AuthSetup {
        timelock: TimelockClient::new(&e, &timelock),
        asset: MockAssetClient::new(&e, &asset),
        vault,
        e,
    }
}

impl AuthSetup<'_> {
    /// Schedules `operation`, waits out the delay and returns its ID.
    fn schedule_ready(&self, operation: &Operation) -> BytesN<32> {
        let id = self.timelock.schedule(operation, &MIN_DELAY, &Address::generate(&self.e));
        self.e.ledger().set_sequence_number(self.e.ledger().sequence() + MIN_DELAY);
        id
    }

    fn execute(&self, operation: &Operation) {
        self.timelock.execute(operation, &None);
    }

    /// An operation calling `target.function(args)` with `auth_entries`.
    fn operation(
        &self,
        target: &Address,
        function: &str,
        args: Vec<Val>,
        auth_entries: Vec<InvokerContractAuthEntry>,
    ) -> Operation {
        Operation {
            target: target.clone(),
            function: Symbol::new(&self.e, function),
            args,
            auth_entries,
            predecessor: empty(&self.e),
            salt: empty(&self.e),
        }
    }

    /// An operation calling `vault.pull(asset, timelock, amount, times)`.
    fn pull_operation(
        &self,
        amount: i128,
        times: u32,
        auth_entries: Vec<InvokerContractAuthEntry>,
    ) -> Operation {
        let args = (self.asset.address.clone(), self.timelock.address.clone(), amount, times)
            .into_val(&self.e);
        self.operation(&self.vault, "pull", args, auth_entries)
    }

    /// The entry for one pull of `amount` from the timelock into the vault.
    fn pull_entry(&self, amount: i128) -> InvokerContractAuthEntry {
        transfer_entry(&self.e, &self.asset.address, &self.timelock.address, &self.vault, amount)
    }
}

/// The entry authorizing `asset.transfer(from, to, amount)`.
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

/// The error a client's `try_*` call returns when a nested call fails on
/// authorization. The host reports `Error(Auth, InvalidAction)` where the
/// check fails, but turns errors that are not contract errors into
/// `Error(Context, InvalidAction)` when they leave a contract call. Tests that
/// pin the authorization cause use `should_panic` instead.
fn failed_call() -> soroban_sdk::Error {
    soroban_sdk::Error::from_type_and_code(ScErrorType::Context, ScErrorCode::InvalidAction)
}

/// `TimelockError::InvalidOperationState` as a client's `try_*` call returns
/// it.
fn invalid_operation_state() -> soroban_sdk::Error {
    soroban_sdk::Error::from_contract_error(4002)
}

/// Off-chain clients compute operation IDs themselves, so the ID of a fixed
/// operation is pinned here. The expected value was computed outside the SDK:
/// the operation's `ScVal` map was encoded with `stellar xdr encode --type
/// ScVal` and hashed with `openssl dgst -keccak-256`. Renaming, adding or
/// removing a field of `Operation` changes every ID and fails this test.
#[test]
fn hash_operation_matches_pinned_id() {
    let e = Env::default();
    let asset = Address::from_str(&e, "CAAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQC526");
    let vault = Address::from_str(&e, "CABAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAFNSZ");
    let timelock =
        Address::from_str(&e, "CABQGAYDAMBQGAYDAMBQGAYDAMBQGAYDAMBQGAYDAMBQGAYDAMBQGCK3");
    let operation = Operation {
        target: vault.clone(),
        function: Symbol::new(&e, "pull"),
        args: (asset.clone(), timelock.clone(), 100i128, 1u32).into_val(&e),
        auth_entries: vec![&e, transfer_entry(&e, &asset, &timelock, &vault, 100)],
        predecessor: empty(&e),
        salt: BytesN::from_array(&e, &[1u8; 32]),
    };

    let expected = BytesN::from_array(
        &e,
        &[
            0xfb, 0x65, 0xeb, 0x6b, 0x27, 0xab, 0x7d, 0xc3, 0x14, 0x36, 0xc1, 0xfb, 0xd9, 0xcc,
            0x43, 0xb3, 0x98, 0xe7, 0x6f, 0x41, 0x1e, 0x83, 0xe7, 0xd5, 0x3a, 0x9a, 0xa4, 0x60,
            0xe5, 0x33, 0xb3, 0xaf,
        ],
    );

    assert_eq!(hash_operation(&e, &operation), expected);
}

#[test]
fn hash_operation_covers_auth_entries() {
    let s = setup_auth();
    let none = s.pull_operation(100, 1, vec![&s.e]);
    let one = s.pull_operation(100, 1, vec![&s.e, s.pull_entry(100)]);
    let other_amount = s.pull_operation(100, 1, vec![&s.e, s.pull_entry(99)]);
    let ordered = s.pull_operation(100, 1, vec![&s.e, s.pull_entry(100), s.pull_entry(1)]);
    let reordered = s.pull_operation(100, 1, vec![&s.e, s.pull_entry(1), s.pull_entry(100)]);

    let ids = [&none, &one, &other_amount, &ordered, &reordered]
        .map(|operation| s.timelock.hash_operation(operation));

    for (i, a) in ids.iter().enumerate() {
        for b in &ids[i + 1..] {
            assert_ne!(a, b);
        }
    }
}

#[test]
fn execute_fails_when_auth_entry_added() {
    let s = setup_auth();
    let scheduled = s.pull_operation(100, 1, vec![&s.e, s.pull_entry(100)]);
    s.schedule_ready(&scheduled);

    let mut changed = scheduled.clone();
    changed.auth_entries.push_back(s.pull_entry(1_000));
    let result = s.timelock.try_execute(&changed, &None);

    assert_eq!(result.err().unwrap().unwrap(), invalid_operation_state());
    assert_eq!(s.asset.received(&s.vault), 0);
}

#[test]
fn execute_fails_when_auth_entry_changed() {
    let s = setup_auth();
    let scheduled = s.pull_operation(100, 1, vec![&s.e, s.pull_entry(100)]);
    s.schedule_ready(&scheduled);

    let changed = s.pull_operation(100, 1, vec![&s.e, s.pull_entry(1_000)]);
    let result = s.timelock.try_execute(&changed, &None);

    assert_eq!(result.err().unwrap().unwrap(), invalid_operation_state());
    assert_eq!(s.asset.received(&s.vault), 0);
}

#[test]
fn execute_fails_when_auth_entries_reordered() {
    let s = setup_auth();
    let scheduled = s.pull_operation(100, 2, vec![&s.e, s.pull_entry(100), s.pull_entry(1)]);
    s.schedule_ready(&scheduled);

    let reordered = s.pull_operation(100, 2, vec![&s.e, s.pull_entry(1), s.pull_entry(100)]);
    let result = s.timelock.try_execute(&reordered, &None);

    assert_eq!(result.err().unwrap().unwrap(), invalid_operation_state());
}

#[test]
#[should_panic(expected = "Error(Contract, #4002)")]
fn cancel_fails_for_changed_operation() {
    let s = setup_auth();
    let scheduled = s.pull_operation(100, 1, vec![&s.e, s.pull_entry(100)]);
    s.timelock.schedule(&scheduled, &MIN_DELAY, &Address::generate(&s.e));

    let changed = s.pull_operation(100, 1, vec![&s.e]);
    let changed_id = s.timelock.hash_operation(&changed);
    s.timelock.cancel(&changed_id, &Address::generate(&s.e));
}

// Pins branch: schedule / same call, different auth_entries / it schedules
// two separate operations, and the identical operation again fails with
// OperationAlreadyScheduled
#[test]
fn schedule_allows_same_call_with_different_auth_entries() {
    let s = setup_auth();
    let proposer = Address::generate(&s.e);
    let with_entry = s.pull_operation(100, 1, vec![&s.e, s.pull_entry(100)]);
    let without_entry = s.pull_operation(100, 1, vec![&s.e]);

    let id_with = s.timelock.schedule(&with_entry, &MIN_DELAY, &proposer);
    let id_without = s.timelock.schedule(&without_entry, &MIN_DELAY, &proposer);

    assert_ne!(id_with, id_without);
    assert_eq!(s.timelock.get_operation_state(&id_with), OperationState::Waiting);
    assert_eq!(s.timelock.get_operation_state(&id_without), OperationState::Waiting);
    let again = s.timelock.try_schedule(&with_entry, &MIN_DELAY, &proposer);
    assert_eq!(again.err().unwrap().unwrap(), soroban_sdk::Error::from_contract_error(4000));
}

#[test]
fn schedule_emits_event_with_auth_entries() {
    let s = setup_auth();
    let operation = s.pull_operation(100, 1, vec![&s.e, s.pull_entry(100)]);

    let id = s.timelock.schedule(&operation, &MIN_DELAY, &Address::generate(&s.e));

    let events = s.e.events().all();
    assert_eq!(events.events().len(), 1);
    assert_eq!(
        events.events().first().unwrap(),
        &OperationScheduled {
            id: id.clone(),
            target: s.vault.clone(),
            function: Symbol::new(&s.e, "pull"),
            args: operation.args.clone(),
            auth_entries: vec![&s.e, s.pull_entry(100)],
            predecessor: empty(&s.e),
            salt: empty(&s.e),
            delay: MIN_DELAY,
        }
        .to_xdr(&s.e, &s.timelock.address)
    );
    // The fields the event shows are exactly the ones the ID covers.
    assert_eq!(s.timelock.hash_operation(&operation), id);
}

#[test]
fn execute_emits_event_with_auth_entries() {
    let s = setup_auth();
    let operation = s.pull_operation(100, 1, vec![&s.e, s.pull_entry(100)]);
    let id = s.schedule_ready(&operation);

    s.execute(&operation);

    let events = s.e.events().all();
    assert_eq!(events.events().len(), 1);
    assert_eq!(
        events.events().first().unwrap(),
        &OperationExecuted {
            id,
            target: s.vault.clone(),
            function: Symbol::new(&s.e, "pull"),
            args: operation.args.clone(),
            auth_entries: vec![&s.e, s.pull_entry(100)],
            predecessor: empty(&s.e),
            salt: empty(&s.e),
        }
        .to_xdr(&s.e, &s.timelock.address)
    );
}

#[test]
fn failed_deeper_call_leaves_operation_ready() {
    let s = setup_auth();
    let operation = s.pull_operation(100, 1, vec![&s.e]);
    let id = s.schedule_ready(&operation);

    let result = s.timelock.try_execute(&operation, &None);

    assert_eq!(result.err().unwrap().unwrap(), failed_call());
    assert_eq!(s.timelock.get_operation_state(&id), OperationState::Ready);
    assert_eq!(s.asset.received(&s.vault), 0);
    assert!(s.e.events().all().events().is_empty());
}

#[test]
#[should_panic(expected = "Error(Auth, InvalidAction)")]
fn execute_fails_for_deeper_call_without_auth_entries() {
    let s = setup_auth();
    let operation = s.pull_operation(100, 1, vec![&s.e]);
    s.schedule_ready(&operation);

    s.execute(&operation);
}

#[test]
fn execute_authorizes_deeper_call_listed_in_auth_entries() {
    let s = setup_auth();
    let operation = s.pull_operation(100, 1, vec![&s.e, s.pull_entry(100)]);
    let id = s.schedule_ready(&operation);

    s.execute(&operation);

    assert_eq!(s.timelock.get_operation_state(&id), OperationState::Done);
    assert_eq!(s.asset.received(&s.vault), 100);
}

#[test]
#[should_panic(expected = "Error(Auth, InvalidAction)")]
fn execute_fails_when_deeper_call_amount_differs_from_entry() {
    let s = setup_auth();
    let operation = s.pull_operation(100, 1, vec![&s.e, s.pull_entry(99)]);
    s.schedule_ready(&operation);

    s.execute(&operation);
}

#[test]
#[should_panic(expected = "Error(Auth, InvalidAction)")]
fn execute_fails_when_deeper_call_recipient_differs_from_entry() {
    let s = setup_auth();
    let elsewhere = Address::generate(&s.e);
    let entry = transfer_entry(&s.e, &s.asset.address, &s.timelock.address, &elsewhere, 100);
    let operation = s.pull_operation(100, 1, vec![&s.e, entry]);
    s.schedule_ready(&operation);

    s.execute(&operation);
}

#[test]
#[should_panic(expected = "Error(Auth, InvalidAction)")]
fn auth_entry_authorizes_only_one_call() {
    let s = setup_auth();
    // The vault pulls twice, but the transfer is listed once.
    let operation = s.pull_operation(100, 2, vec![&s.e, s.pull_entry(100)]);
    s.schedule_ready(&operation);

    s.execute(&operation);
}

#[test]
fn repeated_deeper_call_needs_entry_listed_per_call() {
    let s = setup_auth();
    let operation = s.pull_operation(100, 2, vec![&s.e, s.pull_entry(100), s.pull_entry(100)]);
    s.schedule_ready(&operation);

    s.execute(&operation);

    assert_eq!(s.asset.received(&s.vault), 200);
}

#[test]
fn unused_auth_entries_are_ignored() {
    let s = setup_auth();
    let operation = s.pull_operation(100, 1, vec![&s.e, s.pull_entry(100), s.pull_entry(5)]);
    let id = s.schedule_ready(&operation);

    s.execute(&operation);

    assert_eq!(s.timelock.get_operation_state(&id), OperationState::Done);
    assert_eq!(s.asset.received(&s.vault), 100);
}

/// The entry for `guarded_vault.pull_guarded(asset, timelock, 100)`, with the
/// transfer it makes nested inside when `nested` is `true`.
fn pull_guarded_entry(
    s: &AuthSetup,
    guarded_vault: &Address,
    nested: bool,
) -> InvokerContractAuthEntry {
    let e = &s.e;
    let sub_invocations = if nested {
        vec![e, transfer_entry(e, &s.asset.address, &s.timelock.address, guarded_vault, 100)]
    } else {
        vec![e]
    };
    InvokerContractAuthEntry::Contract(SubContractInvocation {
        context: ContractContext {
            contract: guarded_vault.clone(),
            fn_name: Symbol::new(e, "pull_guarded"),
            args: (s.asset.address.clone(), s.timelock.address.clone(), 100_i128).into_val(e),
        },
        sub_invocations,
    })
}

/// An operation calling `router.route(guarded_vault, asset, timelock, 100)`.
fn guarded_route_operation(
    s: &AuthSetup,
    router: &Address,
    guarded_vault: &Address,
    auth_entries: Vec<InvokerContractAuthEntry>,
) -> Operation {
    let args =
        (guarded_vault.clone(), s.asset.address.clone(), s.timelock.address.clone(), 100_i128)
            .into_val(&s.e);
    s.operation(router, "route", args, auth_entries)
}

#[test]
fn nested_auth_entry_authorizes_sub_invocation() {
    let s = setup_auth();
    let router = s.e.register(MockGuardedRouter, ());
    let guarded_vault = s.e.register(MockGuardedVault, ());
    let entry = pull_guarded_entry(&s, &guarded_vault, true);
    let operation = guarded_route_operation(&s, &router, &guarded_vault, vec![&s.e, entry]);
    let id = s.schedule_ready(&operation);

    s.execute(&operation);

    assert_eq!(s.timelock.get_operation_state(&id), OperationState::Done);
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
    let operation = guarded_route_operation(&s, &router, &guarded_vault, vec![&s.e, entry]);
    s.schedule_ready(&operation);

    s.execute(&operation);
}

/// An operation calling `guarded_vault.pull_guarded(asset, timelock, 100)`
/// directly.
fn direct_pull_operation(
    s: &AuthSetup,
    guarded_vault: &Address,
    auth_entries: Vec<InvokerContractAuthEntry>,
) -> Operation {
    let args = (s.asset.address.clone(), s.timelock.address.clone(), 100_i128).into_val(&s.e);
    s.operation(guarded_vault, "pull_guarded", args, auth_entries)
}

#[test]
#[should_panic(expected = "Error(Auth, InvalidAction)")]
fn auth_entry_for_the_target_call_itself_is_not_used() {
    let s = setup_auth();
    let guarded_vault = s.e.register(MockGuardedVault, ());
    // The timelock calls `pull_guarded` directly, so that call is authorized
    // without an entry and the entry naming it is never matched. The transfer
    // nested inside the entry is then not authorized either; it would need its
    // own top-level entry.
    let entry = pull_guarded_entry(&s, &guarded_vault, true);
    let operation = direct_pull_operation(&s, &guarded_vault, vec![&s.e, entry]);
    s.schedule_ready(&operation);

    s.execute(&operation);
}

#[test]
fn target_call_needs_entries_only_for_deeper_calls() {
    let s = setup_auth();
    let guarded_vault = s.e.register(MockGuardedVault, ());
    // Same direct call as above, listing only the transfer below it.
    let entry = transfer_entry(&s.e, &s.asset.address, &s.timelock.address, &guarded_vault, 100);
    let operation = direct_pull_operation(&s, &guarded_vault, vec![&s.e, entry]);
    let id = s.schedule_ready(&operation);

    s.execute(&operation);

    assert_eq!(s.timelock.get_operation_state(&id), OperationState::Done);
    assert_eq!(s.asset.received(&guarded_vault), 100);
}

#[test]
fn operation_debug_shows_auth_entry_count() {
    let s = setup_auth();
    let operation = s.pull_operation(100, 1, vec![&s.e, s.pull_entry(100), s.pull_entry(1)]);
    let id = s.timelock.hash_operation(&operation);

    let debug = std::format!("{operation:?}");
    assert!(debug.starts_with("Operation { target: "));
    assert!(debug.contains("auth_entries: 2, predecessor: "));

    let scheduled = OperationScheduled {
        id: id.clone(),
        target: operation.target.clone(),
        function: operation.function.clone(),
        args: operation.args.clone(),
        auth_entries: operation.auth_entries.clone(),
        predecessor: operation.predecessor.clone(),
        salt: operation.salt.clone(),
        delay: MIN_DELAY,
    };
    let debug = std::format!("{scheduled:?}");
    assert!(debug.starts_with("OperationScheduled { id: "));
    assert!(debug.contains("auth_entries: 2, predecessor: "));

    let executed = OperationExecuted {
        id,
        target: operation.target.clone(),
        function: operation.function.clone(),
        args: operation.args.clone(),
        auth_entries: operation.auth_entries.clone(),
        predecessor: operation.predecessor,
        salt: operation.salt,
    };
    let debug = std::format!("{executed:?}");
    assert!(debug.starts_with("OperationExecuted { id: "));
    assert!(debug.contains("auth_entries: 2, predecessor: "));
}
