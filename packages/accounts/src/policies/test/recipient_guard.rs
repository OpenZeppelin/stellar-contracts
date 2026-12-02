extern crate std;

use soroban_sdk::{
    auth::{
        Context, ContractContext, ContractExecutable, CreateContractHostFnContext,
        CreateContractWithConstructorHostFnContext,
    },
    contract, contractimpl, map, symbol_short,
    testutils::{
        storage::{Instance as _, Persistent as _},
        Address as _, Events, Ledger, MuxedAddress as _,
    },
    vec,
    xdr::ContractEvent,
    Address, Bytes, BytesN, Env, Event, IntoVal, MuxedAddress, String, Symbol, Val, Vec,
};
use stellar_test_utils::{assert_events_and_return_within, LIBRARY_HEADROOM_PERCENT};

use crate::{
    policies::{
        recipient_guard::*,
        spending_limit::{self, SpendingLimitAccountParams, SpendingLimitError},
        EnforcedContext, Policy,
    },
    smart_account::{get_context_rule, ContextRule, ContextRuleType, Signer},
    testutils::PolicyTestHarness,
};

#[contract]
struct MockContract;

const RULE_ID: u32 = 1;
const AMOUNT: i128 = 100;
const SIGNER_SEEDS: [[u8; 32]; 2] = [[1; 32], [2; 32]];
const SPENDING_PARAMS: SpendingLimitAccountParams =
    SpendingLimitAccountParams { spending_limit: 10, period_ledgers: 100 };

#[contract]
struct RecipientGuardPolicy;

#[contractimpl]
impl Policy for RecipientGuardPolicy {
    type AccountParams = RecipientGuardAccountParams;

    fn install(e: &Env, params: Self::AccountParams, rule: ContextRule, account: Address) {
        install(e, &params, &rule, &account);
    }

    fn enforce(
        e: &Env,
        context: Context,
        signers: Vec<Signer>,
        rule: ContextRule,
        account: Address,
    ) {
        enforce(e, &context, &signers, &rule, &account);
    }

    fn uninstall(e: &Env, rule: ContextRule, account: Address) {
        uninstall(e, &rule, &account);
    }
}

#[contract]
struct SpendingLimitPolicy;

#[contractimpl]
impl Policy for SpendingLimitPolicy {
    type AccountParams = SpendingLimitAccountParams;

    fn install(e: &Env, params: Self::AccountParams, rule: ContextRule, account: Address) {
        spending_limit::install(e, &params, &rule, &account);
    }

    fn enforce(
        e: &Env,
        context: Context,
        signers: Vec<Signer>,
        rule: ContextRule,
        account: Address,
    ) {
        spending_limit::enforce(e, &context, &signers, &rule, &account);
    }

    fn uninstall(e: &Env, rule: ContextRule, account: Address) {
        spending_limit::uninstall(e, &rule, &account);
    }
}

/// Installation parameters for the allowlist `[recipient]`.
fn allowlist(e: &Env, recipient: &Address) -> Val {
    RecipientGuardAccountParams { recipients: vec![e, plain(recipient)] }.into_val(e)
}

fn transfer_context(
    e: &Env,
    token: &Address,
    sender: &Address,
    recipient: &Address,
    amount: i128,
) -> Context {
    Context::Contract(ContractContext {
        contract: token.clone(),
        fn_name: symbol_short!("transfer"),
        args: vec![e, sender.into_val(e), recipient.into_val(e), amount.into_val(e)],
    })
}

/// A test account whose rule on `token` has only recipient-guard, with the
/// allowlist `[recipient]`.
fn guarded_account(
    e: &Env,
    guard: &Address,
    token: &Address,
    recipient: &Address,
) -> PolicyTestHarness {
    PolicyTestHarness::new(e, &ContextRuleType::CallContract(token.clone()), &SIGNER_SEEDS, |_| {
        map![e, (guard.clone(), allowlist(e, recipient))]
    })
}

struct Fixture {
    e: Env,
    policy: Address,
    account: Address,
    token: Address,
    rule: ContextRule,
    x: Address,
    y: Address,
}

/// A G-address. The test utilities can multiplex only account addresses.
fn account_address(e: &Env) -> Address {
    MuxedAddress::generate(e).address()
}

fn val<T: IntoVal<Env, Val>>(e: &Env, value: T) -> Val {
    value.into_val(e)
}

fn plain(address: &Address) -> Recipient {
    Recipient { address: address.clone(), id: None }
}

fn muxed(address: &Address, id: u64) -> Recipient {
    Recipient { address: address.clone(), id: Some(id) }
}

fn agent_rule(e: &Env, id: u32, context_type: ContextRuleType, policy: &Address) -> ContextRule {
    ContextRule {
        id,
        context_type,
        name: String::from_str(e, "agent"),
        signers: vec![e, Signer::External(Address::generate(e), Bytes::from_array(e, &[7; 32]))],
        signer_ids: vec![e, 0],
        policies: vec![e, policy.clone()],
        policy_ids: vec![e, 0],
        valid_until: None,
    }
}

