extern crate std;

use soroban_sdk::{
    auth::{Context, ContractContext},
    contract,
    testutils::{
        Address as _, AuthorizedFunction, AuthorizedInvocation, Events, MockAuth, MockAuthInvoke,
    },
    vec,
    xdr::{ScErrorCode, ScErrorType},
    Address, Bytes, Env, Error, IntoVal, Map, String, Symbol, Val, Vec,
};
use stellar_accounts::{
    policies::recipient_guard::{Recipient, RecipientGuardAccountParams},
    smart_account::{ContextRule, ContextRuleType, Signer},
};

use crate::contract::{RecipientGuardPolicyContract, RecipientGuardPolicyContractClient};

#[contract]
struct MockToken;

const RULE_ID: u32 = 1;

struct Fixture {
    e: Env,
    policy: Address,
    client: RecipientGuardPolicyContractClient<'static>,
    account: Address,
    token: Address,
    rule: ContextRule,
    shop: Address,
    mallory: Address,
}

impl Fixture {
    fn new() -> Self {
        let e = Env::default();
        e.mock_all_auths();
        let policy = e.register(RecipientGuardPolicyContract, ());
        let client = RecipientGuardPolicyContractClient::new(&e, &policy);
        let account = Address::generate(&e);
        let token = e.register(MockToken, ());
        let rule = ContextRule {
            id: RULE_ID,
            context_type: ContextRuleType::CallContract(token.clone()),
            name: String::from_str(&e, "agent"),
            signers: vec![
                &e,
                Signer::External(Address::generate(&e), Bytes::from_array(&e, &[2; 32])),
            ],
            signer_ids: vec![&e, 0],
            policies: vec![&e, policy.clone()],
            policy_ids: vec![&e, 0],
            valid_until: None,
        };
        Fixture {
            shop: Address::generate(&e),
            mallory: Address::generate(&e),
            e,
            policy,
            client,
            account,
            token,
            rule,
        }
    }

    /// Installed with the allowlist `[shop]`.
    fn installed() -> Self {
        let f = Self::new();
        f.client.install(&f.params(), &f.rule, &f.account);
        f
    }

    fn shop(&self) -> Recipient {
        Recipient { address: self.shop.clone(), id: None }
    }

    fn params(&self) -> RecipientGuardAccountParams {
        RecipientGuardAccountParams { recipients: vec![&self.e, self.shop()] }
    }

    fn transfer(&self, to: &Address, amount: i128) -> Context {
        Context::Contract(ContractContext {
            contract: self.token.clone(),
            fn_name: Symbol::new(&self.e, "transfer"),
            args: (self.account.clone(), to.clone(), amount).into_val(&self.e),
        })
    }

    /// Mocks `signer` authorizing exactly `fn_name(args)` on the policy.
    fn mock_auth(&self, signer: &Address, fn_name: &str, args: Vec<Val>) {
        self.e.mock_auths(&[MockAuth {
            address: signer,
            invoke: &MockAuthInvoke { contract: &self.policy, fn_name, args, sub_invokes: &[] },
        }]);
    }

    fn invocation(&self, fn_name: &str, args: Vec<Val>) -> AuthorizedInvocation {
        AuthorizedInvocation {
            function: AuthorizedFunction::Contract((
                self.policy.clone(),
                Symbol::new(&self.e, fn_name),
                args,
            )),
            sub_invocations: std::vec![],
        }
    }
}

fn contract_error(code: u32) -> Error {
    Error::from_contract_error(code)
}

/// The error a `try_*` client call returns when a host error, such as a
/// missing authorization, fails it.
fn host_error() -> Error {
    Error::from_type_and_code(ScErrorType::Context, ScErrorCode::InvalidAction)
}

#[test]
fn account_gated_functions_require_account_auth() {
    let f = Fixture::new();
    let params = f.params();
    let recipient = Recipient { address: f.mallory.clone(), id: Some(7) };

    f.client.install(&params, &f.rule, &f.account);
    assert_eq!(
        f.e.auths(),
        std::vec![(
            f.account.clone(),
            f.invocation(
                "install",
                (params.clone(), f.rule.clone(), f.account.clone()).into_val(&f.e)
            )
        )]
    );

    f.client.add_recipient(&recipient, &RULE_ID, &f.account);
    assert_eq!(
        f.e.auths(),
        std::vec![(
            f.account.clone(),
            f.invocation(
                "add_recipient",
                (recipient.clone(), RULE_ID, f.account.clone()).into_val(&f.e)
            )
        )]
    );

    f.client.remove_recipient(&recipient, &RULE_ID, &f.account);
    assert_eq!(
        f.e.auths(),
        std::vec![(
            f.account.clone(),
            f.invocation(
                "remove_recipient",
                (recipient.clone(), RULE_ID, f.account.clone()).into_val(&f.e)
            )
        )]
    );

    let context = f.transfer(&f.shop, 10);
    f.client.enforce(&context, &f.rule.signers, &f.rule, &f.account);
    assert_eq!(
        f.e.auths(),
        std::vec![(
            f.account.clone(),
            f.invocation(
                "enforce",
                (context.clone(), f.rule.signers.clone(), f.rule.clone(), f.account.clone())
                    .into_val(&f.e)
            )
        )]
    );

    f.client.uninstall(&f.rule, &f.account);
    assert_eq!(
        f.e.auths(),
        std::vec![(
            f.account.clone(),
            f.invocation("uninstall", (f.rule.clone(), f.account.clone()).into_val(&f.e))
        )]
    );
}

