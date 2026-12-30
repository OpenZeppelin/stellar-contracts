# Soroban Smart Accounts

This package provides a comprehensive smart account framework for Soroban, enabling flexible, programmable authorization. Instead of hard‑coding signature checks, smart accounts organize authorization as a composition of context rules, signers, and policies. The result is a system that reads naturally, scales to complex requirements, and remains auditable.

This crate is part of the [OpenZeppelin Stellar Contracts](https://github.com/OpenZeppelin/stellar-contracts) library, which is published as separate crates on [crates.io](https://crates.io):

- [stellar-access](https://crates.io/crates/stellar-access): Role-based access controls and ownable
- **[stellar-accounts](https://crates.io/crates/stellar-accounts)**: Smart accounts with custom authentication and authorization
- [stellar-confidential](https://crates.io/crates/stellar-confidential): Confidential token with encrypted balances and zero-knowledge proofs
- [stellar-contract-utils](https://crates.io/crates/stellar-contract-utils): Utilities for contracts (pausable, upgradeable, cryptography, etc.)
- [stellar-fee-abstraction](https://crates.io/crates/stellar-fee-abstraction): Fee abstraction utilities
- [stellar-finance](https://crates.io/crates/stellar-finance): Finance utilities (vesting)
- [stellar-governance](https://crates.io/crates/stellar-governance): Governance utilities (governor, votes, timelock)
- [stellar-macros](https://crates.io/crates/stellar-macros): Proc macros (`#[only_owner]`, `#[when_not_paused]`, etc.)
- [stellar-tokens](https://crates.io/crates/stellar-tokens): Token types (fungible, non-fungible, real-world assets, vaults)

Refer to the [OpenZeppelin for Stellar Contracts](https://docs.openzeppelin.com/stellar-contracts) page for additional information.

## Overview

Smart accounts in Soroban implement `CustomAccountInterface` and define authorization as data and behavior that can be evolved over time. The framework is context‑centric:

It separates authentication (signers prove identity), authorization scope (context rules bind signers and policies to specific operations), and enforcement logic (policies apply business constraints like spending limits or thresholds). Under the hood, Protocol 23 improvements make this design practical, with marginal storage read costs and substantially cheaper cross‑contract calls, so composing multiple checks is efficient enough for production.

In practical terms, a smart account is a contract that manages the composition of authorization intents coming from multiple sources. Those sources can be policies (for example, a spending limit) and signing keys that may use different cryptographic curves. The goal is to enable flexible combinations of authentication methods by allowing several authorization mechanisms to work together seamlessly. For instance, a wallet might require both a session policy and a passkey that expires in 24 hours, and treat this combination as a single composite “key” that the client uses to authorize actions.

## Core Components

![context rule](./docs/SmartAccount-ContextRules.png "Context Rule Structure")

### 1. Smart Account Trait

The `SmartAccount` trait extends `CustomAccountInterface` from `soroban_sdk` with context rule management capabilities:

```rust
pub trait SmartAccount: CustomAccountInterface {
    fn get_context_rule(e: &Env, context_rule_id: u32) -> ContextRule;
    fn get_context_rules_count(e: &Env) -> u32;
    fn add_context_rule(/* ... */) -> ContextRule;
    fn update_context_rule_name(/* ... */) -> ContextRule;
    fn update_context_rule_valid_until(/* ... */) -> ContextRule;
    fn remove_context_rule(e: &Env, context_rule_id: u32);
    fn add_signer(e: &Env, context_rule_id: u32, signer: Signer);
    fn remove_signer(e: &Env, context_rule_id: u32, signer_id: u32);
    fn add_policy(e: &Env, context_rule_id: u32, policy: Address, install_param: Val);
    fn remove_policy(e: &Env, context_rule_id: u32, policy_id: u32);
}
```

### 2. Context Rules

Context rules function like routing tables for authorization: for each `Context`, they specify scope, lifetime, and the conditions, signers and policies, that must match before execution proceeds.

#### Structure

- **ID**: Unique identifier
- **Name**: Human-readable description
- **Context Type**: Scope of the rule
  - `Default`: Applies to any context
  - `CallContract(Address)`: Specific contract calls
  - `CreateContract(BytesN<32>)`: Contract deployments from a specific WASM hash
  - `CreateContractExternalRef(Address, String)`: Contract deployments from the executable reference an owner contract stores under a tag (Protocol 28, CAP-85); the WASM hash is resolved at deployment time, so the rule trusts the owner contract
- **Valid Until**: Optional expiration (ledger sequence)
- **Signers**: List of authorized signers (max: 15)
- **Policies**: Map of policy contracts and their parameters (max: 5)

A single smart account can hold any number of context rules. There is no upper limit on the number of context rules per account.

#### Key Properties

- Each rule must contain at least one signer OR one policy
- Multiple rules can exist for the same context type
- Expired rules are rejected at authorization time

#### `soroban_sdk::auth::Context` and `ContextRule`

`soroban_sdk::auth::Context` is a Soroban SDK type representing a single authorized operation within a transaction. When `__check_auth` is invoked, the runtime passes `auth_contexts: Vec<Context>`, the invocation tree the smart account signed, flattened in order. The first entry is the call that required the smart account's authorization; the others are declared in the signed tree and may never run. Each variant captures the operation details:

- `Contract(ContractContext)` — a contract function call, carrying the `contract` address, `fn_name`, and `args`
- `CreateContractHostFn(CreateContractHostFnContext)` — a contract deployment without constructor arguments, carrying `executable` (`ContractExecutable::Wasm(hash)` or `ContractExecutable::ExternalRef { owner, tag }`) and `salt`
- `CreateContractWithCtorHostFn(CreateContractWithConstructorHostFnContext)` — a contract deployment with constructor arguments

A `ContextRule` is this library's concept: a stored authorization requirements entry that lives in the smart account's own storage. A `ContextRule` is bound to a `ContextRuleType` that narrows which `Context` variants it can authorize. A smart account can hold **any number of `ContextRule`s covering the same context type** — for example, an admin rule and a time-limited session rule can both be scoped to `CallContract(dex_address)`.

During authorization the caller must supply **exactly one `ContextRule` ID per `Context`** in `AuthPayload::context_rule_ids`. The caller explicitly selects which stored rule to validate against for each operation.

### 3. Signers

Signers define who can authorize operations. There are two variants:

#### Delegated Signers

```rust
Signer::Delegated(Address)
```

- Any Soroban address (contract or account)
- Verification uses `require_auth_for_args((preimage,))`, where `preimage` is the `AuthDigestPreimage` described in [Signature Authentication](#1-signature-authentication)
- Transaction simulation does not return the delegated signer's authorization entry, because `require_auth_for_args` runs inside `__check_auth`. Clients add it manually; see [Authorizing from a Client](#authorizing-from-a-client).
- A `Delegated` signer is rejected with `DelegatedSignerIsContextContract` when its address is the contract of any context being authorized, such as a delegate contract that calls into the account, or the delegate's own `__check_auth` in a mutual delegation. The host would otherwise approve its `require_auth_for_args` without a signature. Two smart accounts built on this library may still delegate to each other; each is authorized through the other's non-cyclic signers.
- A `Delegated` signer must not be an account that delegates its authentication back to the smart account, unless it is another smart account built on this library. The check above does not cover the following cases, in which the host approves the delegation back without a signature:
  - The account delegates to the smart account through CAP-71 (`CustomAccount::delegate_auth`). The host runs the smart account's `__check_auth` from that account's `__check_auth` and with that account's contexts, so the account is the invoker without being the contract of any context. It can then be authorized without any key, along with any account relying on its authorization.
  - The account calls `require_auth` on the smart account from its own `__check_auth` without an equivalent check. The smart account can then be authorized without any key.
- A smart account cannot be its own `Delegated` signer: adding one fails with `SelfDelegatedSigner`.

#### External Signers

```rust
Signer::External(Address, Bytes)
```
- External verifier contract + public key data
- Offloads signature verification to specialized contracts
This model scales to diverse cryptographic schemes, is flexible enough to accommodate new authentication methods (from passkeys to zk-proofs), and minimizes setup cost by allowing many accounts to reuse the same verifier contracts.

![external signers with verifying contracts](./docs/ExternalSigner.png "External Signers with Verifier Contracts")

### 4. Verifiers

Verifiers serve as cryptographic oracles for signature validation: specialized, trusted contracts that validate signatures on behalf of smart accounts. Drawing inspiration from EIP‑7913, a single verifier contract can validate signatures for any number of keys. Each key is represented as a `(verifier_address, public_key)` pair (ref. the section above), where the verifier address points to shared verification logic and the public key identifies the specific signer.

This architecture offers several advantages. Once a verifier is deployed, new keys can be used immediately without any on‑chain setup or deployment expenses. The model supports diverse cryptographic schemes: secp256r1 for mobile devices, secp256k1, ed25519, BLS, and RSA for institutional keys, as well as emerging authentication methods like zero‑knowledge proofs and email‑based signing. Keys remain address‑less, maintaining clear boundaries between accounts (which hold assets) and the keys that control them. Because verification logic is centralized in well‑audited, immutable contracts, the ecosystem shares both security guarantees and deployment costs. Well‑known verifier addresses build trust, and the entire network benefits from reduced overhead.

Verifiers should be implemented as pure verification functions with no internal state and shouldn't be upgradeable once deployed, ensuring trustlessness.

```rust
pub trait Verifier {
    type KeyData: FromVal<Env, Val>;
    type SigData: FromVal<Env, Val>;

    fn verify(e: &Env, hash: Bytes, key_data: Self::KeyData, sig_data: Self::SigData) -> bool;
}
```

### 5. Policies

Policies act as enforcement modules attached to context rules: they validate authorization requirements and, when authorized, can update state to enforce limits or workflows.

```rust
pub trait Policy {
    type AccountParams: FromVal<Env, Val>;

    // Validate authorization and apply any state changes
    fn enforce(/* ... */);

    // Initialize policy-specific storage and configuration
    fn install(/* ... */);

    // Clean up policy data for an account and context rule
    fn uninstall(/* ... */);
}
```

#### Lifecycle

Policies follow a well-defined lifecycle that integrates with context rule management and authorization.

**Installation** occurs when a policy is attached to a new or existing context rule. The smart account calls `install()` with the rule and installation parameters so the policy can validate its configuration and initialize its state.

**Enforcement** is triggered when a context rule is validated. The smart account calls `enforce()` on each policy in the matched rule. This hook validates authorization requirements (for example, that enough signers are present or that a spending limit is not exceeded) and applies any necessary state changes (for example, updating counters or emitting events). If a policy rejects the authorization attempt, the transaction is reverted.

**Uninstallation** occurs when a policy is detached or its context rule is removed. The account attempts to call `uninstall()` so the policy can clean up state for that account and rule. Removal can succeed after a recoverable error from the hook, leaving policy state behind.

#### Policy Examples

- Admin Access: Elevated permissions for account management
- Spending Limits: Time-based or token-based restrictions
- Multisig: Threshold-based authorization
- Session Policies: Temporary, scoped permissions
- Recovery Policies: Account recovery mechanisms
- Recipient Allowlists: Limits on who a token transfer may pay

#### Caveats

**Signer Set Divergence in Threshold Policies**

Threshold policies (both simple and weighted) store authorization requirements that are validated at installation time. However, policies are not automatically notified when signers are added to or removed from their parent context rule. This creates a state divergence that can lead to operational issues.

If signers are removed after policy installation, the total available signatures or weight may fall below the stored threshold, making it impossible to meet the authorization requirement and permanently blocking actions governed by that policy. For example, a 5-of-5 multisig where two signers are removed leaves only three signers, making the threshold of five unreachable.

Conversely, if signers are added without updating the threshold, the security guarantee silently weakens. A strict 3-of-3 multisig becomes a 3-of-5 multisig after adding two signers, reducing the required approval from 100% to 60% without any explicit warning.

Administrators must manually update thresholds and weights when modifying signer sets. Before removing signers, verify that the threshold remains achievable. With the weighted threshold policy, also set each removed signer's weight to 0, so the policy drops its entry instead of keeping it in storage. After adding signers, adjust thresholds or assign weights to maintain the desired security level. Ideally, these updates should occur in the same transaction as the signer modifications.

**Losing the Last Administrative Rule**

Every management function (adding, updating or removing context rules, signers and policies) is authorized by the smart account itself, so it needs a valid context rule that matches a call to the account: a `Default` rule, or a `CallContract` rule for the account's own address. The library does not enforce that such a rule remains. `remove_context_rule` accepts the last one, and `update_context_rule_valid_until` accepts any expiry that is not already in the past, so the last one can also be set to lapse later. `remove_signer` accepts removing a rule's last signer, after which a rule whose policies require an authenticated signer authorizes nothing.

Once no rule can authorize calls to the account, nothing can authorize a management function again, including adding a new rule, and the account is locked permanently. Rules scoped to other contracts keep working, but cannot repair this. Before removing a rule or its last signer, or setting a rule's expiry, verify that another rule can still authorize calls to the account itself.

**`enforce()` Responsibilities**

The `enforce()` function receives the current authorization context, the context rule, the smart account address, and the subset of rule signers whose authorization was verified. When a rule has policies, those policies decide which signers are required. If all attached policies accept an empty signer set and their other conditions are met, the call can proceed without signatures, but only as the first context of the authorization. Reject invalid authorization by panicking before applying state changes such as decrementing a spending allowance.

The spending limit and recipient guard policies require at least one authenticated rule signer. If the rule lists multiple signers, pair the policy with `simple_threshold` to require the intended quorum.

To test a custom policy, enable the crate's `testutils` feature in your dev-dependencies and use `testutils::PolicyTestHarness` to exercise the smart account's authorization hook with selected Ed25519 signers.

### 6. Execution Entry Point

The `ExecutionEntryPoint` trait enables secure contract-to-contract calls:

```rust
pub trait ExecutionEntryPoint {
    fn execute(e: &Env, target: Address, target_fn: Symbol, target_args: Vec<Val>);
}
```

This trait provides a secure mechanism for updating policy configuration after installation. As noted in the caveats above, administrators must manually adjust thresholds and weights when modifying signer sets. The execution entry point allows the smart account to call policy update functions (such as `set_threshold()` or `set_signer_weight()`) in a controlled manner, ensuring that configuration changes are properly authorized by the account itself. This enables administrators to maintain security invariants when adding or removing signers, ideally bundling signer modifications and threshold adjustments into a single authorized transaction.

## Authorization Flow

Authorization is determined by explicitly selecting the rule to validate against for each auth context. The caller specifies rule IDs in the `AuthPayload` struct, one per auth context. No rule iteration or auto-discovery is performed.

### 1. Signature Authentication

All provided signatures are authenticated up front against an `AuthDigestPreimage`, the structured message every signer commits to:

```rust
AuthDigestPreimage {
    account: e.current_contract_address(),
    signature_payload, // BytesN<32> from the host
    context_rule_ids,  // Vec<u32>, one per auth context
}
```

- `Delegated` signers authorize `require_auth_for_args((preimage,))` on the smart account, so their authorization entry shows the named fields.
- `External` signers sign `sha256(preimage.to_xdr())`, which is passed to their verifier contract.

The `account` field scopes the message to a single smart account. Binding `context_rule_ids` rejects rule-selection downgrades after signature collection.

The `auth_digest(preimage)` view returns `sha256(preimage.to_xdr())` for a given preimage. Simulating it lets a client check its locally computed digest before collecting signatures.

### 2. Per-Context Validation

For each (auth context, rule ID) pair:

1. **Rule Lookup**: Retrieve the rule by ID; reject if it does not exist.
2. **Expiration Check**: Reject if the rule’s `valid_until` is in the past.
3. **Context Type Check**: Reject if the rule’s context type does not match the actual context (`Default` matches any context).
4. **Signer Filtering**: Identify which rule signers are authenticated.
5. **Signer Requirement**: Without policies, all rule signers must be authenticated. With policies, full signer validation is deferred to `enforce()`.
6. **Sub-invocations**: Reject a context after the first if none of its rule signers is authenticated. A rule that relies on its policies alone authorizes only the first context.

### 3. Policy Enforcement

After all contexts are validated, `enforce()` is called on every policy in every matched rule. Policies validate authorization requirements (for example, threshold counts or spending limits) and apply any state changes. If a policy rejects, the transaction reverts.

### 4. Result

- **Success**: Authorization granted, transaction proceeds.
- **Failure**: Authorization denied, transaction reverts.

### Constructing `AuthPayload`

`Vec<context_rule_ids>` must have the same length as `Vec<Context>`, a mismatch is rejected with `ContextRuleIdsLengthMismatch`.

```rust
// One rule ID per auth context.
AuthPayload {
    signers: signature_map,
    context_rule_ids: vec![&e, rule_a_id, rule_b_id],
}
```

Each rule must:
- Exist (not have been removed).
- Not be expired.
- Have a context type compatible with its corresponding auth context (`Default` matches any context).
- Have its signer and policy requirements satisfied.

#### Example

Consider a token `transfer` under a `CallContract(token_address)` rule with two signers, a `simple_threshold` policy configured for two signatures, and a daily spending limit policy. The client sets `context_rule_ids = [rule_id]` and supplies both signatures. The account validates the rule and authenticates the signers. Authorization succeeds if the threshold is met and the transfer fits the spending limit.

### Authorizing from a Client

A smart account is authorized like any custom account: the client simulates the transaction, replaces the void signature in the smart account's authorization entry with an `AuthPayload`, and submits. Two details are specific to this framework.

1. Signers commit to the `AuthDigestPreimage`, not to the host's `signature_payload`. The client computes `signature_payload = sha256(HashIdPreimage::SorobanAuthorization { network_id, nonce, signature_expiration_ledger, invocation })` from the simulated entry, builds the preimage as an `ScVal::Map` with the symbol keys `account`, `context_rule_ids` and `signature_payload` (in that order), and has every `External` signer sign `sha256(preimage.to_xdr())`. The `auth_digest` view returns the same value and can be simulated to check the client-side computation.
2. Simulation does not return the authorization entry of a `Delegated` signer, because `require_auth_for_args` runs inside `__check_auth`. The client adds a second root-level entry for the delegated address whose root invocation is `__check_auth` on the smart account with the preimage as its single argument, signed the way that address normally authorizes (an ed25519 signature for a G-account, its own `AuthPayload` for a nested smart account). A missing or wrongly encoded entry fails with `Error(Auth, InvalidAction)` and a trap inside `__check_auth`, not with a `SmartAccountError`.

The [`auth_entries` test module](./src/smart_account/test/auth_entries.rs) builds both entries in Rust and drives them through the host's `__check_auth`; it is the reference for client implementations. The [smart-account-kit](https://github.com/stellar/smart-account-kit) TypeScript SDK implements this flow end to end; check that its version targets the `stellar-accounts` release the account was built with. See also [Transaction Simulation Behavior](https://docs.openzeppelin.com/stellar-contracts/accounts/signers-and-verifiers#transaction-simulation-behavior) in the documentation.

## Use Cases

### 1. Session Logins (Web3 dApps)

```rust,ignore
// A session for a DeFi app, with spending capped on the token it moves
create_context_rule(
    context_type: CallContract(defi_app_address),
    name: "DeFi Session",
    valid_until: Some(current_ledger + 24_hours),
    signers: vec![&e, ed25519_key],
    policies: map![&e]
)
create_context_rule(
    context_type: CallContract(token),
    name: "DeFi Session Spending",
    valid_until: Some(current_ledger + 24_hours),
    signers: vec![&e, ed25519_key],
    policies: map![&e, (spending_limit_policy, spending_params)]
)
```

`spending_limit` admits only `transfer` calls, so it goes on the rule for the token, and the app's own calls go through a rule without it. A transfer the app makes from the account during the session is authorized through the token rule and counts against the limit.

### 2. Backend Automation

```rust
// Recurring payment authorization
create_context_rule(
    context_type: CallContract(payment_processor),
    name: "Monthly Subscription",
    valid_until: None,
    signers: vec![&e, automation_key],
    policies: map![
        &e,
        (frequency_policy, monthly_params),
        (amount_policy, max_50_dollars)
    ]
)
```

### 3. AI Agents

```rust
// Controlled AI agent access
create_context_rule(
    context_type: Default,
    name: "Portfolio AI",
    valid_until: Some(current_ledger + 7_days),
    signers: vec![&e, ai_agent_key],
    policies: map![
        &e,
        (whitelist_policy, allowed_functions),
        (balance_policy, max_percentage)
    ]
)
```

For an agent that pays with a token, see [Recipient Allowlist](#6-recipient-allowlist).

### 4. Multisig

```rust
// Complex multisig with mixed signer types
create_context_rule(
    context_type: Default,
    name: "Treasury Operations",
    valid_until: None,
    signers: vec![
        &e,
        Signer::External(ed25519_verifier, alice_pubkey),
        Signer::External(secp256k1_verifier, bob_pubkey),
        Signer::Delegated(carol_contract)
    ],
    policies: map![&e, (threshold_policy, two_of_three)]
)
```

### 5. Social Recovery

```rust
// Guardian-approved recovery of a lost key
create_context_rule(
    context_type: CallContract(smart_account),
    name: "Recovery",
    valid_until: None,
    signers: vec![&e],
    policies: map![&e, (social_recovery_policy, recovery_params)]
)
```

The `social_recovery` policy lets a quorum of guardians restore access when the owner's keys are lost. Guardians approve a new signer set on the policy contract, and once `threshold` of them agree and `delay_ledgers` pass, anyone can add a `Default` rule named `recovered` with those signers and no policies, selecting the recovery rule with no signatures. The owner can cancel during the delay. The policy covers lost keys only, since anyone holding the old keys can also cancel or remove it. See the [social recovery policy example](../../examples/multisig-smart-account/social-recovery-policy/README.md) for the full flow.

### 6. Recipient Allowlist

```rust
// An AI agent that may only pay listed recipients
create_context_rule(
    context_type: CallContract(token),
    name: "Agent",
    valid_until: None,
    signers: vec![&e, agent_key],
    policies: map![
        &e,
        (recipient_guard_policy, allowlist_params),
        (spending_limit_policy, spending_params)
    ]
)
```

The `recipient_guard` policy admits only `transfer` calls on the rule's token, from the smart account, with a positive amount, to a recipient on the rule's allowlist of at most 20 entries. A recipient matches exactly, including its muxed ID. The smart account changes the list on the policy contract, effective immediately. Add `spending_limit` to cap the amounts. See the [recipient guard policy example](../../examples/multisig-smart-account/recipient-guard-policy/README.md) for the full flow.

## Getting Started

### 1. Installation

Add this to your `Cargo.toml`:

```toml
[dependencies]
# We recommend pinning to a specific version, because rapid iterations are expected as the library is in an active development phase.
stellar-accounts = "=0.8.0"
```

### 2. Implement the Smart Account Trait

```rust
use stellar_accounts::smart_account::{
    add_context_rule, do_check_auth, ContextRule, ContextRuleType,
    AuthPayload, Signer, SmartAccount, SmartAccountError,
};
#[contract]
pub struct MySmartAccount;

#[contractimpl]
impl SmartAccount for MySmartAccount {
    fn add_context_rule(
        e: &Env,
        context_type: ContextRuleType,
        name: String,
        valid_until: Option<u32>,
        signers: Vec<Signer>,
        policies: Map<Address, Val>,
    ) -> ContextRule {
        e.current_contract_address().require_auth();

        add_context_rule(e, &context_type, &name, valid_until, &signers, &policies)
    }
    // Implement all other methods
}

#[contractimpl]
impl CustomAccountInterface for MySmartAccount {
    type Signature = AuthPayload;

    fn __check_auth(
        e: Env,
        signature_payload: Hash<32>,
        signatures: AuthPayload,
        auth_contexts: Vec<Context>,
    ) -> Result<(), SmartAccountError> {
        do_check_auth(&e, &signature_payload, &signatures, &auth_contexts)
    }
}
```

#### Constructing `AuthPayload`

Build the `AuthPayload` value in the client (SDK/wallet) before submitting the transaction. Always provide one rule ID per auth context:

```rust
// One rule ID per auth context — always required.
let signatures = AuthPayload {
    signers: signature_map,
    context_rule_ids: vec![&e, rule_a_id, rule_b_id],
};
```

See [Authorizing from a Client](#authorizing-from-a-client) for the full off-chain flow, including the authorization entry that simulation does not return for `Delegated` signers.

### 3. Create Context Rules

```rust
// Create an admin rule
add_context_rule(
    &e,
    ContextRuleType::Default,
    String::from_str(&e, "Admin Access"),
    None, // No expiration
    vec![&e, admin_signer],
    map![&e]
);
```

### 4. Add Policies (Optional)

For policies, there are two options:

**Option A: Use Ecosystem Policies (Recommended)**
- Use pre-deployed, audited policy contracts for common use cases that are trusted by the ecosystem and cover standard scenarios
- Examples: Simple threshold, weighted threshold, spending limits, time-based restrictions

**Option B: Create Custom Policies**
- Implement your own policy contracts by implementing the `Policy` trait
- Useful for specialized business logic or unique authorization requirements

```rust
// Add a spending limit policy
add_policy(
    &e,
    admin_rule.id,
    spending_policy_address,
    spending_limit_params
);
```

### 5. Choose or Deploy Verifier Contracts (For External Signers)

For external signers, there are two options:

**Option A: Use Ecosystem Verifiers (Recommended)**

- Use pre-deployed, audited verifier contracts for common signature schemes
- These are trusted by the ecosystem and are immediately available
- Examples: Standard ed25519, secp256k1, secp256r1, bls12-381 verifiers

**Option B: Deploy Custom Verifiers**

- Deploy your own verifier contracts for application-specific requirements
- Useful for custom cryptographic schemes or specialized verification logic
- Requires thorough security auditing and testing

## Caveats

- Multiple context rules for the same context can co‑exist. The caller selects which rule to validate against by specifying rule IDs in `context_rule_ids`. Remove outdated permissive rules when they are no longer needed.
- For simple cases like threshold‑based multisig, using a policy may feel verbose compared to embedding logic directly in the account, but keeping business rules in policies preserves separation of concerns and allows for a greater flexibility.
- Authorization composes independent contracts (the smart account, verifiers, and policies). Protocol 23 makes cross‑contract calls cheap, but not free, so the framework sets explicit limits to keep per-rule costs predictable:
  - Maximum signers per context rule: 15
  - Maximum policies per context rule: 5
- Signers and policies are stored in a global registry and deduplicated across rules. The same signer object (identified by its XDR encoding) is stored once regardless of how many rules reference it. Each signer and policy is assigned a stable `u32` ID that is used when removing them from a rule (`remove_signer`, `remove_policy`).
- A smart account must not also be a fee forwarder built with `stellar-fee-abstraction`. `SmartAccountStorageKey::Count` and `FeeAbstractionStorageKey::Count` address the same instance entry, and the forwarder invokes the target contract itself, so a target passes any `require_auth()` on the forwarder's address without the smart account's `__check_auth` running, which lets a forwarded call act as the smart account in every contract that stores it as an owner or admin.

## Migration Guide: from v0.8.x to 0.9.0

### Signer-less sub-invocations (behavioral change)

`do_check_auth` rejects a context after the first with `UnvalidatedContext` (`#3002`) when none of its selected rule's signers is in the `AuthPayload`. A rule with no signers, or one whose policies accept an empty signer set, now authorizes only the root of the smart account's authorization entry. Such a call still works when it is invoked directly or through contracts that do not require the smart account's authorization, but not under a contract call that does.

### Weighted threshold weights of 0 (behavioral change)

`set_signer_weight` with a weight of 0 removes the signer from the policy's signer weights, so `get_signer_weights` no longer lists it, and emits no event when the signer has no entry. Threshold checks and `enforce` are unchanged, since a signer without an entry already counts as weight 0. `install` rejects a weight of 0 with `InvalidWeight` (`#3215`), so the installation parameters list only signers with a positive weight.

### Policy enforcement events (breaking change)

The `simple_enforced`, `weighted_enforced`, and `spending_limit_enforced` events no longer carry the full authorization `Context`, whose call and constructor arguments could push an event past the transaction's event-size limit. Event decoders must be updated:

- `context_rule_id` moved from the data to the topics: `[<event_name>, smart_account: Address, context_rule_id: u32]`.
- `context: Context` is replaced by `context: EnforcedContext`. A contract call keeps its target and function name (`CallContract`), and a deployment keeps its executable and salt (`CreateContract`). Call and constructor arguments are dropped, and an `ExternalRef` executable keeps its owner and the SHA-256 hash of its tag (`EnforcedExecutable::ExternalRef`).
- In `simple_enforced` and `weighted_enforced`, `authenticated_signers: Vec<Signer>` is replaced by `signer_ids: Vec<u32>`, the registry IDs of the authenticated signers.

### Spending limit storage (breaking change)

The spending limit policy tracks its rolling window in a fixed ring of at most 25 buckets instead of a per-transfer history, so the stored `SpendingLimitData` has a fixed size (at most 676 bytes) and the number of transfers per window is no longer capped:

- `SpendingLimitData` holds `bucket_width`, `buckets` and `latest_bucket` in place of `spending_history` and `cached_total_spent`. `SpendingEntry`, `MAX_HISTORY_ENTRIES` and `SpendingLimitError::HistoryCapacityExceeded` (`#3224`) are removed.
- `get_spent_in_period` returns the amount spent in the window that ends at the current ledger.
- A transfer counts against the limit for at least `period_ledgers` ledgers and is released when its bucket leaves the ring, less than two buckets after `period_ledgers` have passed. For a one-day period that is at most one 720-ledger bucket, about an hour.
- A policy contract built from this version cannot decode entries written by earlier versions. After a deployed spending limit policy is upgraded in place, `enforce` fails for accounts that installed it before the upgrade while `uninstall` keeps working. Those accounts add a new context rule with the same signers and the policy, which starts a fresh budget under a new rule ID, and then remove the old rule. Removing the policy from the old rule instead leaves its signers without a limit until the policy is added back.

## Migration Guide: from v0.7.x to 0.8.0

### Signed message now binds the smart account address (breaking change)

The digest that signers commit to is now the SHA-256 hash of a structured `AuthDigestPreimage` instead of `sha256(signature_payload || context_rule_ids.to_xdr())`:

```rust
#[contracttype]
pub struct AuthDigestPreimage {
    pub account: Address,              // the smart account
    pub signature_payload: BytesN<32>, // from the host
    pub context_rule_ids: Vec<u32>,    // one per auth context
}
```

Off-chain signing flows must be updated:

- `External` signers sign `sha256(preimage.to_xdr())`. In Rust: `AuthDigestPreimage { account, signature_payload, context_rule_ids }.digest(e)`. Other clients build the struct as an `ScVal::Map` with symbol keys `account`, `context_rule_ids`, and `signature_payload` (`ScMap` keys must be sorted), XDR-encode it, and hash it.
- `Delegated` signers now authorize `__check_auth` on the smart account with the preimage struct as its single argument instead of the 32-byte digest. The manually crafted authorization entry for the delegated signer must carry the struct in `args`.
- The new `auth_digest(preimage)` view returns the digest for a given preimage, so a client can verify its encoding through simulation before signing. Contracts that implement `SmartAccount` through `#[contractimpl(contracttrait)]` must import `AuthDigestPreimage` next to the other trait types, because the macro re-emits the trait signatures at the implementation site.

## Migration Guide: from v0.6.0 to 0.7.0

### Stored context rules are not read (breaking change)

**An account built with v0.5.x or v0.6.0 must not be upgraded in place without adding a new context rule in the same transaction. Otherwise its funds are permanently locked.**

Context rules are stored under different keys since v0.7.0, and the rules stored by earlier versions are not read. After the upgrade, the account finds no rule and rejects every signature with `ContextRuleNotFound`. This includes calls to `add_context_rule` and `upgrade`, so the account cannot be repaired afterwards.

There are two safe ways to upgrade:

- **Deploy a new account** and move the funds to it, before the old account is touched.
- **Upgrade in place and add a rule in the same transaction.** A Soroban transaction contains a single contract call, so a helper contract has to make both calls:

```rust
#[contractimpl]
impl UpgradeAndAddRule {
    /// `rule` holds the arguments of `add_context_rule`.
    pub fn run(e: Env, account: Address, new_wasm_hash: BytesN<32>, rule: Vec<Val>) {
        account.require_auth();
        let _: Val = e.invoke_contract(
            &account,
            &Symbol::new(&e, "upgrade"),
            (new_wasm_hash, account.clone()).into_val(&e),
        );
        let _: Val = e.invoke_contract(&account, &Symbol::new(&e, "add_context_rule"), rule);
    }
}
```

For the in-place upgrade:

- The new rule needs verifier and policy contracts built with the new version. With those of v0.6.0, the transaction fails and the account stays as it was.
- The signers authorize `run`, with `upgrade` and `add_context_rule` as its sub-invocations. They sign in the v0.6.0 format, because the old code checks this authorization.
- The new rule gets a new ID, which has to be used in `context_rule_ids` from then on. Every other rule that is still needed has to be added again as well.

### `AuthPayload` struct (breaking change)

`AuthPayload` changed from a tuple struct to a named-field struct:

```rust
// Before
pub struct AuthPayload(pub Map<Signer, Bytes>);

// After
pub struct AuthPayload {
    pub signers: Map<Signer, Bytes>,
    pub context_rule_ids: Vec<u32>,  // required: one ID per auth context
}
```

This changes the XDR encoding. A tuple struct is serialized as `ScVal::Vec`, while a named struct is serialized as `ScVal::Map` with `Symbol` keys.

#### XDR / off-chain clients (JS SDK, CLI tools, etc.)

The `signature` field in `SorobanAddressCredentials` must change from a single-element `ScVal::Vec` wrapping the signer map to an `ScVal::Map` with two `Symbol`-keyed entries, always including the rule IDs:

```rust
// Before — tuple struct encoding
ScVal::Vec([
    ScVal::Map(/* signer -> signature entries */)
])

// After — named struct encoding with rule IDs (one per auth context)
ScVal::Map([
    (Symbol("context_rule_ids"), ScVal::Vec(/* rule IDs, one per auth context */)),
    (Symbol("signers"),          ScVal::Map(/* signer → signature entries */)),
])
```

Concrete example (with the `stellar_xdr` crate):

```rust
// Before
let sig_map = ScVal::Map(Some(ScMap::sorted_from(signatures)?));
creds.signature = ScVal::Vec(Some(ScVec(VecM::try_from([sig_map])?)));

// After — one rule ID per auth context, always required
creds.signature = ScVal::Map(Some(ScMap::sorted_from([
    (
        ScVal::Symbol("context_rule_ids".try_into()?),
        ScVal::Vec(Some(ScVec(VecM::try_from([
            ScVal::U32(rule_id_for_context_0),
            ScVal::U32(rule_id_for_context_1),
        ])?))),
    ),
    (
        ScVal::Symbol("signers".try_into()?),
        sig_map,
    ),
])?));
```

### Auth digest now binds `context_rule_ids` (breaking change)

Signers no longer sign the raw `signature_payload` from the host. Instead, the smart account computes an **auth digest** that includes the selected rule IDs:

```
auth_digest = sha256(signature_payload || context_rule_ids.to_xdr())
```

This prevents rule-selection downgrade attacks where a sponsor swaps `context_rule_ids` to a weaker rule after collecting signatures. Off-chain signing flows must replicate this digest computation:

1. Take the 32-byte `signature_payload` from the host
2. XDR-encode the `Vec<u32>` of rule IDs (one per auth context)
3. Concatenate and SHA-256 hash the result
4. Sign the resulting auth digest

In Rust (Soroban SDK):

```rust
use soroban_sdk::xdr::ToXdr;

let mut preimage = signature_payload.to_bytes().to_bytes();
preimage.append(&context_rule_ids.to_xdr(e));
let auth_digest = e.crypto().sha256(&preimage);
// Sign auth_digest, not signature_payload
```

### `Policy` trait (breaking change)

The `can_enforce()` method has been removed. The `enforce()` method is now responsible for both validation and state changes:

```rust
// Before
pub trait Policy {
    fn can_enforce(/* ... */) -> bool;
    fn enforce(/* ... */);
    fn install(/* ... */);
    fn uninstall(/* ... */);
}

// After — can_enforce removed
pub trait Policy {
    fn enforce(/* ... */);  // validates and applies state changes
    fn install(/* ... */);
    fn uninstall(/* ... */);
}
```

Remove `can_enforce` from all policy contract implementations.

### Iteration removed (behavioral change)

The automatic newest-first rule iteration path has been removed. The `context_rule_ids` field in `AuthPayload` is now mandatory. Every client must explicitly supply the rule ID to validate against for each auth context.

### `get_context_rules` removed (breaking change)

The deprecated `get_context_rules` method that returned a `Vec<ContextRule>` has been removed. Use `get_context_rule` to fetch individual rules by their ID and `get_context_rules_count` to know how many rules exist.

### `TooManyContextRules` replaced by `MathOverflow` (breaking change)

The `TooManyContextRules = 3012` error has been renamed to `MathOverflow = 3012`. There is no longer an upper limit on the number of context rules per smart account. Error code 3012 is now emitted when an internal ID counter (`NextId`, `NextSignerId`, or `NextPolicyId`) reaches `u32::MAX` and cannot be incremented further.

### `remove_signer` and `remove_policy` now take IDs (breaking change)

`remove_signer` now takes a `signer_id: u32` instead of a full `Signer` object. `remove_policy` now takes a `policy_id: u32` instead of an `Address`. IDs are emitted in events when signers and policies are added:

- `context_rule_added` event data includes `signer_ids: Vec<u32>` and `policy_ids: Vec<u32>`
- `signer_added` event data includes `signer_id: u32`
- `policy_added` event data includes `policy_id: u32`

### Global signer and policy registry (behavioral change)

Signers and policies are now stored in a global registry and deduplicated across context rules. The same signer (identified by its XDR encoding) or policy address is stored once regardless of how many rules reference it. A reference count is maintained; storage is cleaned up automatically when the count reaches zero. This reduces storage usage when signers or policies are shared across multiple rules.

## Crate Structure

This crate is organized into three submodules that provide building blocks for implementing smart accounts. These submodules can be used independently or together, allowing developers to implement only the components they need, create custom smart account architectures, mix and match different authentication methods, and build specialized authorization policies.

1. **smart_account**
- context rule management, signer/policy storage functions for implementing the `SmartAccount` trait

2. **verifiers**
- `ed25519` and `webauthn` (passkey authentication) utility functions for implementing the `Verifier` trait

3. **policies**
- `simple_threshold`, `weighted_threshold`, `spending_limit`, `social_recovery` and `recipient_guard` utility functions for implementing the `Policy` trait