impl Fixture {
    fn new() -> Self {
        let e = Env::default();
        e.mock_all_auths();
        let policy = e.register(MockContract, ());
        let account = Address::generate(&e);
        let token = Address::generate(&e);
        let rule = agent_rule(&e, RULE_ID, ContextRuleType::CallContract(token.clone()), &policy);
        let x = account_address(&e);
        let y = account_address(&e);
        Fixture { e, policy, account, token, rule, x, y }
    }

    /// Installed with the allowlist `[x]`.
    fn installed() -> Self {
        let f = Self::new();
        f.install(&vec![&f.e, plain(&f.x)]);
        f
    }

    fn list(&self, recipients: &[Recipient]) -> Vec<Recipient> {
        Vec::from_slice(&self.e, recipients)
    }

    /// `n` distinct non-muxed recipients.
    fn many(&self, n: u32) -> Vec<Recipient> {
        Vec::from_iter(&self.e, (0..n).map(|_| plain(&Address::generate(&self.e))))
    }

    fn rule_with(&self, id: u32, context_type: ContextRuleType) -> ContextRule {
        agent_rule(&self.e, id, context_type, &self.policy)
    }

    fn install(&self, recipients: &Vec<Recipient>) {
        self.install_on(&self.rule, recipients);
    }

    fn install_on(&self, rule: &ContextRule, recipients: &Vec<Recipient>) {
        self.install_for(rule, &self.account, recipients);
    }

    fn install_for(&self, rule: &ContextRule, account: &Address, recipients: &Vec<Recipient>) {
        let params = RecipientGuardAccountParams { recipients: recipients.clone() };
        self.e.as_contract(&self.policy, || install(&self.e, &params, rule, account));
    }

    fn uninstall(&self) {
        self.e.as_contract(&self.policy, || uninstall(&self.e, &self.rule, &self.account));
    }

    fn add(&self, recipient: &Recipient) {
        self.e.as_contract(&self.policy, || {
            add_recipient(&self.e, recipient, RULE_ID, &self.account)
        });
    }

    fn remove(&self, recipient: &Recipient) {
        self.e.as_contract(&self.policy, || {
            remove_recipient(&self.e, recipient, RULE_ID, &self.account)
        });
    }

    fn recipients(&self) -> Vec<Recipient> {
        self.recipients_of(RULE_ID, &self.account)
    }

    fn recipients_of(&self, context_rule_id: u32, account: &Address) -> Vec<Recipient> {
        self.e.as_contract(&self.policy, || get_recipients(&self.e, context_rule_id, account))
    }

    fn call(&self, contract: &Address, fn_name: &str, args: Vec<Val>) -> Context {
        Context::Contract(ContractContext {
            contract: contract.clone(),
            fn_name: Symbol::new(&self.e, fn_name),
            args,
        })
    }

    /// `transfer(account, to, amount)` on the rule's token.
    fn transfer(&self, to: Val, amount: i128) -> Context {
        self.call(
            &self.token,
            "transfer",
            vec![&self.e, val(&self.e, &self.account), to, val(&self.e, amount)],
        )
    }

    fn to_plain(&self, address: &Address) -> Val {
        val(&self.e, address)
    }

    fn to_muxed(&self, address: &Address, id: u64) -> Val {
        val(&self.e, MuxedAddress::new(address.clone(), id))
    }

    fn enforce(&self, context: &Context) {
        self.enforce_full(context, &self.rule.signers, &self.rule, &self.account);
    }

    fn enforce_full(
        &self,
        context: &Context,
        signers: &Vec<Signer>,
        rule: &ContextRule,
        account: &Address,
    ) {
        self.e.as_contract(&self.policy, || enforce(&self.e, context, signers, rule, account));
    }

    fn pay(&self, to: Val, amount: i128) {
        self.enforce(&self.transfer(to, amount));
    }

    fn key(&self) -> RecipientGuardStorageKey {
        RecipientGuardStorageKey::AccountContext(self.account.clone(), RULE_ID)
    }

    fn ttl(&self) -> u32 {
        self.e.as_contract(&self.policy, || self.e.storage().persistent().get_ttl(&self.key()))
    }

    fn assert_events(&self, expected: &[ContractEvent]) {
        let all = self.e.events().all();
        let events = all.events();
        assert_eq!(events.len(), expected.len());
        for (event, expected) in events.iter().zip(expected) {
            assert_eq!(event, expected);
        }
    }

    fn enforced(&self, recipient: &Recipient, amount: i128) -> ContractEvent {
        RecipientGuardEnforced {
            smart_account: self.account.clone(),
            context_rule_id: RULE_ID,
            context: EnforcedContext::CallContract(
                self.token.clone(),
                Symbol::new(&self.e, "transfer"),
            ),
            recipient: recipient.clone(),
            amount,
        }
        .to_xdr(&self.e, &self.policy)
    }
}

// ################## INSTALL ##################

#[test]
fn install_works() {
    let f = Fixture::new();
    let recipients = f.list(&[plain(&f.x), muxed(&f.y, 7)]);
    f.install(&recipients);
    f.assert_events(&[RecipientGuardInstalled {
        smart_account: f.account.clone(),
        context_rule_id: RULE_ID,
        recipients: recipients.clone(),
    }
    .to_xdr(&f.e, &f.policy)]);
    assert_eq!(f.recipients(), recipients);
}

