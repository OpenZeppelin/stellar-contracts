extern crate std;

use soroban_sdk::{
    auth::{
        Context, ContractContext, CreateContractWithConstructorHostFnContext,
        InvokerContractAuthEntry, SubContractInvocation,
    },
    contract, contractimpl, symbol_short,
    testutils::{Address as _, BytesN as _, Events, Ledger, MockAuth, MockAuthInvoke},
    vec,
    xdr::{
        InvokeContractArgs, ScAddress, ScErrorCode, ScErrorType, ScSymbol, ScVal,
        SorobanAddressCredentials, SorobanAuthorizationEntry, SorobanAuthorizedFunction,
        SorobanAuthorizedInvocation, SorobanCredentials,
    },
    Address, BytesN, ContractExecutable, Env, Event, IntoVal, Symbol, TryFromVal, Val, Vec,
};
use stellar_governance::timelock::{Operation, OperationExecuted, OperationState, TimelockError};

use crate::{OperationMeta, TimelockController, TimelockControllerClient};

// Helper function to create empty BytesN<32>
fn empty(e: &Env) -> BytesN<32> {
    BytesN::<32>::from_array(e, &[0u8; 32])
}

// Helper function to build an operation with no auth entries, no predecessor
// and an empty salt
fn operation(e: &Env, target: &Address, function: Symbol, args: &Vec<Val>) -> Operation {
    Operation {
        target: target.clone(),
        function,
        args: args.clone(),
        auth_entries: Vec::new(e),
        predecessor: empty(e),
        salt: empty(e),
    }
}

// Mock target contract for testing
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

#[test]
fn initialization() {
    let e = Env::default();
    e.mock_all_auths();

    let proposer = Address::generate(&e);
    let executor = Address::generate(&e);
    let admin = Address::generate(&e);

    let timelock = e.register(
        TimelockController,
        (10u32, vec![&e, proposer.clone()], vec![&e, executor.clone()], Some(admin.clone())),
    );

    let client = TimelockControllerClient::new(&e, &timelock);

    assert_eq!(client.get_min_delay(), 10);

    // Check roles are granted
    assert!(client.has_role(&proposer, &symbol_short!("proposer")).is_some());
    assert!(client.has_role(&proposer, &symbol_short!("canceller")).is_some());
    assert!(client.has_role(&executor, &symbol_short!("executor")).is_some());
    assert_eq!(client.get_admin(), Some(admin));
}

#[test]
fn schedule_and_execute_operation() {
    let e = Env::default();
    e.mock_all_auths();

    let proposer = Address::generate(&e);
    let executor = Address::generate(&e);
    let target = e.register(TargetContract, ());

    let timelock = e.register(
        TimelockController,
        (10u32, vec![&e, proposer.clone()], vec![&e, executor.clone()], None::<Address>),
    );

    let client = TimelockControllerClient::new(&e, &timelock);
    let target_client = TargetContractClient::new(&e, &target);

    let args = vec![&e, 42u32.into_val(&e)];
    let operation_id =
        client.schedule(&operation(&e, &target, symbol_short!("set_value"), &args), &10, &proposer);

    assert!(client.get_operation_state(&operation_id) != OperationState::Unset);
    assert!(matches!(
        client.get_operation_state(&operation_id),
        OperationState::Waiting | OperationState::Ready
    ));
    assert_ne!(client.get_operation_state(&operation_id), OperationState::Ready);

    // Advance ledgers to make operation ready
    e.ledger().with_mut(|li| li.sequence_number += 10);

    assert_eq!(client.get_operation_state(&operation_id), OperationState::Ready);

    client.execute(&operation(&e, &target, symbol_short!("set_value"), &args), &Some(executor));

    assert_eq!(target_client.get_value(), 42);
    assert_eq!(client.get_operation_state(&operation_id), OperationState::Done);
}

