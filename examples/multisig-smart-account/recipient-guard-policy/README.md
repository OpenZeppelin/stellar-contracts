# Recipient Guard Policy Example

A policy contract that restricts a context rule to token transfers to an allowlist of recipients, for example a rule that lets an AI agent pay with a token. A spending limit alone does not stop a compromised agent from paying an attacker; this policy limits the recipients. One deployment serves every smart account on a network, and each account configures its own allowlist per rule.

For more information, check:
- [`recipient_guard` module documentation](../../../packages/accounts/src/policies/recipient_guard.rs), which is the API reference
- [Smart Accounts Package README](../../../packages/accounts/README.md)
- [Multisig Smart Account Example](../README.md) for deploying the account this guide configures

## How It Works

Alice owns smart account `A`. Its rule 0 is a `Default` rule with one signer, her passkey `pk1`. She gives an AI agent its own ed25519 key `ak` and wants it to pay in USDC, but only to her shop and to her deposit address at an exchange, which is shared and identifies her by muxed ID `1234`. `P` is the shared recipient guard policy contract.

**Setup.** Alice signs one call with `pk1`. It adds rule 1 to `A`, scoped to calls on the USDC contract, with `ak` as its only signer and `P` among its policies:

```
A.add_context_rule(CallContract(USDC), "agent", None, [ak], { P: {
    recipients: [
        { address: SHOP, id: None },
        { address: EXCHANGE, id: Some(1234) },
    ],
}})
```

`P` stores the allowlist for `(A, 1)`.

**Payment.** The agent calls `USDC.transfer(A, SHOP, 50)` and signs the authorization with `ak`, selecting rule 1. `A` checks the signature and calls `P.enforce`, which admits the transfer because `SHOP` is listed. `P` emits `recipient_guard_enforced` and the transfer goes through. A transfer to any other address, an `approve` or a `transfer_from` fails inside `__check_auth`.

**Changes.** Alice adds or removes a recipient with `P.add_recipient` or `P.remove_recipient`, authorized by `A` through rule 0. Both take effect immediately.

### Matching Rules

`enforce` runs these checks in order. The first one that fails decides the error.

| Check | Error |
|---|---|
| At least one authenticated signer | `NotAllowed` (3244) |
| The policy is installed for the account and rule | `NotInstalled` (3240) |
| The rule is `CallContract(token)` and the context is a call on `token` | `NotAllowed` (3244) |
| The function is `transfer` with exactly three arguments | `NotAllowed` (3244) |
| `from` is the smart account itself, not a muxed variant | `NotAllowed` (3244) |
| `amount` is an `i128` greater than zero | `InvalidAmount` (3245), or `NotAllowed` (3244) if it is not an `i128` |
| `to` is on the allowlist | `RecipientNotAllowed` (3246), or `NotAllowed` (3244) if `to` is not an address |

A recipient matches exactly. `{ address: X, id: None }` matches a transfer to `X` and not to any muxed address based on `X`. `{ address: X, id: Some(n) }` matches only the muxed address `(X, n)`. List both entries when a recipient should be payable either way. Only account (`G...`) addresses have muxed variants, so an entry with a contract address and `id: Some(n)` never matches.

## 1. Build and Deploy the Policy

```bash
stellar contract build --package multisig-recipient-guard-policy-example
stellar contract deploy --alias recipient_guard_policy \
    --wasm target/wasm32v1-none/release/multisig_recipient_guard_policy_example.wasm
```

The contract has no constructor, no admin and no upgrade entry point. Every account that uses a deployment trusts its code, so check that a shared deployment runs this Wasm before relying on it, for example by comparing `stellar contract fetch` output with a local build.

For this example, the shell variables below hold the deployed addresses and the agent's key:

```bash
ACCOUNT=C...           # the smart account, `A`
POLICY=C...            # the recipient guard policy, `P`
TOKEN=C...             # the token the agent pays with
VERIFIER=C...          # the ed25519 verifier of the agent's key
AGENT_KEY=...          # the agent's ed25519 public key, hex
```

## 2. Add the Agent Rule

The owner calls `add_context_rule` on the account, authorized through its admin rule. The policy's install parameters are an untyped `Val` in the account's `policies` map, so the CLI takes them as raw `ScVal` JSON, with the field names as map keys in sorted order:

```bash
PARAMS='{"map":[
  {"key":{"symbol":"recipients"},"val":{"vec":[
    {"map":[
      {"key":{"symbol":"address"},"val":{"address":"G...SHOP"}},
      {"key":{"symbol":"id"},"val":"void"}]},
    {"map":[
      {"key":{"symbol":"address"},"val":{"address":"G...EXCHANGE"}},
      {"key":{"symbol":"id"},"val":{"u64":1234}}]}]}}]}'

stellar contract invoke --id $ACCOUNT -- add_context_rule \
    --context_type "{\"CallContract\":\"$TOKEN\"}" \
    --name agent \
    --signers "[{\"External\":[\"$VERIFIER\",\"$AGENT_KEY\"]}]" \
    --policies "{\"$POLICY\": $PARAMS}"
```