#[test]
fn install_empty_list_works() {
    let f = Fixture::new();
    f.install(&Vec::new(&f.e));
    assert_eq!(f.recipients().len(), 0);
}

#[test]
fn install_max_recipients_works() {
    let f = Fixture::new();
    f.install(&f.many(MAX_RECIPIENTS));
    assert_eq!(f.recipients().len(), MAX_RECIPIENTS);
}

#[test]
fn install_plain_and_muxed_entries_of_one_address_works() {
    let f = Fixture::new();
    f.install(&f.list(&[plain(&f.x), muxed(&f.x, 1), muxed(&f.x, 2)]));
    assert_eq!(f.recipients().len(), 3);
}

#[test]
#[should_panic(expected = "Error(Contract, #3249)")] // RecipientGuardError::TooManyRecipients
fn install_too_many_recipients_panics() {
    let f = Fixture::new();
    f.install(&f.many(MAX_RECIPIENTS + 1));
}

#[test]
#[should_panic(expected = "Error(Contract, #3247)")] // RecipientGuardError::RecipientAlreadyListed
fn install_duplicate_recipient_panics() {
    let f = Fixture::new();
    f.install(&f.list(&[plain(&f.x), plain(&f.y), plain(&f.x)]));
}

#[test]
#[should_panic(expected = "Error(Contract, #3249)")] // RecipientGuardError::TooManyRecipients
fn install_length_checked_before_duplicates() {
    let f = Fixture::new();
    let mut recipients = f.many(MAX_RECIPIENTS);
    recipients.push_back(recipients.get_unchecked(0));
    f.install(&recipients);
}

#[test]
#[should_panic(expected = "Error(Contract, #3241)")] // RecipientGuardError::AlreadyInstalled
fn install_already_installed_panics() {
    let f = Fixture::installed();
    f.install(&f.list(&[plain(&f.y)]));
}

#[test]
#[should_panic(expected = "Error(Contract, #3241)")] // RecipientGuardError::AlreadyInstalled
fn install_already_installed_checked_before_length() {
    let f = Fixture::installed();
    f.install(&f.many(MAX_RECIPIENTS + 1));
}

#[test]
#[should_panic(expected = "Error(Contract, #3242)")] // RecipientGuardError::OnlyCallContractAllowed
fn install_default_rule_panics() {
    let f = Fixture::new();
    f.install_on(&f.rule_with(RULE_ID, ContextRuleType::Default), &f.list(&[plain(&f.x)]));
}

#[test]
#[should_panic(expected = "Error(Contract, #3242)")] // RecipientGuardError::OnlyCallContractAllowed
fn install_create_contract_rule_panics() {
    let f = Fixture::new();
    let rule =
        f.rule_with(RULE_ID, ContextRuleType::CreateContract(BytesN::from_array(&f.e, &[1; 32])));
    f.install_on(&rule, &f.list(&[plain(&f.x)]));
}

#[test]
#[should_panic(expected = "Error(Contract, #3242)")] // RecipientGuardError::OnlyCallContractAllowed
fn install_create_contract_external_ref_rule_panics() {
    let f = Fixture::new();
    let rule = f.rule_with(
        RULE_ID,
        ContextRuleType::CreateContractExternalRef(
            Address::generate(&f.e),
            String::from_str(&f.e, "tag"),
        ),
    );
    f.install_on(&rule, &f.list(&[plain(&f.x)]));
}

#[test]
#[should_panic(expected = "Error(Contract, #3243)")] // RecipientGuardError::InvalidRuleTarget
fn install_rule_on_smart_account_panics() {
    let f = Fixture::new();
    let rule = f.rule_with(RULE_ID, ContextRuleType::CallContract(f.account.clone()));
    f.install_on(&rule, &f.list(&[plain(&f.x)]));
}

#[test]
#[should_panic(expected = "Error(Contract, #3243)")] // RecipientGuardError::InvalidRuleTarget
fn install_rule_on_policy_panics() {
    let f = Fixture::new();
    let rule = f.rule_with(RULE_ID, ContextRuleType::CallContract(f.policy.clone()));
    f.install_on(&rule, &f.list(&[plain(&f.x)]));
}

#[test]
#[should_panic(expected = "Error(Contract, #3243)")] // RecipientGuardError::InvalidRuleTarget
fn install_rule_target_checked_before_already_installed() {
    let f = Fixture::installed();
    let rule = f.rule_with(RULE_ID, ContextRuleType::CallContract(f.account.clone()));
    f.install_on(&rule, &f.list(&[plain(&f.x)]));
}

// ################## ENFORCE ##################

#[test]
fn enforce_listed_recipient_works() {
    let f = Fixture::installed();
    f.pay(f.to_plain(&f.x), AMOUNT);
    f.assert_events(&[f.enforced(&plain(&f.x), AMOUNT)]);
}

#[test]
fn enforce_every_listed_recipient_works() {
    let f = Fixture::new();
    f.install(&f.list(&[plain(&f.x), plain(&f.y)]));
    f.pay(f.to_plain(&f.x), AMOUNT);
    f.pay(f.to_plain(&f.y), AMOUNT);
}