#[test]
fn schedule_and_execute_operation_no_executors() {
    let e = Env::default();
    e.mock_all_auths();

    let proposer = Address::generate(&e);
    let target = e.register(TargetContract, ());

    let timelock = e.register(
        TimelockController,
        // no executors
        (10u32, vec![&e, proposer.clone()], Vec::<Address>::new(&e), None::<Address>),
    );

    let client = TimelockControllerClient::new(&e, &timelock);
    let target_client = TargetContractClient::new(&e, &target);

    let args = vec![&e, 42u32.into_val(&e)];
    let operation_id =
        client.schedule(&operation(&e, &target, symbol_short!("set_value"), &args), &10, &proposer);

    assert!(client.get_operation_state(&operation_id) != OperationState::Unset);
    assert!(matches!(
        client.get_operation_state(&operation_id),
        OperationState::Waiting | OperationState::Ready
    ));
    assert_ne!(client.get_operation_state(&operation_id), OperationState::Ready);

    e.ledger().with_mut(|li| li.sequence_number += 10);

    assert_eq!(client.get_operation_state(&operation_id), OperationState::Ready);

    // any address
    client.execute(&operation(&e, &target, symbol_short!("set_value"), &args), &None);

    assert_eq!(target_client.get_value(), 42);
    assert_eq!(client.get_operation_state(&operation_id), OperationState::Done);
}

#[test]
fn schedule_and_execute_self_admin_operation() {
    let e = Env::default();

    let proposer = Address::generate(&e);
    let executor = Address::generate(&e);

    let timelock = e.register(
        TimelockController,
        (10u32, vec![&e, proposer.clone()], vec![&e, executor.clone()], None::<Address>),
    );

    let client = TimelockControllerClient::new(&e, &timelock);

    let args = vec![&e, 42u32.into_val(&e)];
    let operation_id = client
        .mock_auths(&[MockAuth {
            address: &proposer,
            invoke: &MockAuthInvoke {
                contract: &timelock,
                fn_name: "schedule",
                args: (
                    operation(&e, &timelock, Symbol::new(&e, "update_delay"), &args),
                    10u32,
                    proposer.clone(),
                )
                    .into_val(&e),
                sub_invokes: &[],
            },
        }])
        .schedule(
            &operation(&e, &timelock, Symbol::new(&e, "update_delay"), &args),
            &10,
            &proposer,
        );

    // Check operation is pending
    assert!(client.get_operation_state(&operation_id) != OperationState::Unset);
    assert!(matches!(
        client.get_operation_state(&operation_id),
        OperationState::Waiting | OperationState::Ready
    ));
    assert_ne!(client.get_operation_state(&operation_id), OperationState::Ready);

    e.ledger().with_mut(|li| li.sequence_number += 10);

    assert_eq!(client.get_operation_state(&operation_id), OperationState::Ready);

    // Mock executor's require_auth_for_args() that's called in `__check_auth`
    e.mock_auths(&[MockAuth {
        address: &executor,
        invoke: &MockAuthInvoke {
            contract: &timelock,
            fn_name: "__check_auth",
            args: (
                Symbol::new(&e, "execute_op"),
                timelock.clone(),
                Symbol::new(&e, "update_delay"),
                args.clone(),
                empty(&e),
                empty(&e),
            )
                .into_val(&e),
            sub_invokes: &[],
        },
    }]);

    // `__check_auth` can't be called directly, hence we need to use
    // `try_invoke_contract_check_auth` testing utility that emulates being
    // called by the Soroban host during a `require_auth` call.
    e.try_invoke_contract_check_auth::<TimelockError>(
        &timelock,
        &BytesN::random(&e),
        vec![
            &e,
            OperationMeta {
                predecessor: empty(&e),
                salt: empty(&e),
                executor: Some(executor.clone()),
            },
        ]
        .into_val(&e),
        &vec![
            &e,
            Context::Contract(ContractContext {
                contract: timelock.clone(),
                fn_name: Symbol::new(&e, "update_delay"),
                args: args.clone(),
            }),
        ],
    )
    .unwrap();

    assert_eq!(client.get_operation_state(&operation_id), OperationState::Done);
}

