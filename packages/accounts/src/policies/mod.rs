//! # Policy Building Blocks
//!
//! This module contains the core `Policy` trait and functions necessary to
//! implement some authorization policies for smart accounts. It provides
//! utility functions for `simple_threshold` (basic M-of-N multisig),
//! `weighted_threshold` (complex weighted voting), `spending_limit` (rolling
//! window spending limits), `social_recovery` (guardian-approved recovery of a
//! lost key), and `recipient_guard` (allowlist of transfer recipients) that can
//! be used to build policy contracts.
use soroban_sdk::{
    auth::{
        Context, ContractContext, ContractExecutable, ContractExecutableRef,
        CreateContractHostFnContext, CreateContractWithConstructorHostFnContext,
    },
    contractclient, contracttype, panic_with_error, Address, BytesN, Env, FromVal, Symbol, Val,
    Vec,
};

use crate::smart_account::{ContextRule, Signer, SmartAccountError};

pub mod recipient_guard;
pub mod simple_threshold;
pub mod social_recovery;
pub mod spending_limit;
#[cfg(test)]
mod test;
pub mod weighted_threshold;

/// Core trait for authorization policies in smart accounts.
///
/// Policies define custom authorization logic that can be attached to context
/// rules. They provide flexible, programmable authorization beyond simple
/// signature verification, enabling complex business logic, spending limits,
/// time-based restrictions, and more.
///
/// # Lifecycle
///
/// Policies follow this lifecycle:
/// 1. **Installation** - Policy is configured and attached to a context rule.
/// 2. **Enforcement** - Policy validates and enforces authorization attempts.
/// 3. **Update (optional)** - The configuration is replaced after installation.
/// 4. **Uninstallation** - Policy is removed and cleaned up.
///
/// # Type Parameters
///
/// * `AccountParams` - Installation parameters specific to the policy type.
///
/// # Sharing
///
/// Policies can be shared across multiple smart accounts or owned by only one,
/// depending on the implementation. Shared policies should handle multi-tenancy
/// appropriately in their storage design.
///
/// # Implementation Guidelines
///
/// - `enforce`: Performs both validation and state changes; must be authorized
///   by the smart account. Should panic if the policy conditions are not met.
/// - `install`/`uninstall`: Handle policy-specific setup and cleanup.
pub trait Policy {
    type AccountParams: FromVal<Env, Val>;

    /// Enforces the policy's authorization logic, performing both validation
    /// and any state changes.
    ///
    /// This method is called during authorization to verify that policy
    /// conditions are met. It should panic if the conditions are not
    /// satisfied. It can modify storage state as part of the authorization
    /// process and must be authorized by the smart account.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `context` - The authorization context being enforced.
    /// * `authenticated_signers` - The subset of the rule's signers whose
    ///   authorization was verified by the smart account for this attempt.
    /// * `context_rule` - The context rule this policy is attached to.
    /// * `smart_account` - The address of the smart account being authorized.
    ///
    /// # Authorization
    ///
    /// This method must be called with proper authorization from the smart
    /// account. Typically this means `smart_account.require_auth()` should
    /// be called before or during the execution of this method.
    ///
    /// # Notes
    ///
    /// No default implementation is provided because enforcement logic is
    /// entirely policy-specific (e.g., threshold checks, spending limits,
    /// time restrictions). See [`simple_threshold`],
    /// [`weighted_threshold`], and [`spending_limit`] for reference
    /// implementations.
    ///
    /// # Security Warning
    ///
    /// A context rule without policies requires every listed signer. Once
    /// a rule has policies, those policies alone determine which signers
    /// are required, and all attached policies must succeed. Check
    /// `authenticated_signers` against the intended signer requirements, or
    /// attach a policy that enforces them. If every policy accepts an empty
    /// signer set and its other conditions are met, the rule authorizes the
    /// call without signatures. [`do_check_auth`] admits such a call only as
    /// the first context of the authorization, the call that required it.
    ///
    /// [`do_check_auth`]: crate::smart_account::do_check_auth
    fn enforce(
        e: &Env,
        context: Context,
        authenticated_signers: Vec<Signer>,
        context_rule: ContextRule,
        smart_account: Address,
    );