#[test]
#[should_panic(expected = "Error(Contract, #3246)")] // RecipientGuardError::RecipientNotAllowed
fn enforce_unlisted_recipient_panics() {
    let f = Fixture::installed();
    f.pay(f.to_plain(&f.y), AMOUNT);
}

#[test]
#[should_panic(expected = "Error(Contract, #3246)")] // RecipientGuardError::RecipientNotAllowed
fn enforce_empty_list_panics() {
    let f = Fixture::new();
    f.install(&Vec::new(&f.e));
    f.pay(f.to_plain(&f.x), AMOUNT);
}

#[test]
fn enforce_muxed_entry_matches_its_id() {
    let f = Fixture::new();
    f.install(&f.list(&[muxed(&f.x, 7)]));
    f.pay(f.to_muxed(&f.x, 7), AMOUNT);
    f.assert_events(&[f.enforced(&muxed(&f.x, 7), AMOUNT)]);
}

#[test]
#[should_panic(expected = "Error(Contract, #3246)")] // RecipientGuardError::RecipientNotAllowed
fn enforce_muxed_entry_rejects_other_id() {
    let f = Fixture::new();
    f.install(&f.list(&[muxed(&f.x, 7)]));
    f.pay(f.to_muxed(&f.x, 8), AMOUNT);
}

#[test]
#[should_panic(expected = "Error(Contract, #3246)")] // RecipientGuardError::RecipientNotAllowed
fn enforce_muxed_entry_rejects_plain_to() {
    let f = Fixture::new();
    f.install(&f.list(&[muxed(&f.x, 7)]));
    f.pay(f.to_plain(&f.x), AMOUNT);
}

#[test]
#[should_panic(expected = "Error(Contract, #3246)")] // RecipientGuardError::RecipientNotAllowed
fn enforce_plain_entry_rejects_muxed_to() {
    let f = Fixture::installed();
    f.pay(f.to_muxed(&f.x, 7), AMOUNT);
}

#[test]
fn enforce_amount_one_works() {
    let f = Fixture::installed();
    f.pay(f.to_plain(&f.x), 1);
}

#[test]
fn enforce_max_amount_works() {
    let f = Fixture::installed();
    f.pay(f.to_plain(&f.x), i128::MAX);
}

#[test]
#[should_panic(expected = "Error(Contract, #3245)")] // RecipientGuardError::InvalidAmount
fn enforce_zero_amount_panics() {
    let f = Fixture::installed();
    f.pay(f.to_plain(&f.x), 0);
}

#[test]
#[should_panic(expected = "Error(Contract, #3245)")] // RecipientGuardError::InvalidAmount
fn enforce_negative_amount_panics() {
    let f = Fixture::installed();
    f.pay(f.to_plain(&f.x), -1);
}

#[test]
#[should_panic(expected = "Error(Contract, #3245)")] // RecipientGuardError::InvalidAmount
fn enforce_min_amount_panics() {
    let f = Fixture::installed();
    f.pay(f.to_plain(&f.x), i128::MIN);
}

#[test]
#[should_panic(expected = "Error(Contract, #3244)")] // RecipientGuardError::NotAllowed
fn enforce_approve_panics() {
    let f = Fixture::installed();
    let args = vec![&f.e, val(&f.e, &f.account), f.to_plain(&f.x), val(&f.e, AMOUNT)];
    f.enforce(&f.call(&f.token, "approve", args));
}

#[test]
#[should_panic(expected = "Error(Contract, #3244)")] // RecipientGuardError::NotAllowed
fn enforce_transfer_from_panics() {
    let f = Fixture::installed();
    let args =
        vec![&f.e, val(&f.e, &f.x), val(&f.e, &f.account), f.to_plain(&f.x), val(&f.e, AMOUNT)];
    f.enforce(&f.call(&f.token, "transfer_from", args));
}

#[test]
#[should_panic(expected = "Error(Contract, #3244)")] // RecipientGuardError::NotAllowed
fn enforce_other_token_panics() {
    let f = Fixture::installed();
    let args = vec![&f.e, val(&f.e, &f.account), f.to_plain(&f.x), val(&f.e, AMOUNT)];
    f.enforce(&f.call(&Address::generate(&f.e), "transfer", args));
}

#[test]
#[should_panic(expected = "Error(Contract, #3244)")] // RecipientGuardError::NotAllowed
fn enforce_create_contract_context_panics() {
    let f = Fixture::installed();
    f.enforce(&Context::CreateContractHostFn(CreateContractHostFnContext {
        executable: ContractExecutable::Wasm(BytesN::from_array(&f.e, &[1; 32])),
        salt: BytesN::from_array(&f.e, &[2; 32]),
    }));
}

#[test]
#[should_panic(expected = "Error(Contract, #3244)")] // RecipientGuardError::NotAllowed
fn enforce_create_contract_with_constructor_context_panics() {
    let f = Fixture::installed();
    f.enforce(&Context::CreateContractWithCtorHostFn(CreateContractWithConstructorHostFnContext {
        executable: ContractExecutable::Wasm(BytesN::from_array(&f.e, &[1; 32])),
        salt: BytesN::from_array(&f.e, &[2; 32]),
        constructor_args: Vec::new(&f.e),
    }));
}