#[test]
fn cancel_operation() {
    let e = Env::default();
    e.mock_all_auths();

    let proposer = Address::generate(&e);
    let target = e.register(TargetContract, ());

    let timelock = e.register(
        TimelockController,
        (10u32, vec![&e, proposer.clone()], Vec::<Address>::new(&e), None::<Address>),
    );

    let client = TimelockControllerClient::new(&e, &timelock);

    let args = vec![&e, 42u32.into_val(&e)];
    let operation_id =
        client.schedule(&operation(&e, &target, symbol_short!("set_value"), &args), &10, &proposer);

    assert!(matches!(
        client.get_operation_state(&operation_id),
        OperationState::Waiting | OperationState::Ready
    ));

    client.cancel(&operation_id, &proposer);

    // Check operation is no longer existing
    assert_eq!(client.get_operation_state(&operation_id), OperationState::Unset);
}

#[test]
#[should_panic(expected = "#4001")]
fn schedule_with_insufficient_delay() {
    let e = Env::default();
    e.mock_all_auths();

    let proposer = Address::generate(&e);
    let target = e.register(TargetContract, ());

    let timelock = e.register(
        TimelockController,
        (10u32, vec![&e, proposer.clone()], Vec::<Address>::new(&e), None::<Address>),
    );

    let client = TimelockControllerClient::new(&e, &timelock);

    // Try to schedule with delay less than minimum
    let args = vec![&e, 42u32.into_val(&e)];
    // Less than min delay of 10
    client.schedule(&operation(&e, &target, symbol_short!("set_value"), &args), &5, &proposer);
}

#[test]
#[should_panic(expected = "#4002")]
fn execute_before_ready() {
    let e = Env::default();
    e.mock_all_auths();

    let proposer = Address::generate(&e);
    let executor = Address::generate(&e);
    let target = e.register(TargetContract, ());

    let timelock = e.register(
        TimelockController,
        (10u32, vec![&e, proposer.clone()], vec![&e, executor.clone()], None::<Address>),
    );

    let client = TimelockControllerClient::new(&e, &timelock);

    // Schedule operation
    let args = vec![&e, 42u32.into_val(&e)];
    client.schedule(&operation(&e, &target, symbol_short!("set_value"), &args), &10, &proposer);

    // Try to execute before delay passes (should panic)
    client.execute(&operation(&e, &target, symbol_short!("set_value"), &args), &Some(executor));
}

// ################## AUTH ENTRIES TESTS ##################

const MIN_DELAY: u32 = 10;

/// A token stand-in: `transfer` requires the authorization of `from` and
/// records what each recipient received.
#[contract]
pub struct AssetContract;

#[contractimpl]
impl AssetContract {
    pub fn transfer(e: &Env, from: Address, to: Address, amount: i128) {
        from.require_auth();
        let received: i128 = e.storage().instance().get(&to).unwrap_or(0);
        e.storage().instance().set(&to, &(received + amount));
    }

    pub fn received(e: &Env, account: Address) -> i128 {
        e.storage().instance().get(&account).unwrap_or(0)
    }
}

/// A vault stand-in: `deposit` pulls `amount` of `asset` from `from`, which
/// needs `from`'s authorization one level below the call to `deposit`.
#[contract]
pub struct VaultContract;

#[contractimpl]
impl VaultContract {
    pub fn deposit(e: &Env, asset: Address, from: Address, amount: i128) {
        AssetContractClient::new(e, &asset).transfer(&from, &e.current_contract_address(), &amount);
    }
}

/// A factory stand-in: `deploy` deploys `wasm_hash` at the address derived
/// from `deployer` and `salt`, so `deployer` must authorize the deployment.
#[contract]
pub struct FactoryContract;

#[contractimpl]
impl FactoryContract {
    pub fn deploy(
        e: &Env,
        deployer: Address,
        wasm_hash: BytesN<32>,
        salt: BytesN<32>,
        admin: Address,
    ) -> Address {
        e.deployer()
            .with_address(deployer, salt)
            .deploy_contract(ContractExecutable::Wasm(wasm_hash), (admin, DEPLOYED_SUPPLY))
    }
}