The stellar CLI cannot sign for a smart account, so submit the call through the tool that signs for the account (see Next Steps in the [account example](../README.md#next-steps)). In Rust, the same call is:

```rust
account_client.add_context_rule(
    &ContextRuleType::CallContract(token.clone()),
    &String::from_str(&e, "agent"),
    &None,
    &vec![&e, Signer::External(verifier, agent_key)],
    &map![&e, (policy.clone(), RecipientGuardAccountParams {
        recipients: vec![
            &e,
            Recipient { address: shop, id: None },
            Recipient { address: exchange, id: Some(1234) },
        ],
    }
    .into_val(&e))],
);
```

`install` rejects the configuration unless:

| Parameter | Rule | Error |
|---|---|---|
| The rule | `CallContract(token)` | `OnlyCallContractAllowed` (3242) |
| The rule's target | Neither the smart account nor the policy contract | `InvalidRuleTarget` (3243) |
| `recipients` | At most 20 entries | `TooManyRecipients` (3249) |
| `recipients` | No entry listed twice | `RecipientAlreadyListed` (3247) |
| `recipients` | Every entry is a `Recipient` | `NotAllowed` (3244) |

An empty list is accepted and rejects every transfer. Give the rule the agent's key as its only signer (see [Safety](#safety)).

## 3. Pay a Listed Recipient

The agent calls `transfer` on the token. The token asks the smart account to authorize it, and the agent fills the account's authorization entry with an `AuthPayload` that holds its signature and selects the agent rule:

```
AuthPayload {
    signers: { External(VERIFIER, AGENT_KEY): <ed25519 signature> },
    context_rule_ids: [1],
}
```

The account verifies the signature and runs every policy of rule 1. When this policy rejects the transfer inside `__check_auth`, simulation fails with an auth error. No funds move.

A successful payment emits `recipient_guard_enforced` with the account, the rule ID, the token and function, the matched recipient and the amount, next to the token's own `transfer` event.

## 4. Manage the Allowlist

`add_recipient` and `remove_recipient` require the smart account's authorization for a call on the policy contract. The admin rule gives it; the agent rule does not, because it admits calls on the token only. As in step 2, submit these calls through the tool that signs for the account. In Rust:

```rust
policy_client.add_recipient(&Recipient { address: new_shop, id: None }, &1, &account);
policy_client.remove_recipient(&Recipient { address: shop, id: None }, &1, &account);
```

Anyone can read the current list:

```bash
stellar contract invoke --id $POLICY -- get_recipients --context_rule_id 1 --smart_account $ACCOUNT
```

`add_recipient` fails with `RecipientAlreadyListed` (3247) for an entry already on the list and with `TooManyRecipients` (3249) when the list holds 20 entries. `remove_recipient` fails with `RecipientNotListed` (3248) for an entry that is not on the list, and it matches the muxed ID exactly, like `enforce`.

## 5. Clean Up

To stop the agent, the owner removes its rule through the admin rule:

```bash
stellar contract invoke --id $ACCOUNT -- remove_context_rule --context_rule_id 1
```

The account calls `uninstall` on the policy, which deletes the allowlist. Removing only the policy with `remove_policy` leaves the rule in place without it. If it was the rule's only policy, the rule then falls back to plain signer matching, and the agent can call any function of the token, `approve` included, and pay anyone. Other policies on the rule, such as `spending_limit`, keep applying, but `spending_limit` does not limit the recipients, so the agent can pay anyone up to the limit. Remove the whole rule instead.

## Safety

- **Only the agent's rule.** The policy restricts the rule it is installed on. If the agent's key is also a signer of another rule, such as a `Default` rule without this policy, the agent can pay anyone through that rule. Keep the agent's key in its own rule only.
- **Rules on the policy contract.** A rule that admits a call on the policy contract can call `add_recipient`, `remove_recipient` and `uninstall`, so it can list any address and holds the agent's full spending authority. Keep such a rule at least as strict as the admin rule, and never give it the agent's key.
- **Signers.** Every authenticated signer of the agent rule can pay a listed recipient, including one added to the rule later. The policy only requires one authenticated signer, so add a threshold policy when the rule has several. A `Delegated` signer that authorizes back into the account can pass without a signature, so give the agent an `External` key.
- **Amounts.** The policy does not limit how much the agent pays a listed recipient. Add a spending limit policy to the same rule to cap it.
- **Upgrades.** The example contract is not upgradeable. Whoever can upgrade a deployment of this policy can change the checks for every smart account that uses it.

## Common Mistakes

| Mistake | What happens | How to fix |
|---|---|---|
| Adding the agent's key to another rule | The agent pays anyone through that rule | Keep the key in the agent rule only |
| Giving the agent a rule on the policy contract | The agent lists its own address and pays it | Manage the list through the admin rule only |
| Listing `{ address: X, id: None }` for an exchange deposit with a muxed ID | Payments to the muxed address fail with `RecipientNotAllowed` (3246) | List `{ address: X, id: Some(n) }` |
| Installing the policy on a `Default` rule | `OnlyCallContractAllowed` (3242) | Scope the agent rule to `CallContract(token)` |
| Expecting the policy to cap amounts | A listed recipient can receive the whole balance of the token | Add a spending limit policy to the agent rule |
| Removing the policy with `remove_policy` and keeping the rule | If it was the rule's only policy, the agent can pay anyone and call `approve`. Other policies, such as `spending_limit`, keep applying, but the agent can pay anyone those policies allow | Remove the agent rule with `remove_context_rule` |
| Using a deployment that someone can upgrade | The upgrader controls the checks for every account using it | Deploy this crate, which has no upgrade path, and verify a shared deployment's Wasm |