#[test]
#[should_panic(expected = "Error(Contract, #3244)")] // RecipientGuardError::NotAllowed
fn enforce_on_default_rule_panics() {
    let f = Fixture::installed();
    let rule = f.rule_with(RULE_ID, ContextRuleType::Default);
    f.enforce_full(&f.transfer(f.to_plain(&f.x), AMOUNT), &rule.signers, &rule, &f.account);
}

#[test]
fn enforce_no_signers_fails() {
    let e = Env::default();
    let guard = e.register(RecipientGuardPolicy, ());
    let token = Address::generate(&e);
    let x = account_address(&e);
    let harness = guarded_account(&e, &guard, &token, &x);
    let transfer = transfer_context(&e, &token, harness.account(), &x, AMOUNT);

    assert_eq!(
        harness.try_check_auth(transfer.clone(), &[]),
        Err(RecipientGuardError::NotAllowed.into())
    );
    assert_eq!(harness.try_check_auth(transfer, &[0]), Ok(()));
}

#[test]
fn enforce_two_signers_works() {
    let e = Env::default();
    let guard = e.register(RecipientGuardPolicy, ());
    let token = Address::generate(&e);
    let x = account_address(&e);
    let harness = guarded_account(&e, &guard, &token, &x);
    let transfer = transfer_context(&e, &token, harness.account(), &x, AMOUNT);

    assert_eq!(harness.try_check_auth(transfer, &[0, 1]), Ok(()));
}

#[test]
fn enforce_composes_with_spending_limit() {
    let e = Env::default();
    e.ledger().set_sequence_number(100);
    // Rule creation takes policy addresses in map key order. Register the
    // spending policy at the lower address so it writes before the guard
    // rejects.
    let mut policy_addresses = [Address::generate(&e), Address::generate(&e)];
    policy_addresses.sort();
    let [spending, guard] = policy_addresses;
    e.register_at(&spending, SpendingLimitPolicy, ());
    e.register_at(&guard, RecipientGuardPolicy, ());

    let token = Address::generate(&e);
    let x = account_address(&e);
    let y = account_address(&e);
    let harness = PolicyTestHarness::new(
        &e,
        &ContextRuleType::CallContract(token.clone()),
        &SIGNER_SEEDS,
        |_| {
            map![
                &e,
                (spending.clone(), SPENDING_PARAMS.into_val(&e)),
                (guard.clone(), allowlist(&e, &x)),
            ]
        },
    );
    let rule = e.as_contract(harness.account(), || get_context_rule(&e, harness.context_rule_id()));
    assert_eq!(rule.policies, vec![&e, spending, guard]);
    let pay = |to: &Address, amount| {
        harness.try_check_auth(transfer_context(&e, &token, harness.account(), to, amount), &[0])
    };

    assert_eq!(pay(&x, 6), Ok(()));
    assert_eq!(pay(&x, 5), Err(SpendingLimitError::SpendingLimitExceeded.into()));
    // spending_limit records 4 before the guard rejects; the failed check
    // rolls that back, so 4 more to x still fits the limit of 10.
    assert_eq!(pay(&y, 4), Err(RecipientGuardError::RecipientNotAllowed.into()));
    assert_eq!(pay(&x, 4), Ok(()));
    assert_eq!(pay(&x, 1), Err(SpendingLimitError::SpendingLimitExceeded.into()));
}

#[test]
#[should_panic(expected = "Error(Contract, #3244)")] // RecipientGuardError::NotAllowed
fn enforce_other_from_panics() {
    let f = Fixture::installed();
    let args = vec![&f.e, val(&f.e, &f.y), f.to_plain(&f.x), val(&f.e, AMOUNT)];
    f.enforce(&f.call(&f.token, "transfer", args));
}

#[test]
#[should_panic(expected = "Error(Contract, #3244)")] // RecipientGuardError::NotAllowed
fn enforce_muxed_from_panics() {
    let f = Fixture::new();
    let account = account_address(&f.e);
    f.install_for(&f.rule, &account, &f.list(&[plain(&f.x)]));
    let from = MuxedAddress::new(account.clone(), 1);
    let args = vec![&f.e, val(&f.e, from), f.to_plain(&f.x), val(&f.e, AMOUNT)];
    f.enforce_full(&f.call(&f.token, "transfer", args), &f.rule.signers, &f.rule, &account);
}

#[test]
#[should_panic(expected = "Error(Contract, #3244)")] // RecipientGuardError::NotAllowed
fn enforce_two_args_panics() {
    let f = Fixture::installed();
    let args = vec![&f.e, val(&f.e, &f.account), f.to_plain(&f.x)];
    f.enforce(&f.call(&f.token, "transfer", args));
}

#[test]
#[should_panic(expected = "Error(Contract, #3244)")] // RecipientGuardError::NotAllowed
fn enforce_four_args_panics() {
    let f = Fixture::installed();
    let args =
        vec![&f.e, val(&f.e, &f.account), f.to_plain(&f.x), val(&f.e, AMOUNT), val(&f.e, 1_u32)];
    f.enforce(&f.call(&f.token, "transfer", args));
}

