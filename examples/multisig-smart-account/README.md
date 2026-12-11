# Multisig Smart Account Example

This guide demonstrates how to deploy a multisig smart account on Stellar testnet with 3 eligible signers: 2 Ed25519 signers and 1 passkey signer. Any 2 of the 3 signers can authorize any invocation (2-of-3 multisig scheme).

For more information about smart accounts and their components, check:
- [OpenZeppelin Stellar Contracts Documentation](https://docs.openzeppelin.com/stellar-contracts/accounts/smart-account)
- [Smart Accounts Package README](../../packages/accounts/README.md)

## 1. Setup

### Clone the Repository

```bash
git clone https://github.com/OpenZeppelin/stellar-contracts.git
cd stellar-contracts
```

### Build WASM Binaries

Build all the WASM binaries (we'll be using only a few of them):

```bash
stellar contract build
```

### Configure Network

Set Stellar CLI to use testnet:

```bash
stellar network use testnet
```

### Generate and Fund Keypair

Generate and fund a keypair to pay for the deployments:

```bash
stellar keys generate feepayer
stellar keys fund feepayer
# Use as the default source account
stellar keys use feepayer
```

## 2. Verifier Contracts

We will have 3 signers: 2 Ed25519 signers and 1 passkey signer. For each signature type, we need to deploy a verifier contract.

**What are verifier contracts?** Verifier contracts are reusable, immutable contracts that serve as cryptographic oracles for signature validation. They verify signatures on behalf of smart accounts without holding any state. Multiple smart accounts can share the same verifier contract, reducing deployment costs.

### Deploy WebAuthn Verifier

Deploy a verifier contract for the passkey signer:
```
stellar contract deploy --alias webauthn_verifier \
    --wasm ./target/wasm32v1-none/release/multisig_webauthn_verifier_example.wasm
```

For this example, we assume the passkey verifier was deployed to:
```
CBEO6Q7UXBIQIHQR42RXETMYDKW7GABRX2O4UVW6O6YQOHROYWZJCOXZ
```

### Deploy Ed25519 Verifier

Deploy an Ed25519 verifier contract:

```bash
stellar contract deploy --alias ed25519_verifier \
    --wasm ./target/wasm32v1-none/release/multisig_ed25519_verifier_example.wasm
```

For this example, we assume the Ed25519 verifier was deployed to:
```
CDLDYJWEZSM6IAI4HHPEZTTV65WX4OVN3RZD3U6LQKYAVIZTEK7XYAYT
```

> **Note:** These verifier contracts can be reused across multiple apps and smart accounts. They are immutable and don't hold any state, serving as verifying oracles.

## 3. Threshold Policy

Policies customize signers' behavior. If we were to deploy a 3-of-3 multisig, we wouldn't need any policy at all. However, since we want to authorize any 2 of the 3 eligible signers, we need a simple threshold policy.

Deploy the threshold policy contract:

```bash
stellar contract deploy --alias threshold_policy \
    --wasm ./target/wasm32v1-none/release/multisig_threshold_policy_example.wasm
```

For this example, we assume the policy was deployed to:
```
CA7IJLIHDBTE5S5EIMTIWRKKTSJP6KPH2VOU255CB2RNTWXQGYJRKKC3
```

> **Note:** Policy contracts, unlike verifiers, can be stateful (as in this case). Policies can also be reused across apps and smart accounts.

## 4. Signer Public Keys

### Ed25519 Keys

The Ed25519 keys used in this example are:

| Key | Secret Key | Public Key |
|-----|------------|------------|
| Key 1 | `0000000000000000000000000000000000000000000000000000000000000000` | `3b6a27bcceb6a42d62a3a8d02a6f0d73653215771de243a63ac048a18b59da29` |
| Key 2 | `0000000000000000000000000000000000000000000000000000000000000001` | `4cb5abf6ad79fbf5abbccafcc269d85cd2651ed4b885b5869f241aedf0a5ba29` |

> **⚠️ Warning:** These keys are publicly viewable and not random. **Do not use these keys for any purpose beyond this example.** Generate your own keys and update them in the commands below when executing.

### Passkey Public Key

The generation of passkey public keys is more complex when using them in the WebAuthn protocol flow. Please, bear in mind that passkeys are bound to a particular domain so they can't be re-used across domains. For demonstration purposes, you can use a helper tool like [brozorec/smart-account-sign](https://github.com/brozorec/smart-account-sign) to assist with key generation.

> **⚠️ Disclaimer:** The tool mentioned above is provided for demonstration purposes only. We do not vouch for its security or recommend it for production use. Always conduct your own security audit before using third-party tools in production environments.

For this example, assume we've generated the following passkey public key and credential ID:
```
04beb2f6bb9f9b9406c46292957836aa6bddde48131ea0fabb33c0aa39f3c9a0641d2be6caf248c91de35f5113382a046e8fc946598d028d820b056d209019f47c

2b817f01f993e42a5093d2694d88e9d849e3cd0b5ec7da7c5ce270882b92b134
```

Note that those values are concatenated in the example below.

## 5. Deploy the Multisig Smart Account

With all the elements from the previous steps, we are now ready to deploy the 2-of-3 multisig smart account:

```bash
stellar contract deploy \
    --alias multisig-smart-account \
    --wasm target/wasm32v1-none/release/multisig_account_example.wasm \
    -- \
    --name multisig \
    --signers '[
        {
            "External": [
                "CDLDYJWEZSM6IAI4HHPEZTTV65WX4OVN3RZD3U6LQKYAVIZTEK7XYAYT",
                "3b6a27bcceb6a42d62a3a8d02a6f0d73653215771de243a63ac048a18b59da29"
            ]
        },
        {
            "External": [
                "CDLDYJWEZSM6IAI4HHPEZTTV65WX4OVN3RZD3U6LQKYAVIZTEK7XYAYT",
                "4cb5abf6ad79fbf5abbccafcc269d85cd2651ed4b885b5869f241aedf0a5ba29"
            ]
        },
        {
            "External": [
                "CBEO6Q7UXBIQIHQR42RXETMYDKW7GABRX2O4UVW6O6YQOHROYWZJCOXZ",
                "04beb2f6bb9f9b9406c46292957836aa6bddde48131ea0fabb33c0aa39f3c9a0641d2be6caf248c91de35f5113382a046e8fc946598d028d820b056d209019f47c2b817f01f993e42a5093d2694d88e9d849e3cd0b5ec7da7c5ce270882b92b134"
            ]
        }
    ]' \
    --policies '{"CA7IJLIHDBTE5S5EIMTIWRKKTSJP6KPH2VOU255CB2RNTWXQGYJRKKC3": {"map": [{"key": {"symbol": "threshold"}, "val": {"u32": 2}}]}}'
```

### Understanding the Deployment Parameters

**Signers:**
- Three `External` signers, each containing:
  - Verifier contract address (Ed25519 or WebAuthn)
  - Public key for signature verification

**Policies:**
- Threshold policy contract address: `CA7IJLIHDBTE5S5EIMTIWRKKTSJP6KPH2VOU255CB2RNTWXQGYJRKKC3`
- Configuration: `threshold: 2` (requires 2 out of 3 signers to authorize transactions)

This setup demonstrates the flexibility of smart accounts, combining different signature types while sharing verification logic through reusable verifier contracts.

## 6. Constructing the Signature Payload

When authorizing transactions with a smart account, signers do **not** sign the raw `signature_payload` provided by the Soroban host. Instead, every signer commits to an `AuthDigestPreimage` that binds the smart account address and the selected `context_rule_ids` alongside `signature_payload`.

### What Signers Commit To

The Soroban host computes a `signature_payload` (`Hash<32>`) from the transaction's network ID, nonce, expiration ledger, and authorized invocation tree. The smart account wraps it in a structured message:

```rust
AuthDigestPreimage {
    account: Address,              // the smart account
    signature_payload: BytesN<32>, // from the host
    context_rule_ids: Vec<u32>,    // one per auth context
}
```

- `External` signers sign the **auth digest**, `sha256(preimage.to_xdr())`, which the smart account passes to their verifier contract.
- `Delegated` signers authorize a call to `__check_auth` on the smart account with the preimage as its single argument. Their manually crafted authorization entry therefore shows the named fields rather than an opaque hash.

### Why This Matters

Binding `context_rule_ids` stops a malicious sponsor from collecting signatures under a strict rule (e.g., one requiring a threshold policy) and then swapping the `context_rule_ids` in the `AuthPayload` to a weaker rule — bypassing spending limits or threshold policies that signers expected to apply. The `account` field scopes the message to a single smart account.

### Example: Computing the Auth Digest Off-Chain

Using the Soroban Rust SDK:

```rust
use stellar_accounts::smart_account::AuthDigestPreimage;

// signature_payload: Hash<32> from the host (via __check_auth)
// context_rule_ids: Vec<u32> — the rule IDs the signer agrees to

let preimage = AuthDigestPreimage {
    account: smart_account_address,
    signature_payload: signature_payload.to_bytes(),
    context_rule_ids,
};
let auth_digest = preimage.digest(e);

// External signers sign `auth_digest`, NOT `signature_payload` directly.
```

For off-chain clients (e.g., JS SDK):
1. Build the preimage as an `ScVal::Map` with symbol keys `account`, `context_rule_ids`, and `signature_payload` (`ScMap` keys must be sorted)
2. XDR-encode it and compute SHA-256
3. External signers sign the resulting 32-byte digest
4. Delegated signers authorize `__check_auth` on the smart account with the same `ScVal::Map` as the only argument. Simulation does not return this entry, so the client adds it as a second root-level authorization entry for the delegated address

## Updating the Multisig Threshold

Look up the context rule ID and the threshold policy's registry ID on the
account. Read the policy's current epoch for that account and rule before
collecting signatures. Encode the desired threshold and epoch as the policy's
update parameters and call `update_policy` on the account.

```rust,ignore
use soroban_sdk::IntoVal;
use stellar_accounts::policies::simple_threshold::{
    SimpleThresholdAccountParams, SimpleThresholdUpdateParams,
};

let policy_id = account_client.get_policy_id(&policy_address);
let expected_epoch = policy_client.get_epoch(&rule_id, &account_address);
let update = SimpleThresholdUpdateParams {
    config: SimpleThresholdAccountParams { threshold: 3 },
    expected_epoch,
};
account_client.update_policy(&rule_id, &policy_id, &update.into_val(&env));
```

For a weighted policy, use `WeightedThresholdUpdateParams` with the full map of
signer weights and the new threshold. If another update advances the epoch,
read it again and collect signatures for a new proposal.

## Deploying Accounts Through a Factory

If you want to deploy accounts to deterministic addresses bound to their
initial configuration, or predict an account's address before deploying it, see
the [factory example](factory/README.md).

## Recovering a Lost Key

If you want a quorum of guardians to restore access to an account whose owner lost their keys, see the [social recovery policy example](social-recovery-policy/README.md).

## Restricting Who an Agent Can Pay

If you want an automated signer, such as an AI agent, to pay with a token only to addresses you listed, see the [recipient guard policy example](recipient-guard-policy/README.md).

## Next Steps

1. Review the [Smart Accounts documentation](https://docs.openzeppelin.com/stellar-contracts/accounts/smart-account) to learn more about:
- the other type of signers: [`Delegated`](https://docs.openzeppelin.com/stellar-contracts/accounts/signers-and-verifiers#delegated)
- [adding or removing signers](https://docs.openzeppelin.com/stellar-contracts/accounts/signers-and-verifiers#signer-management)
- [caveats](https://docs.openzeppelin.com/stellar-contracts/accounts/policies#caveats) of policy management and configurations 
2. Explore how to invoke functions using this multisig smart account. You can use the [brozorec/smart-account-sign](https://github.com/brozorec/smart-account-sign) tool for demonstration purposes.
   > **⚠️ Disclaimer:** This tool is provided for demonstration purposes only. We do not vouch for its security or recommend it for production use. Always conduct your own security audit before using third-party tools in production environments.
3. Sign and submit from a TypeScript client with the [smart-account-kit](https://github.com/stellar/smart-account-kit) SDK. Check that its version targets the `stellar-accounts` release the account was built with.