/// The contract the factory deploys: a fungible token minting
/// `initial_supply` to `admin` in its constructor.
mod deployed {
    soroban_sdk::contractimport!(file = "../upgradeable/testdata/upgradeable_v1_example.wasm");
}

const DEPLOYED_SUPPLY: i128 = 1000;

struct AuthSetup<'a> {
    e: Env,
    timelock: TimelockControllerClient<'a>,
    proposer: Address,
    executor: Address,
}

/// Registers a timelock with one proposer and one executor. No authorization
/// is mocked globally: each call mocks only the proposer's or the executor's.
fn setup_auth() -> AuthSetup<'static> {
    let e = Env::default();
    let proposer = Address::generate(&e);
    let executor = Address::generate(&e);
    let timelock = e.register(
        TimelockController,
        (MIN_DELAY, vec![&e, proposer.clone()], vec![&e, executor.clone()], None::<Address>),
    );
    AuthSetup { timelock: TimelockControllerClient::new(&e, &timelock), proposer, executor, e }
}

impl AuthSetup<'_> {
    /// Schedules `operation` as the proposer and waits out the delay.
    fn schedule_ready(&self, operation: &Operation) -> BytesN<32> {
        let id = self
            .timelock
            .mock_auths(&[MockAuth {
                address: &self.proposer,
                invoke: &MockAuthInvoke {
                    contract: &self.timelock.address,
                    fn_name: "schedule",
                    args: (operation.clone(), MIN_DELAY, self.proposer.clone()).into_val(&self.e),
                    sub_invokes: &[],
                },
            }])
            .schedule(operation, &MIN_DELAY, &self.proposer);
        self.e.ledger().with_mut(|li| li.sequence_number += MIN_DELAY);
        id
    }

    /// Executes `operation` as the executor. Only the executor's own
    /// authorization is mocked.
    fn execute(&self, operation: &Operation) -> Result<(), soroban_sdk::Error> {
        let executor = Some(self.executor.clone());
        self.timelock
            .mock_auths(&[MockAuth {
                address: &self.executor,
                invoke: &MockAuthInvoke {
                    contract: &self.timelock.address,
                    fn_name: "execute",
                    args: (operation.clone(), executor.clone()).into_val(&self.e),
                    sub_invokes: &[],
                },
            }])
            .try_execute(operation, &executor)
            .map(|_| ())
            .map_err(|err| err.unwrap())
    }
}

/// The error a client's `try_*` call returns when an authorization check fails
/// inside the call. The host raises `Error(Auth, InvalidAction)` and reports
/// it as `Error(Context, InvalidAction)` once it leaves the contract call.
fn failed_auth() -> soroban_sdk::Error {
    soroban_sdk::Error::from_type_and_code(ScErrorType::Context, ScErrorCode::InvalidAction)
}

/// An operation calling `vault.deposit(asset, timelock, amount)`, with the
/// transfer it makes listed in `auth_entries` when `with_entry` is `true`.
fn deposit_operation(
    s: &AuthSetup,
    asset: &Address,
    vault: &Address,
    amount: i128,
    with_entry: bool,
) -> Operation {
    let e = &s.e;
    let timelock = s.timelock.address.clone();
    let auth_entries = if with_entry {
        vec![
            e,
            InvokerContractAuthEntry::Contract(SubContractInvocation {
                context: ContractContext {
                    contract: asset.clone(),
                    fn_name: Symbol::new(e, "transfer"),
                    args: (timelock.clone(), vault.clone(), amount).into_val(e),
                },
                sub_invocations: vec![e],
            }),
        ]
    } else {
        vec![e]
    };
    Operation {
        target: vault.clone(),
        function: Symbol::new(e, "deposit"),
        args: (asset.clone(), timelock, amount).into_val(e),
        auth_entries,
        predecessor: empty(e),
        salt: empty(e),
    }
}