#[test]
#[should_panic(expected = "Error(Contract, #3244)")] // RecipientGuardError::NotAllowed
fn enforce_from_not_address_panics() {
    let f = Fixture::installed();
    let args = vec![&f.e, val(&f.e, 1_u32), f.to_plain(&f.x), val(&f.e, AMOUNT)];
    f.enforce(&f.call(&f.token, "transfer", args));
}

#[test]
#[should_panic(expected = "Error(Contract, #3244)")] // RecipientGuardError::NotAllowed
fn enforce_amount_not_i128_panics() {
    let f = Fixture::installed();
    let args = vec![&f.e, val(&f.e, &f.account), f.to_plain(&f.x), val(&f.e, 100_u64)];
    f.enforce(&f.call(&f.token, "transfer", args));
}

#[test]
#[should_panic(expected = "Error(Contract, #3244)")] // RecipientGuardError::NotAllowed
fn enforce_to_not_address_panics() {
    let f = Fixture::installed();
    f.pay(val(&f.e, Symbol::new(&f.e, "x")), AMOUNT);
}

#[test]
#[should_panic(expected = "Error(Contract, #3240)")] // RecipientGuardError::NotInstalled
fn enforce_not_installed_panics() {
    let f = Fixture::new();
    f.pay(f.to_plain(&f.x), AMOUNT);
}

#[test]
#[should_panic(expected = "Error(Contract, #3240)")] // RecipientGuardError::NotInstalled
fn enforce_other_rule_panics() {
    let f = Fixture::installed();
    let rule = f.rule_with(RULE_ID + 1, ContextRuleType::CallContract(f.token.clone()));
    f.enforce_full(&f.transfer(f.to_plain(&f.x), AMOUNT), &rule.signers, &rule, &f.account);
}

#[test]
#[should_panic(expected = "Error(Contract, #3246)")] // RecipientGuardError::RecipientNotAllowed
fn enforce_uses_the_list_of_its_own_account() {
    let f = Fixture::installed();
    let other = Address::generate(&f.e);
    f.install_for(&f.rule, &other, &f.list(&[plain(&f.y)]));
    let args = vec![&f.e, val(&f.e, &other), f.to_plain(&f.x), val(&f.e, AMOUNT)];
    f.enforce_full(&f.call(&f.token, "transfer", args), &f.rule.signers, &f.rule, &other);
}

// ################## ENFORCE ORDER ##################

#[test]
fn enforce_signers_checked_before_installation() {
    let e = Env::default();
    let guard = e.register(RecipientGuardPolicy, ());
    let token = Address::generate(&e);
    let x = account_address(&e);
    let harness = guarded_account(&e, &guard, &token, &x);
    // Keep the policy on the rule but drop its entry, as a direct uninstall
    // by the account does.
    let rule = e.as_contract(harness.account(), || get_context_rule(&e, harness.context_rule_id()));
    e.as_contract(harness.account(), || {
        RecipientGuardPolicyClient::new(&e, &guard).uninstall(&rule, harness.account())
    });
    let transfer = transfer_context(&e, &token, harness.account(), &x, AMOUNT);

    assert_eq!(
        harness.try_check_auth(transfer.clone(), &[]),
        Err(RecipientGuardError::NotAllowed.into())
    );
    assert_eq!(
        harness.try_check_auth(transfer, &[0]),
        Err(RecipientGuardError::NotInstalled.into())
    );
}

#[test]
#[should_panic(expected = "Error(Contract, #3240)")] // RecipientGuardError::NotInstalled
fn enforce_installation_checked_before_function() {
    let f = Fixture::new();
    let args = vec![&f.e, val(&f.e, &f.account), f.to_plain(&f.x), val(&f.e, AMOUNT)];
    f.enforce(&f.call(&f.token, "approve", args));
}

#[test]
#[should_panic(expected = "Error(Contract, #3244)")] // RecipientGuardError::NotAllowed
fn enforce_function_checked_before_amount() {
    let f = Fixture::installed();
    let args = vec![&f.e, val(&f.e, &f.account), f.to_plain(&f.x), val(&f.e, 0_i128)];
    f.enforce(&f.call(&f.token, "approve", args));
}

#[test]
#[should_panic(expected = "Error(Contract, #3244)")] // RecipientGuardError::NotAllowed
fn enforce_from_checked_before_amount() {
    let f = Fixture::installed();
    let args = vec![&f.e, val(&f.e, &f.y), f.to_plain(&f.x), val(&f.e, 0_i128)];
    f.enforce(&f.call(&f.token, "transfer", args));
}

#[test]
#[should_panic(expected = "Error(Contract, #3245)")] // RecipientGuardError::InvalidAmount
fn enforce_amount_checked_before_recipient() {
    let f = Fixture::installed();
    f.pay(f.to_plain(&f.y), 0);
}

#[test]
#[should_panic(expected = "Error(Contract, #3245)")] // RecipientGuardError::InvalidAmount
fn enforce_amount_checked_before_to_decoding() {
    let f = Fixture::installed();
    f.pay(val(&f.e, Symbol::new(&f.e, "x")), 0);
}

// ################## MANAGEMENT ##################