    /// Installs the policy for a specific context rule and smart account.
    ///
    /// This method is called when a policy is added to a context rule. It
    /// should initialize any necessary storage, validate installation
    /// parameters, and prepare the policy for enforcement.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `install_params` - Policy-specific installation parameters.
    /// * `context_rule` - The context rule this policy is being attached to.
    /// * `smart_account` - The address of the smart account installing this
    ///   policy.
    ///
    /// # Authorization
    ///
    /// This method must be called with proper authorization from the smart
    /// account, e.g. `smart_account.require_auth()`.
    ///
    /// # Events
    ///
    /// Implementations should emit a policy-specific installed event
    /// containing the installation parameters, smart account address, and
    /// context rule ID. See [`simple_threshold`], [`weighted_threshold`], and
    /// [`spending_limit`] for reference implementations.
    ///
    /// # Notes
    ///
    /// No default implementation is provided because installation logic is
    /// policy-specific (e.g., storing threshold parameters, initializing
    /// spending windows).
    fn install(
        e: &Env,
        install_params: Self::AccountParams,
        context_rule: ContextRule,
        smart_account: Address,
    );

    /// Updates the policy configuration for an existing installation.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `update_params` - Policy-specific update parameters.
    /// * `context_rule` - The current context rule for the installation.
    /// * `smart_account` - The address of the smart account.
    ///
    /// # Errors
    ///
    /// * [`SmartAccountError::PolicyUpdateUnsupported`] - If Rust code calls
    ///   the default implementation. A contract call to a policy without the
    ///   `update` export fails with a Soroban host error.
    ///
    /// # Notes
    ///
    /// Implementations must require the smart account's authorization.
    /// Policies opt in by overriding this method in their `#[contractimpl]`
    /// block. The default method does not generate a contract export.
    ///
    /// # Security Warning
    ///
    /// Use [`crate::smart_account::SmartAccount::update_policy`] when
    /// validation depends on the stored rule. Direct callers supply the
    /// rule themselves.
    fn update(e: &Env, _update_params: Val, _context_rule: ContextRule, _smart_account: Address) {
        panic_with_error!(e, SmartAccountError::PolicyUpdateUnsupported)
    }

    /// Uninstalls the policy from a context rule and cleans up associated data.
    ///
    /// This method is called when a policy is removed from a context rule. It
    /// should verify the policy is installed, clean up any storage, and prepare
    /// for the policy's removal. Implementations must panic if the policy is
    /// not installed.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `context_rule` - The context rule this policy is being removed from.
    /// * `smart_account` - The address of the smart account uninstalling this
    ///   policy.
    ///
    /// # Authorization
    ///
    /// This method must be called with proper authorization from the smart
    /// account, e.g. `smart_account.require_auth()`.
    ///
    /// # Events
    ///
    /// Implementations should emit a policy-specific uninstalled event
    /// containing the smart account address and context rule ID. See
    /// [`simple_threshold`], [`weighted_threshold`], and [`spending_limit`] for
    /// reference implementations.
    ///
    /// Note that the smart account calls `uninstall` via `try_uninstall`,
    /// so if uninstall panics, the policy's uninstalled event is rolled
    /// back while the smart account's `PolicyRemoved` event still fires.
    /// This is correct behavior — the absent policy event signals that
    /// cleanup did not complete cleanly.
    ///
    /// # Notes
    ///
    /// No default implementation is provided because cleanup logic is
    /// policy-specific (e.g., removing threshold parameters, clearing
    /// spending windows).
    fn uninstall(e: &Env, context_rule: ContextRule, smart_account: Address);
}