#[test]
fn vault_deposit_fails_without_auth_entries() {
    let s = setup_auth();
    let asset = s.e.register(AssetContract, ());
    let vault = s.e.register(VaultContract, ());
    let operation = deposit_operation(&s, &asset, &vault, 400, false);
    let id = s.schedule_ready(&operation);

    assert_eq!(s.execute(&operation), Err(failed_auth()));
    assert_eq!(s.timelock.get_operation_state(&id), OperationState::Ready);
    assert_eq!(AssetContractClient::new(&s.e, &asset).received(&vault), 0);
}

#[test]
fn vault_deposit_with_auth_entries_moves_exact_amount() {
    let s = setup_auth();
    let asset = s.e.register(AssetContract, ());
    let vault = s.e.register(VaultContract, ());
    let operation = deposit_operation(&s, &asset, &vault, 400, true);
    let id = s.schedule_ready(&operation);

    assert_eq!(s.execute(&operation), Ok(()));
    assert_eq!(s.timelock.get_operation_state(&id), OperationState::Done);
    assert_eq!(AssetContractClient::new(&s.e, &asset).received(&vault), 400);
}

/// The timelock's `__check_auth` refuses to approve a token transfer from the
/// timelock: it approves only calls to the timelock itself. Deeper calls of an
/// operation get the timelock's authorization through `auth_entries` instead.
#[test]
fn check_auth_rejects_token_transfer_from_timelock() {
    let s = setup_auth();
    let asset = s.e.register(AssetContract, ());
    let context = Context::Contract(ContractContext {
        contract: asset,
        fn_name: Symbol::new(&s.e, "transfer"),
        args: (s.timelock.address.clone(), Address::generate(&s.e), 100_i128).into_val(&s.e),
    });
    let signature =
        vec![&s.e, OperationMeta { predecessor: empty(&s.e), salt: empty(&s.e), executor: None }];

    let result = s.e.try_invoke_contract_check_auth::<TimelockError>(
        &s.timelock.address,
        &BytesN::random(&s.e),
        signature.into_val(&s.e),
        &vec![&s.e, context],
    );

    assert_eq!(result, Err(Ok(TimelockError::Unauthorized)));
}

/// `__check_auth` rebuilds a self-administration operation with an empty
/// `auth_entries`, so one scheduled with entries is not found.
#[test]
fn self_admin_operation_with_auth_entries_is_not_found() {
    let e = Env::default();
    let proposer = Address::generate(&e);
    // No executors, so `__check_auth` checks only the operation itself.
    let timelock = e.register(
        TimelockController,
        (MIN_DELAY, vec![&e, proposer.clone()], Vec::<Address>::new(&e), None::<Address>),
    );
    let client = TimelockControllerClient::new(&e, &timelock);
    let args: Vec<Val> = vec![&e, 42u32.into_val(&e), timelock.into_val(&e)];
    let mut operation = operation(&e, &timelock, Symbol::new(&e, "update_delay"), &args);
    operation.auth_entries = vec![
        &e,
        InvokerContractAuthEntry::Contract(SubContractInvocation {
            context: ContractContext {
                contract: Address::generate(&e),
                fn_name: Symbol::new(&e, "transfer"),
                args: vec![&e],
            },
            sub_invocations: vec![&e],
        }),
    ];
    e.mock_all_auths();
    let id = client.schedule(&operation, &MIN_DELAY, &proposer);
    e.ledger().with_mut(|li| li.sequence_number += MIN_DELAY);
    assert_eq!(client.get_operation_state(&id), OperationState::Ready);

    let result = e.try_invoke_contract_check_auth::<TimelockError>(
        &timelock,
        &BytesN::random(&e),
        vec![&e, OperationMeta { predecessor: empty(&e), salt: empty(&e), executor: None }]
            .into_val(&e),
        &vec![
            &e,
            Context::Contract(ContractContext {
                contract: timelock.clone(),
                fn_name: Symbol::new(&e, "update_delay"),
                args,
            }),
        ],
    );

    assert_eq!(result, Err(Ok(TimelockError::InvalidOperationState)));
    assert_eq!(client.get_operation_state(&id), OperationState::Ready);
}