#[test]
fn account_gated_functions_reject_other_signer() {
    let f = Fixture::installed();
    let params = f.params();
    let recipient = Recipient { address: f.mallory.clone(), id: None };
    let mut second_rule = f.rule.clone();
    second_rule.id = 2;

    let args: Vec<Val> = (params.clone(), second_rule.clone(), f.account.clone()).into_val(&f.e);
    f.mock_auth(&f.mallory, "install", args);
    assert_eq!(f.client.try_install(&params, &second_rule, &f.account), Err(Ok(host_error())));

    let args: Vec<Val> = (recipient.clone(), RULE_ID, f.account.clone()).into_val(&f.e);
    f.mock_auth(&f.mallory, "add_recipient", args);
    assert_eq!(f.client.try_add_recipient(&recipient, &RULE_ID, &f.account), Err(Ok(host_error())));

    let args: Vec<Val> = (f.shop(), RULE_ID, f.account.clone()).into_val(&f.e);
    f.mock_auth(&f.mallory, "remove_recipient", args);
    assert_eq!(
        f.client.try_remove_recipient(&f.shop(), &RULE_ID, &f.account),
        Err(Ok(host_error()))
    );

    f.mock_auth(&f.mallory, "uninstall", (f.rule.clone(), f.account.clone()).into_val(&f.e));
    assert_eq!(f.client.try_uninstall(&f.rule, &f.account), Err(Ok(host_error())));
    assert!(f.e.events().all().events().is_empty());

    assert_eq!(f.client.get_recipients(&RULE_ID, &f.account), vec![&f.e, f.shop()]);
}

#[test]
fn enforce_without_account_auth_fails() {
    let f = Fixture::installed();
    f.e.set_auths(&[]);
    assert_eq!(
        f.client.try_enforce(&f.transfer(&f.shop, 10), &f.rule.signers, &f.rule, &f.account),
        Err(Ok(host_error()))
    );
    assert!(f.e.events().all().events().is_empty());
}

#[test]
fn malformed_start_list_entry_fails() {
    let f = Fixture::new();
    let recipients: Vec<Val> = vec![&f.e, f.shop().into_val(&f.e), 1_u32.into_val(&f.e)];
    let params: Map<Symbol, Val> =
        Map::from_array(&f.e, [(Symbol::new(&f.e, "recipients"), recipients.into_val(&f.e))]);
    let args: Vec<Val> =
        vec![&f.e, params.into_val(&f.e), f.rule.into_val(&f.e), f.account.into_val(&f.e)];
    assert_eq!(
        f.e.try_invoke_contract::<(), Error>(&f.policy, &Symbol::new(&f.e, "install"), args),
        Err(Ok(contract_error(3244))) // RecipientGuardError::NotAllowed
    );
    assert_eq!(
        f.client.try_get_recipients(&RULE_ID, &f.account),
        Err(Ok(contract_error(3240))) // RecipientGuardError::NotInstalled
    );
}

#[test]
fn failed_call_emits_no_events() {
    let f = Fixture::installed();
    assert_eq!(
        f.client.try_add_recipient(&f.shop(), &RULE_ID, &f.account),
        Err(Ok(contract_error(3247))) // RecipientGuardError::RecipientAlreadyListed
    );
    assert_eq!(
        f.client.try_enforce(&f.transfer(&f.mallory, 10), &f.rule.signers, &f.rule, &f.account),
        Err(Ok(contract_error(3246))) // RecipientGuardError::RecipientNotAllowed
    );
    assert!(f.e.events().all().events().is_empty());
}

#[test]
fn allowlist_view_follows_changes() {
    let f = Fixture::installed();
    let other = Recipient { address: f.mallory.clone(), id: Some(1) };

    f.client.add_recipient(&other, &RULE_ID, &f.account);
    assert_eq!(f.client.get_recipients(&RULE_ID, &f.account), vec![&f.e, f.shop(), other.clone()]);

    f.client.remove_recipient(&f.shop(), &RULE_ID, &f.account);
    assert_eq!(f.client.get_recipients(&RULE_ID, &f.account), vec![&f.e, other]);
    assert_eq!(
        f.client.try_enforce(&f.transfer(&f.shop, 10), &f.rule.signers, &f.rule, &f.account),
        Err(Ok(contract_error(3246))) // RecipientGuardError::RecipientNotAllowed
    );
}