/// Compact projection of an authorization [`Context`] for policy events.
///
/// Contract-call and constructor arguments are omitted and an external
/// executable reference keeps only the hash of its tag (see
/// [`EnforcedExecutable`]), so the size of this projection is bounded.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EnforcedContext {
    /// Target contract and function name of a contract invocation.
    CallContract(Address, Symbol),
    /// Executable and salt of a contract creation, with or without constructor
    /// arguments.
    CreateContract(EnforcedExecutable, BytesN<32>),
}

/// Fixed-size projection of a [`ContractExecutable`] for policy events.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EnforcedExecutable {
    /// SHA-256 hash of the Wasm code.
    Wasm(BytesN<32>),
    /// Owner of the referenced executable entry and the SHA-256 hash of its
    /// tag.
    ExternalRef(Address, BytesN<32>),
}

impl EnforcedContext {
    /// Creates the event projection of an authorization context.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `context` - The authorization context to project.
    pub fn new(e: &Env, context: &Context) -> Self {
        match context {
            Context::Contract(ContractContext { contract, fn_name, .. }) => {
                Self::CallContract(contract.clone(), fn_name.clone())
            }
            Context::CreateContractHostFn(CreateContractHostFnContext { executable, salt }) => {
                Self::CreateContract(EnforcedExecutable::new(e, executable), salt.clone())
            }
            Context::CreateContractWithCtorHostFn(CreateContractWithConstructorHostFnContext {
                executable,
                salt,
                ..
            }) => Self::CreateContract(EnforcedExecutable::new(e, executable), salt.clone()),
        }
    }
}

impl EnforcedExecutable {
    /// Creates the event projection of a contract executable.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `executable` - The contract executable to project.
    pub fn new(e: &Env, executable: &ContractExecutable) -> Self {
        match executable {
            ContractExecutable::Wasm(wasm_hash) => Self::Wasm(wasm_hash.clone()),
            ContractExecutable::ExternalRef(ContractExecutableRef { owner, tag }) => {
                Self::ExternalRef(owner.clone(), e.crypto().sha256(&tag.to_bytes()).to_bytes())
            }
        }
    }
}

/// Resolves authenticated signers to their positionally aligned IDs in a
/// context rule.
///
/// The smart-account authorization path constructs `authenticated_signers` by
/// filtering `context_rule.signers`, so every signer in this vector belongs to
/// the rule and preserves the rule's order. The signer and signer-ID vectors
/// are kept positionally aligned when a context rule is loaded. A signer with
/// no aligned ID is omitted, keeping direct calls with a malformed
/// [`ContextRule`] from panicking while leaving the standard path unchanged.
fn authenticated_signer_ids(
    e: &Env,
    authenticated_signers: &Vec<Signer>,
    context_rule: &ContextRule,
) -> Vec<u32> {
    Vec::from_iter(
        e,
        authenticated_signers.iter().filter_map(|signer| {
            context_rule
                .signers
                .first_index_of(&signer)
                .and_then(|index| context_rule.signer_ids.get(index))
        }),
    )
}

// A `PolicyClientInterface` must be declared here instead of using the public
// trait above, because traits with associated types are not supported by the
// `#[contractclient]` macro. While this may appear redundant, it is a
// necessary workaround: an identical internal trait is declared with the macro
// to generate the required client implementation. Interaction should occur
// through the public `Policy` trait above.
#[allow(unused)]
#[contractclient(name = "PolicyClient")]
trait PolicyClientInterface {
    fn enforce(
        e: &Env,
        context: Context,
        authenticated_signers: Vec<Signer>,
        context_rule: ContextRule,
        smart_account: Address,
    );

    fn install(e: &Env, install_params: Val, context_rule: ContextRule, smart_account: Address);

    fn update(e: &Env, update_params: Val, context_rule: ContextRule, smart_account: Address);

    fn uninstall(e: &Env, context_rule: ContextRule, smart_account: Address);
}