#[test]
fn add_recipient_works() {
    let f = Fixture::installed();
    f.add(&plain(&f.y));
    f.assert_events(&[RecipientAdded {
        smart_account: f.account.clone(),
        context_rule_id: RULE_ID,
        recipient: plain(&f.y),
    }
    .to_xdr(&f.e, &f.policy)]);
    assert_eq!(f.recipients(), f.list(&[plain(&f.x), plain(&f.y)]));
    f.pay(f.to_plain(&f.y), AMOUNT);
}

#[test]
fn add_recipient_up_to_max_works() {
    let f = Fixture::new();
    f.install(&f.many(MAX_RECIPIENTS - 1));
    f.add(&plain(&f.x));
    assert_eq!(f.recipients().len(), MAX_RECIPIENTS);
}

#[test]
#[should_panic(expected = "Error(Contract, #3247)")] // RecipientGuardError::RecipientAlreadyListed
fn add_listed_recipient_panics() {
    let f = Fixture::installed();
    f.add(&plain(&f.x));
}

#[test]
#[should_panic(expected = "Error(Contract, #3249)")] // RecipientGuardError::TooManyRecipients
fn add_recipient_when_full_panics() {
    let f = Fixture::new();
    f.install(&f.many(MAX_RECIPIENTS));
    f.add(&plain(&f.x));
}

#[test]
#[should_panic(expected = "Error(Contract, #3247)")] // RecipientGuardError::RecipientAlreadyListed
fn add_listed_checked_before_full() {
    let f = Fixture::new();
    let recipients = f.many(MAX_RECIPIENTS);
    f.install(&recipients);
    f.add(&recipients.get_unchecked(0));
}

#[test]
fn add_after_remove_when_full_works() {
    let f = Fixture::new();
    let recipients = f.many(MAX_RECIPIENTS);
    f.install(&recipients);
    f.remove(&recipients.get_unchecked(0));
    f.add(&plain(&f.x));
    assert_eq!(f.recipients().len(), MAX_RECIPIENTS);
}

#[test]
#[should_panic(expected = "Error(Contract, #3240)")] // RecipientGuardError::NotInstalled
fn add_recipient_not_installed_panics() {
    let f = Fixture::new();
    f.add(&plain(&f.x));
}

#[test]
fn remove_recipient_works() {
    let f = Fixture::new();
    f.install(&f.list(&[plain(&f.x), plain(&f.y)]));
    f.remove(&plain(&f.x));
    f.assert_events(&[RecipientRemoved {
        smart_account: f.account.clone(),
        context_rule_id: RULE_ID,
        recipient: plain(&f.x),
    }
    .to_xdr(&f.e, &f.policy)]);
    assert_eq!(f.recipients(), f.list(&[plain(&f.y)]));
}

#[test]
#[should_panic(expected = "Error(Contract, #3246)")] // RecipientGuardError::RecipientNotAllowed
fn enforce_removed_recipient_panics() {
    let f = Fixture::installed();
    f.remove(&plain(&f.x));
    f.pay(f.to_plain(&f.x), AMOUNT);
}

#[test]
#[should_panic(expected = "Error(Contract, #3248)")] // RecipientGuardError::RecipientNotListed
fn remove_unlisted_recipient_panics() {
    let f = Fixture::installed();
    f.remove(&plain(&f.y));
}

#[test]
#[should_panic(expected = "Error(Contract, #3248)")] // RecipientGuardError::RecipientNotListed
fn remove_recipient_twice_panics() {
    let f = Fixture::installed();
    f.remove(&plain(&f.x));
    f.remove(&plain(&f.x));
}

#[test]
#[should_panic(expected = "Error(Contract, #3248)")] // RecipientGuardError::RecipientNotListed
fn remove_matches_muxed_id_exactly() {
    let f = Fixture::new();
    f.install(&f.list(&[muxed(&f.x, 7)]));
    f.remove(&plain(&f.x));
}

#[test]
#[should_panic(expected = "Error(Contract, #3240)")] // RecipientGuardError::NotInstalled
fn remove_recipient_not_installed_panics() {
    let f = Fixture::new();
    f.remove(&plain(&f.x));
}

#[test]
fn readd_after_remove_works() {
    let f = Fixture::installed();
    f.remove(&plain(&f.x));
    f.add(&plain(&f.x));
    f.pay(f.to_plain(&f.x), AMOUNT);
}

// ################## UNINSTALL ##################

#[test]
fn uninstall_works() {
    let f = Fixture::installed();
    f.uninstall();
    f.assert_events(&[RecipientGuardUninstalled {
        smart_account: f.account.clone(),
        context_rule_id: RULE_ID,
    }
    .to_xdr(&f.e, &f.policy)]);
    f.e.as_contract(&f.policy, || assert!(!f.e.storage().persistent().has(&f.key())));
}

#[test]
#[should_panic(expected = "Error(Contract, #3240)")] // RecipientGuardError::NotInstalled
fn uninstall_not_installed_panics() {
    let f = Fixture::new();
    f.uninstall();
}

#[test]
#[should_panic(expected = "Error(Contract, #3240)")] // RecipientGuardError::NotInstalled
fn uninstall_twice_panics() {
    let f = Fixture::installed();
    f.uninstall();
    f.uninstall();
}

#[test]
#[should_panic(expected = "Error(Contract, #3240)")] // RecipientGuardError::NotInstalled
fn enforce_after_uninstall_panics() {
    let f = Fixture::installed();
    f.uninstall();
    f.pay(f.to_plain(&f.x), AMOUNT);
}