/// An operation calling `factory.deploy(timelock, wasm_hash, salt, admin)`,
/// with the matching create entry when `with_entry` is `true`. Returns the
/// operation, the address the contract gets and its admin.
fn factory_operation(
    s: &AuthSetup,
    factory: &Address,
    with_entry: bool,
) -> (Operation, Address, Address) {
    let e = &s.e;
    let wasm_hash = e.deployer().upload_contract_wasm(deployed::WASM);
    let salt = BytesN::from_array(e, &[7; 32]);
    let admin = Address::generate(e);
    let timelock = s.timelock.address.clone();
    let args = (timelock.clone(), wasm_hash.clone(), salt.clone(), admin.clone()).into_val(e);
    let mut deploy = operation(e, factory, Symbol::new(e, "deploy"), &args);
    if with_entry {
        deploy.auth_entries = vec![
            e,
            InvokerContractAuthEntry::CreateContractWithCtorHostFn(
                CreateContractWithConstructorHostFnContext {
                    executable: ContractExecutable::Wasm(wasm_hash),
                    salt: salt.clone(),
                    constructor_args: (admin.clone(), DEPLOYED_SUPPLY).into_val(e),
                },
            ),
        ];
    }
    let expected = e.deployer().with_address(timelock, salt).deployed_address();
    (deploy, expected, admin)
}

#[test]
fn factory_deploy_fails_without_create_auth_entry() {
    let s = setup_auth();
    let factory = s.e.register(FactoryContract, ());
    let (operation, _, _) = factory_operation(&s, &factory, false);
    s.schedule_ready(&operation);

    assert_eq!(s.execute(&operation), Err(failed_auth()));
}

#[test]
fn factory_deploy_with_create_auth_entry() {
    let s = setup_auth();
    let factory = s.e.register(FactoryContract, ());
    let (operation, expected, admin) = factory_operation(&s, &factory, true);
    let id = s.schedule_ready(&operation);

    assert_eq!(s.execute(&operation), Ok(()));
    assert_eq!(s.timelock.get_operation_state(&id), OperationState::Done);
    // The contract exists at the timelock-derived address, constructed with
    // the approved arguments.
    assert_eq!(deployed::Client::new(&s.e, &expected).balance(&admin), DEPLOYED_SUPPLY);
}

// Pins branch: schedule / caller without the proposer role / it fails with
// AccessControlError::Unauthorized
#[test]
#[should_panic(expected = "Error(Contract, #2000)")]
fn schedule_fails_for_account_without_proposer_role() {
    let s = setup_auth();
    let e = &s.e;
    e.mock_all_auths();
    let target = e.register(TargetContract, ());
    let op = operation(e, &target, symbol_short!("set_value"), &vec![e, 42u32.into_val(e)]);

    s.timelock.schedule(&op, &MIN_DELAY, &Address::generate(e));
}

// Pins branch: execute / executors configured / caller without the executor
// role / it fails with AccessControlError::Unauthorized and the operation
// stays Ready
#[test]
fn execute_fails_for_account_without_executor_role() {
    let s = setup_auth();
    let e = &s.e;
    let target = e.register(TargetContract, ());
    let op = operation(e, &target, symbol_short!("set_value"), &vec![e, 42u32.into_val(e)]);
    let id = s.schedule_ready(&op);
    e.mock_all_auths();

    let result = s.timelock.try_execute(&op, &Some(Address::generate(e)));

    assert_eq!(result.err().unwrap().unwrap(), soroban_sdk::Error::from_contract_error(2000));
    assert_eq!(s.timelock.get_operation_state(&id), OperationState::Ready);
}