#[test]
fn reinstall_replaces_list() {
    let f = Fixture::installed();
    f.uninstall();
    f.install(&f.list(&[plain(&f.y)]));
    assert_eq!(f.recipients(), f.list(&[plain(&f.y)]));
}

#[test]
fn uninstall_leaves_other_rules_and_accounts_intact() {
    let f = Fixture::installed();
    let other_rule = f.rule_with(RULE_ID + 1, ContextRuleType::CallContract(f.token.clone()));
    let other_account = Address::generate(&f.e);
    f.install_on(&other_rule, &f.list(&[plain(&f.y)]));
    f.install_for(&f.rule, &other_account, &f.list(&[plain(&f.y)]));
    f.uninstall();
    assert_eq!(f.recipients_of(RULE_ID + 1, &f.account), f.list(&[plain(&f.y)]));
    assert_eq!(f.recipients_of(RULE_ID, &other_account), f.list(&[plain(&f.y)]));
}

// ################## QUERY STATE ##################

#[test]
#[should_panic(expected = "Error(Contract, #3240)")] // RecipientGuardError::NotInstalled
fn get_recipients_not_installed_panics() {
    let f = Fixture::new();
    f.recipients();
}

#[test]
fn policy_uses_no_instance_storage() {
    let f = Fixture::installed();
    f.add(&plain(&f.y));
    f.pay(f.to_plain(&f.x), AMOUNT);
    f.remove(&plain(&f.y));
    f.uninstall();
    f.e.as_contract(&f.policy, || assert!(f.e.storage().instance().all().is_empty()));
}

// ################## TTL ##################

#[test]
fn writes_do_not_extend_ttl() {
    let f = Fixture::new();
    f.e.ledger().set_min_persistent_entry_ttl(500);
    f.install(&f.list(&[plain(&f.x)]));
    assert_eq!(f.ttl(), 499);
}

#[test]
fn get_recipients_extends_ttl() {
    let f = Fixture::new();
    f.e.ledger().set_min_persistent_entry_ttl(500);
    f.install(&f.list(&[plain(&f.x)]));
    f.recipients();
    assert_eq!(f.ttl(), RECIPIENT_GUARD_EXTEND_AMOUNT);
}

#[test]
fn enforce_extends_ttl() {
    let f = Fixture::new();
    f.e.ledger().set_min_persistent_entry_ttl(500);
    f.install(&f.list(&[plain(&f.x)]));
    f.pay(f.to_plain(&f.x), AMOUNT);
    assert_eq!(f.ttl(), RECIPIENT_GUARD_EXTEND_AMOUNT);
}

#[test]
fn add_and_remove_extend_ttl() {
    let f = Fixture::new();
    f.e.ledger().set_min_persistent_entry_ttl(500);
    f.install(&f.list(&[plain(&f.x)]));
    f.add(&plain(&f.y));
    assert_eq!(f.ttl(), RECIPIENT_GUARD_EXTEND_AMOUNT);

    f.uninstall();
    f.install(&f.list(&[plain(&f.x)]));
    assert_eq!(f.ttl(), 499);
    f.remove(&plain(&f.x));
    assert_eq!(f.ttl(), RECIPIENT_GUARD_EXTEND_AMOUNT);
}

#[test]
fn ttl_not_extended_above_threshold() {
    let f = Fixture::new();
    f.e.ledger().set_min_persistent_entry_ttl(RECIPIENT_GUARD_TTL_THRESHOLD + 2);
    f.install(&f.list(&[plain(&f.x)]));
    f.recipients();
    assert_eq!(f.ttl(), RECIPIENT_GUARD_TTL_THRESHOLD + 1);
}

// ################## EVENT SIZES ##################

/// `MAX_RECIPIENTS` distinct muxed entries with the largest ID.
fn max_recipients(f: &Fixture) -> Vec<Recipient> {
    Vec::from_iter(&f.e, (0..MAX_RECIPIENTS).map(|_| muxed(&account_address(&f.e), u64::MAX)))
}

#[test]
fn max_recipient_install_event_fits() {
    let f = Fixture::new();
    f.install(&max_recipients(&f));
    assert_eq!(f.e.events().all().events().len(), 1);
    assert_events_and_return_within(&f.e, (), LIBRARY_HEADROOM_PERCENT);
}

#[test]
fn max_recipient_list_return_value_fits() {
    let f = Fixture::new();
    f.install(&max_recipients(&f));
    let recipients = f.recipients();
    assert_eq!(recipients.len(), MAX_RECIPIENTS);
    assert_events_and_return_within(&f.e, recipients, LIBRARY_HEADROOM_PERCENT);
}

#[test]
fn max_recipient_enforced_event_fits() {
    let f = Fixture::new();
    let recipients = max_recipients(&f);
    f.install(&recipients);
    let last = recipients.get_unchecked(MAX_RECIPIENTS - 1);
    f.pay(f.to_muxed(&last.address, u64::MAX), i128::MAX);
    f.assert_events(&[f.enforced(&last, i128::MAX)]);
    assert_events_and_return_within(&f.e, (), LIBRARY_HEADROOM_PERCENT);
}