/// The call of `operation` as a node of an authorization entry, with `nested`
/// listed under it.
fn self_admin_call(
    e: &Env,
    operation: &Operation,
    nested: &[SorobanAuthorizedInvocation],
) -> SorobanAuthorizedInvocation {
    let args: std::vec::Vec<ScVal> =
        operation.args.iter().map(|arg| ScVal::try_from_val(e, &arg).unwrap()).collect();
    SorobanAuthorizedInvocation {
        function: SorobanAuthorizedFunction::ContractFn(InvokeContractArgs {
            contract_address: ScAddress::from(&operation.target),
            function_name: ScSymbol::try_from_val(e, &operation.function.to_symbol_val()).unwrap(),
            args: args.try_into().unwrap(),
        }),
        sub_invocations: nested.to_vec().try_into().unwrap(),
    }
}

/// The timelock's approval of `root`, checked by its `__check_auth`. The
/// signature is a list with one `OperationMeta` per call in the entry.
fn self_admin_entry(
    e: &Env,
    timelock: &Address,
    nonce: i64,
    calls: u32,
    root: SorobanAuthorizedInvocation,
) -> SorobanAuthorizationEntry {
    let mut signature: Vec<OperationMeta> = Vec::new(e);
    for _ in 0..calls {
        signature.push_back(OperationMeta {
            predecessor: empty(e),
            salt: empty(e),
            executor: None,
        });
    }
    SorobanAuthorizationEntry {
        credentials: SorobanCredentials::Address(SorobanAddressCredentials {
            address: ScAddress::from(timelock),
            nonce,
            signature_expiration_ledger: e.ledger().sequence() + 100,
            signature: ScVal::try_from_val(e, &signature.to_val()).unwrap(),
        }),
        root_invocation: root,
    }
}

// Pins branch: __check_auth / self-administration called through the host /
// ready operation with an empty auth_entries / it approves update_delay, marks
// the operation Done and emits OperationExecuted with an empty auth_entries
#[test]
fn self_admin_through_host_emits_executed_event_with_empty_list() {
    let e = Env::default();
    let proposer = Address::generate(&e);
    // No executors, so the timelock's approval needs no other signer.
    let timelock = e.register(
        TimelockController,
        (MIN_DELAY, vec![&e, proposer.clone()], Vec::<Address>::new(&e), None::<Address>),
    );
    let client = TimelockControllerClient::new(&e, &timelock);
    let args: Vec<Val> = (42u32, timelock.clone()).into_val(&e);
    let op = operation(&e, &timelock, Symbol::new(&e, "update_delay"), &args);
    e.mock_all_auths();
    let id = client.schedule(&op, &MIN_DELAY, &proposer);
    e.ledger().with_mut(|li| li.sequence_number += MIN_DELAY);

    e.set_auths(&[self_admin_entry(&e, &timelock, 1, 1, self_admin_call(&e, &op, &[]))]);

    client.update_delay(&42, &timelock);

    // Read the events before any other call: they cover only the last one.
    let events = e.events().all();
    assert!(events.events().contains(
        &OperationExecuted {
            id: id.clone(),
            target: timelock.clone(),
            function: Symbol::new(&e, "update_delay"),
            args,
            auth_entries: Vec::new(&e),
            predecessor: empty(&e),
            salt: empty(&e),
        }
        .to_xdr(&e, &timelock)
    ));
    assert_eq!(client.get_min_delay(), 42);
    assert_eq!(client.get_operation_state(&id), OperationState::Done);
}

/// The host passes every call listed in an authorization entry to
/// `__check_auth`, even a nested one that is never made. Approving it would
/// mark its operation as executed without running it.
#[test]
fn self_admin_through_host_rejects_nested_ready_operation() {
    let e = Env::default();
    let proposer = Address::generate(&e);
    // No executors, so anyone can submit the entry.
    let timelock = e.register(
        TimelockController,
        (MIN_DELAY, vec![&e, proposer.clone()], Vec::<Address>::new(&e), None::<Address>),
    );
    let client = TimelockControllerClient::new(&e, &timelock);
    let proposer_role = symbol_short!("proposer");
    let update = operation(
        &e,
        &timelock,
        Symbol::new(&e, "update_delay"),
        &(42u32, timelock.clone()).into_val(&e),
    );
    let revoke = operation(
        &e,
        &timelock,
        Symbol::new(&e, "revoke_role"),
        &(proposer.clone(), proposer_role.clone(), timelock.clone()).into_val(&e),
    );
    e.mock_all_auths();
    let update_id = client.schedule(&update, &MIN_DELAY, &proposer);
    let revoke_id = client.schedule(&revoke, &MIN_DELAY, &proposer);
    e.ledger().with_mut(|li| li.sequence_number += MIN_DELAY);

    // `revoke_role` is listed under `update_delay`, which never calls it.
    let nested = self_admin_call(&e, &revoke, &[]);
    let root = self_admin_call(&e, &update, &[nested]);
    e.set_auths(&[self_admin_entry(&e, &timelock, 1, 2, root)]);
    assert_eq!(client.try_update_delay(&42, &timelock), Err(Ok(failed_auth())));

    assert_eq!(client.get_min_delay(), MIN_DELAY);
    assert_eq!(client.get_operation_state(&update_id), OperationState::Ready);
    assert_eq!(client.get_operation_state(&revoke_id), OperationState::Ready);

    // Each operation runs with an entry of its own.
    e.set_auths(&[self_admin_entry(&e, &timelock, 2, 1, self_admin_call(&e, &update, &[]))]);
    client.update_delay(&42, &timelock);
    e.set_auths(&[self_admin_entry(&e, &timelock, 3, 1, self_admin_call(&e, &revoke, &[]))]);
    client.revoke_role(&proposer, &proposer_role, &timelock);

    assert_eq!(client.get_operation_state(&update_id), OperationState::Done);
    assert_eq!(client.get_operation_state(&revoke_id), OperationState::Done);
    assert!(client.has_role(&proposer, &proposer_role).is_none());
}

#[test]
fn external_admin_hands_over_to_timelock() {
    let e = Env::default();

    let proposer = Address::generate(&e);
    let admin = Address::generate(&e);

    let timelock = e.register(
        TimelockController,
        (10u32, vec![&e, proposer.clone()], Vec::<Address>::new(&e), Some(admin.clone())),
    );
    let client = TimelockControllerClient::new(&e, &timelock);

    let schedule = |op: &Operation| {
        e.mock_all_auths();
        client.schedule(op, &10, &proposer)
    };
    // The timelock's own approval of `op`, checked by the real `__check_auth`
    let approve = |op: &Operation, nonce: i64| {
        [self_admin_entry(&e, &timelock, nonce, 1, self_admin_call(&e, op, &[]))]
    };

    e.mock_all_auths();
    client.transfer_admin_role(&timelock, &(e.ledger().sequence() + 100));

    let accept = operation(&e, &timelock, Symbol::new(&e, "accept_admin_transfer"), &Vec::new(&e));
    let accept_id = schedule(&accept);

    // The transfer can't be accepted before the delay passes
    assert!(client.set_auths(&approve(&accept, 1)).try_accept_admin_transfer().is_err());
    assert_eq!(client.get_admin(), Some(admin.clone()));

    e.ledger().with_mut(|li| li.sequence_number += 10);

    client.set_auths(&approve(&accept, 2)).accept_admin_transfer();
    assert_eq!(client.get_operation_state(&accept_id), OperationState::Done);
    assert_eq!(client.get_admin(), Some(timelock.clone()));

    // The timelock can now change its own configuration
    let delay_args: Vec<Val> = vec![&e, 42u32.into_val(&e), proposer.into_val(&e)];
    let delay = operation(&e, &timelock, Symbol::new(&e, "update_delay"), &delay_args);
    let delay_id = schedule(&delay);
    e.ledger().with_mut(|li| li.sequence_number += 10);

    client.set_auths(&approve(&delay, 3)).update_delay(&42, &proposer);
    assert_eq!(client.get_operation_state(&delay_id), OperationState::Done);
    assert_eq!(client.get_min_delay(), 42);
}
