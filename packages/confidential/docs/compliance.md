# Confidential Token: Compliance Extensions

## Abstract

This document specifies optional, deployer-configurable controls layered on top of the core Confidential Token (see [the protocol specification](protocol/README.md)). It covers account freezing, SAC authorization passthrough, pluggable authorization policies, customization patterns for the `Hooks` extension surface, the pooled-custody clawback flow, and the permissioned profile for regulated assets.

All controls are configured at construction time through a single `compliance: Option<ComplianceConfig>` entry. A vanilla deployment leaves the entry empty and pays no compliance overhead. Regulated deployments populate the entry once; subsequent state changes (freeze toggles, admin rotation, policy swap) flow through admin-gated entry points. The permissioned profile keeps a second entry, `PermissionedConfig` ([Permissioned Profile](#permissioned-profile)).

---

## Configuration

```rust
struct ComplianceConfig {
    policy: Option<Address>, // Policy Contract
    sac_passthrough: bool,   // Contract-Level Freeze
}
```

| Field | Purpose |
|:---|:---|
| `policy` | Optional external authorization contract ([Policy Contract](#policy-contract)). `None` means no policy gate. |
| `sac_passthrough` | When `true`, every state-modifying operation additionally consults the underlying SAC's `authorized()` check ([Contract-Level Freeze](#contract-level-freeze)). |

The constructor takes `compliance: Option<ComplianceConfig>`. When `None`, the contract behaves exactly as [the protocol specification](protocol/README.md) specifies: no pre-checks run, and the admin-gated entry points in [Interface Summary](#interface-summary) revert with `NotConfigured`.

### Admin Authority

This document refers to an "admin" as the authority gating freeze, unfreeze, configuration rotation, and clawback. The contract does not prescribe how that authority is structured. Implementors can compose with an access-control module from the OpenZeppelin Soroban library (e.g., `ownable` for a single-owner model or `access_control` for role-based separation between freeze, policy, and clawback authorities). Admin-gated entry points invoke the chosen module's check (`only_owner`, `only_role`, etc.) at the top of the function.

Deployments that need separation of duties (distinct freeze, policy, and clawback signers) reach for RBAC, as the [compliant-token example](../../../examples/confidential/compliant-token/src/contract.rs) does; deployments with a single jurisdictional authority use ownable. The contract sees only the result of the access check.

---

## Contract-Level Freeze

The contract maintains a `frozen(account) -> bool` entry per account. Before applying any state change, every state-modifying operation runs `check_not_frozen` against each account it names (sender, recipient). A frozen account cannot send, receive, deposit, or withdraw. The check reverts at the contract boundary.

Full freeze (rather than outbound-only) keeps semantics clean: no further accumulation is possible after the freeze takes effect.

The spender named by the delegation flows (`set_spender`, `confidential_transfer_from`) is not an account for the purposes of the freeze check: the freeze targets fund ownership, and the spender holds no funds — the value being moved stays the owner's, and freezing the owner halts the delegation. This mirrors the allowance models of the library's fungible and rwa tokens. The spender is instead gated by the policy contract ([Policy Contract](#policy-contract)).

### Core Interface Additions

Three functions are added to the core contract interface:

```rust
impl Token {
    fn freeze(e: Env, account: Address, operator: Address);   // admin auth
    fn unfreeze(e: Env, account: Address, operator: Address); // admin auth
    fn is_frozen(e: Env, account: Address) -> bool;
}
```

`freeze` and `unfreeze` are gated by the implementor's access-control module ([Admin Authority](#admin-authority)) and revert when `compliance.is_none()`; `unfreeze` also reverts for a recovered account ([Recovery](#recovery)). `is_frozen` is a public read; it returns `false` when compliance is not configured.

### SAC Authorization Passthrough

When `sac_passthrough = true` and the underlying SEP-41 is a Stellar Asset Contract, every state-modifying operation additionally calls `sac.authorized(account)` for each named account and reverts on `false`. This composes the contract's freeze with the issuer's freeze without requiring the admin to mirror state:

$$\text{permitted}(a) = \neg \text{frozen}(a) \\;\land\\; \text{policy\\\_ok}(a) \\;\land\\; (\neg \text{sac\\\_passthrough} \\;\lor\\; \text{sac.authorized}(a))$$

Off by default. Issuer-led deployments using a SAC underlying opt in at construction. The cost is one extra cross-contract invocation per named account per operation. This is the *transitive compliance* pattern: the issuer's own freeze/deauthorize, driven through the SAC's standardized admin interface (`set_authorized`, CAP-0046-06), takes effect at the confidential layer with no state mirrored by the token admin.

Like the contract-level freeze ([Contract-Level Freeze](#contract-level-freeze)), the SAC check names only fund-holding parties: the spender of a delegated flow is exempt.

---

## Policy Contract

When `compliance.policy = Some(addr)`, every state-modifying operation invokes `policy.is_authorized(account, token) -> bool` on the configured contract for each named account, reverting on `false`. The policy is consulted in addition to the freeze check and (where enabled) the SAC passthrough.

```rust
trait Policy {
    fn is_authorized(e: Env, account: Address, token: Address) -> bool;
}
```

This single hook covers the common deployment modes without baking them into the contract:

- **Allowlist:** the policy returns `true` only for listed addresses ([allowlist-policy example](../../../examples/confidential/allowlist-policy/src/contract.rs)).
- **Denylist:** the policy returns `true` for everything except listed addresses.
- **KYC / ASP / sanctions screening:** the policy delegates to an identity registry, attestation provider, or sanctions oracle.

Membership management, list semantics, and identity proofs live entirely inside the policy contract. The token's only agreement with the policy is the boolean return value.

Externalizing the policy also lets a single registry serve multiple tokens. An issuer running several confidential tokens (different denominations, jurisdictions, or product lines) can point every token at the same KYC or sanctions contract and maintain one source of truth, rather than mirroring lists into each token. The `token` argument to `is_authorized` lets the registry apply per-token rules when needed (e.g., a jurisdiction filter) without giving up the shared baseline.

**Spender gating.** Unlike the freeze ([Contract-Level Freeze](#contract-level-freeze)) and SAC ([SAC Authorization Passthrough](#sac-authorization-passthrough)) checks, the policy gate also names the spender of a delegated flow: `set_spender` checks the spender at grant time — a delegation to a policy-denied spender fails when it is established, not only when it is exercised — and `confidential_transfer_from` checks the spender at spend time, alongside `from` and `to`. `revoke_spender` deliberately does not gate the spender: revocation is the owner's escape hatch, and blocking it once the spender turns non-compliant would entrench the bad delegation (the owner is still gated on revocation, as on every other operation).

The policy address is rotatable via `set_compliance_config` ([Interface Summary](#interface-summary)) under admin auth ([Admin Authority](#admin-authority)). Setting it to `None` disables the gate; in a permissioned deployment without SAC passthrough the call reverts instead ([Permissioned Profile](#permissioned-profile)). The policy is part of the deployment's trust surface.

**Why the policy is optional.** Making it required would assume every deployment needs address-level gating, which is not the case. A confidential token deployed over a Stellar Asset Contract can rely on the base asset's own restriction configuration (the issuer's `set_authorized`/freeze, surfaced through `sac_passthrough`, [SAC Authorization Passthrough](#sac-authorization-passthrough)) instead of a separate policy gate. Non-production deployments — testnet demos where a lightweight dapp suffices — likewise need none.

---

## Customizing the Hooks Trait

The compliance surface of [Contract-Level Freeze](#contract-level-freeze) and [Policy Contract](#policy-contract) is delivered as `ComplianceHooks`, a turnkey implementation of the contract's `Hooks` trait. Deployments that need behaviour beyond the default gating — for example, the deposit-side policies sketched below — replace `ComplianceHooks` with a bespoke `Hooks` impl. The custom impl typically delegates to the same primitives the default uses (`storage::gate_account`, `storage::check_policy`, `storage::check_sac`). `Hooks` has no default bodies, so every callback that keeps the default gating forwards to `ComplianceHooks` explicitly.

`deposit` is the canonical entry point for customization because it is the only operation where `from` may legitimately be an address that has never registered with the contract (the depositor only needs to hold the underlying SEP-41). The default `ComplianceHooks::on_deposit` gates both `from` and `to` unconditionally, which means every depositor must first register and pass the policy gate. Deployments that need other semantics override `on_deposit`.

### Permit Unregistered Deposits

```rust
impl Hooks for PermissiveDepositHooks {
    fn on_deposit(e: &Env, from: &Address, to: &Address, _amount: i128) {
        let Some(config) = storage::compliance_config(e) else {
            return;
        };
        if account_exists(e, from) {
            storage::gate_account(e, from, &config);
        } else if config.sac_passthrough {
            // SAC `authorized` still runs — the underlying SEP-41 transfer
            // would fail anyway when the SAC has the depositor unauthorized.
            storage::check_sac(e, from, &config);
        }
        storage::gate_account(e, to, &config);
    }

    fn on_register(e: &Env, account: &Address, auditor_id: u32, payload: &RegisterPayload) {
        ComplianceHooks::on_register(e, account, auditor_id, payload);
    }

    fn on_merge(e: &Env, account: &Address) {
        ComplianceHooks::on_merge(e, account);
    }

    fn on_withdraw(e: &Env, from: &Address, to: &Address, amount: i128, payload: &WithdrawPayload) {
        ComplianceHooks::on_withdraw(e, from, to, amount, payload);
    }

    fn on_transfer(e: &Env, from: &Address, to: &Address, payload: &TransferPayload) {
        ComplianceHooks::on_transfer(e, from, to, payload);
    }

    fn on_spender_transfer(
        e: &Env,
        spender: &Address,
        from: &Address,
        to: &Address,
        payload: &SpenderTransferPayload,
    ) {
        ComplianceHooks::on_spender_transfer(e, spender, from, to, payload);
    }

    fn on_set_spender(
        e: &Env,
        account: &Address,
        spender: &Address,
        live_until_ledger: u32,
        payload: &SetSpenderPayload,
    ) {
        ComplianceHooks::on_set_spender(e, account, spender, live_until_ledger, payload);
    }

    fn on_revoke_spender(e: &Env, account: &Address, spender: &Address) {
        ComplianceHooks::on_revoke_spender(e, account, spender);
    }
}
```

When `from` is not registered with the contract, this example skips the freeze and policy gates on the sender; checks on `to` (the registered recipient) are unaffected. The pattern fits deployments that accept inbound payments from external counterparties that never register (e.g., an exchange wallet depositing into a payroll pool) while keeping recipient-side guarantees intact.

Skipping the *policy* gate on an unregistered sender is a deliberate trade-off, not a recommendation. The policy contract screens an address and its history (SDN, KYT) and does not require that address to be a registered wrapper user, so a deployment that must screen every inbound counterparty can instead call `storage::check_policy(e, from, &config)` for the unregistered `from` and skip only the registration-dependent freeze check. The default `ComplianceHooks` gates both parties unconditionally.

### Permit Deposits Only For Oneself

```rust
impl Hooks for SelfDepositOnlyHooks {
    fn on_deposit(e: &Env, from: &Address, to: &Address, amount: i128) {
        if from != to {
            panic_with_error!(e, ComplianceError::NotAuthorizedByPolicy);
        }
        ComplianceHooks::on_deposit(e, from, to, amount);
    }

    // …the other seven callbacks forward to ComplianceHooks, as in Permit Unregistered Deposits…
}
```

The depositor is required to be the recipient — no one can deposit on someone else's behalf. This pattern fits deployments where each account must self-fund its confidential balance and inbound deposits from third parties are not a desired flow (e.g., to prevent unsolicited "dustings" that complicate auditor bookkeeping).

These two examples are illustrative; the same surface accommodates per-deposit rate limits, allowlists keyed off the deposit amount, mirror writes to an audit log, or any other synchronous policy. The token's only agreement with the `Hooks` impl is that callbacks revert (via `panic_with_error!`) when the operation must be rejected.

### Restrict Auditor Selection

At `register`, the account owner chooses which `auditor_id` the account binds to. The core validates only that the id exists in the auditor registry ([Registration](protocol/operations/register.md)), and the default `ComplianceHooks::on_register` deliberately does not restrict the choice. On a shared auditor registry, a deployment with designated auditors gates the selection against its own approved set:

```rust
impl Hooks for ApprovedAuditorHooks {
    fn on_register(e: &Env, account: &Address, auditor_id: u32, payload: &RegisterPayload) {
        let approved: Vec<u32> = e
            .storage()
            .instance()
            .get(&DataKey::ApprovedAuditors)
            .unwrap_or_else(|| Vec::new(e));
        if !approved.contains(auditor_id) {
            panic_with_error!(e, DeploymentError::AuditorNotApproved);
        }
        ComplianceHooks::on_register(e, account, auditor_id, payload);
    }

    // …the other seven callbacks forward to ComplianceHooks, as in Permit Unregistered Deposits…
}
```

`ApprovedAuditors` is a deployment-maintained instance-storage allowlist (populated at construction or through an admin entry point) and `AuditorNotApproved` a deployment-defined error. Because `auditor_id` is immutable once the account is registered ([Account Data Model](protocol/account-state.md#account-data-model)), this gate is the single point where a deployment controls which auditors may ever observe an account's flows.

### Overriding Entry Points

Hooks run before the state change, so logic that must run after it requires overriding the `ConfidentialToken` entry point instead. The override calls the matching `Self::Hooks` callback before the `storage` function, as the default body does. One that omits the call runs the operation ungated, and no trait bound detects it: the `PermissionedHooksType` bound of `ConfidentialPermissioned` constrains the wired type, not the calls.

---

## Clawback

This section specifies seizing value from a single frozen confidential account: reducing its committed claim by a public amount, bounded by what the account holds, and settling the corresponding underlying over a transparent path. The flow is coordinated rather than unilateral, and it presupposes a freeze ([Contract-Level Freeze](#contract-level-freeze)), which keeps the target's commitments from changing between proof construction and submission ([Anti-Replay and the Freeze](#anti-replay-and-the-freeze)).

**Terminology.** This flow is called *clawback* because it mirrors the clawback semantics of Stellar Classic / SAC assets, but it is a distinct mechanism. It is delivered by the opt-in `ConfidentialClawback` trait, whose two entry points are `clawback` and `force_revoke_spender` ([Interface Summary](#interface-summary); implemented in the [compliant-token example](../../../examples/confidential/compliant-token/src/contract.rs)); a deployment that omits that impl block ships freeze and policy gating with no seizure capability. The [Permissioned Profile](#permissioned-profile) requires the trait.

### The Pooled-Custody Problem

Once an account deposits into the contract, the underlying SEP-41 ledger lists the token contract as the holder of those funds, not the depositor. An issuer's SAC-level `clawback(token_address, amount)` drains the pool as a whole and debits every holder. Seizing from one account therefore has to happen at the confidential layer: reduce that account's committed claim, then reconcile the pool.

The contract does not know the targeted account's balance. `C_spend` and `C_receive` are Pedersen commitments whose openings are private, so the seize amount must be validated against the committed values without exposing them on-chain and without trusting the admin's word for them.

### Roles and Separation

- **Token admin** — the access-control authority on the confidential-token contract ([Admin Authority](#admin-authority)). Authorizes the freeze and the two seizure entry points; decides *whether* to seize.
- **Auditor** — the holder of the secret key behind the auditor the target's account is bound to (`auditor_id`, [Account Data Model](protocol/account-state.md#account-data-model)) and of the Pedersen openings of the target's `C_spend` and `C_receive`. Produces the proof and thereby decides *how much* and *where to*, both being bound into it ([Circuit](#circuit)).
- **Issuer (SAC admin)** — when the base asset is a Stellar Asset Contract, the holder of its standardized admin interface (CAP-0046-06). Extracts the pool surplus a `None` settlement leaves behind ([Contract Flow](#contract-flow)) and can freeze independently of the token admin via SAC passthrough ([SAC Authorization Passthrough](#sac-authorization-passthrough)).

The openings alone do not single out the auditor. An account whose history is registration, public deposits, and merges carries zero blinding on both commitments ([Registration](protocol/operations/register.md), [Deposit](protocol/operations/deposit.md), [Merge](protocol/operations/merge.md)), so anyone — the admin included — reconstructs its openings from events. The circuit therefore also binds the witness to the auditor's secret key (CB1, [Circuit](#circuit)). The auditor holds both openings by the standing capability of [Per-Transfer Auditor Ciphertexts](protocol/auditing.md#per-transfer-auditor-ciphertexts), advanced across `Clawback` per [Wallet and Auditor Consequences](#wallet-and-auditor-consequences).

Neither party can act alone: the admin cannot produce the proof, and the auditor cannot pass the admin gate. Deployments typically place the seizure authority under a dedicated role, separate from the freeze role ([Admin Authority](#admin-authority)).

### Circuit

The clawback circuit proves that a public seize amount is bounded by the target's committed total, with neither balance among its public inputs, and that the prover is the target's auditor. It is the only circuit with no ephemeral scalar, and the only one whose key-ownership constraint is over an auditor key rather than an owner's: both openings are pinned by Pedersen binding, and the witness is pinned to the account's `auditor_id`.

**Circuit constraints:**

| # | Constraint |
|:--|:---|
| CB1 | `K_aud = k_aud · H` (auditor key ownership) |
| CB2 | `C_spend = Com(v_s, r_s)` (prover knows the spendable opening) |
| CB3 | `C_receive = Com(v_r, r_r)` (prover knows the receiving opening) |
| CB4 | `v_s, v_r, alpha, v_s + v_r - alpha ∈ [0, 2^127)` (range validity, [Integer Embedding and Range Proofs](protocol/primitives.md#integer-embedding-and-range-proofs)) |

CB1 is what makes the witness an approval rather than a computation: without it, the public openings of a zero-blinding account ([Roles and Separation](#roles-and-separation)) would let the clawback signer prove — and settle to itself — a seizure of everything such an account holds. Range on `v_s` and `v_r` alone does not bound their sum against `alpha`, and an over-seize would drive the committed value negative mod `r` — a commitment the owner can still open but never again satisfy under W4 / T4.

**Public inputs (11 fields):**

| Input | Notes |
|:---|:---|
| `C_spend`, `C_receive` | Loaded from the target's `spendable_commitment` and `receiving_commitment`, in this order |
| `K_aud` | Fetched from the auditor registry under the target's `auditor_id` ([Auditor Key Management and Rotation](protocol/auditing.md#auditor-key-management-and-rotation)) |
| `alpha` | Public seize amount from invocation inputs |
| `addr_f` | Loaded from instance storage ([Address-to-Field Encoding](protocol/primitives.md#address-to-field-encoding)) |
| `acct_f` | Binds the proof to the target account |
| `dest_f` | `address_to_field(destination)` under `Some`, the zero field under `None` |
| `nonce` | The account's clawback nonce, loaded from storage ([Contract Flow](#contract-flow)) |

No public input is prover-supplied ([Public Input Sources](protocol/operations/README.md#public-input-sources)). `addr_f`, `acct_f`, `dest_f`, and `nonce` are referenced by no gate; their membership in the public-input set is the binding, on the `register` / `acct_f` precedent ([Registration](protocol/operations/register.md)). For `dest_f` that binding is what stops a compromised clawback signer from settling a witness built for one destination to an address of its own choosing; its zero sentinel for `None` is unambiguous because `address_to_field` is a Poseidon2 output. For `nonce` it is what makes a proof single-use ([Anti-Replay and the Freeze](#anti-replay-and-the-freeze)).

**Private witnesses:** `k_aud`, `v_s`, `r_s`, `v_r`, `r_r` — the auditor's long-term decryption key ([Zero-knowledge setting](../README.md#zero-knowledge-setting)) and the openings of the two commitments, with `r_s` and `r_r` each witnessed as two limbs ([Folded openings](protocol/proof-system.md#folded-openings)).

### Contract Flow

`clawback(account, amount, destination, data, operator)` runs, after the deployment's access-control check on `operator`:

1. **Preconditions.** `is_frozen(account)`, else `AccountNotFrozen`; `amount > 0`, else `InvalidClawbackAmount`; `destination` is not `Some` naming this contract, else `InvalidClawbackDestination` — such a seize is a `None` in effect while reporting a settlement, which breaks per-branch pool reconciliation for any indexer.
2. **Public inputs.** Assembled in the [Circuit](#circuit) order through `append_point` / `append_field` / `append_amount`, so every coordinate and scalar passes the canonicality guards. `data` decodes to `ClawbackData { proof }`.
3. **Verification** against `CircuitType::Clawback`.
4. **State update.** `C_spend <- C_spend + C_receive - alpha·G` and `C_receive <- O`: the `Merge` rule ([Merge](protocol/operations/merge.md)) followed by a public debit, with no fresh randomness. The new opening is `(v_s + v_r - alpha, r_s + r_r)`, which the owner and the auditor recompute from the event's `amount` alone, so the seized account stays spendable. Re-randomizing under a prover-chosen blinding instead would leave the owner unable to open its own commitment.
5. **Nonce.** `ClawbackNonce(account) <- nonce + 1`, where `nonce` is the value step 2 read into the public inputs. The entry is absent until the first seizure or recovery and reads as `0`; `clawback_nonce(account)` exposes it ([Interface Summary](#interface-summary)).
6. **Settlement**, by `destination`:
   - `None` — no underlying moves, and the surplus stays in the pool unless the issuer can extract it from the contract: `None` requires a SAC whose issuer had `AUTH_CLAWBACK_ENABLED` set when the contract's balance entry was created, or an RWA token whose agent can `forced_transfer` from the contract.
   - `Some(d)` — exactly `amount` is transferred to `d` in the same invocation. `d` passes no compliance gate ([Contract-Level Freeze](#contract-level-freeze), [Policy Contract](#policy-contract)): the auditor chooses it when building the proof ([Circuit](#circuit)) and the operator confirms it as an argument. The underlying must let the contract transfer to `d`, which for an RWA token includes its own compliance checks on `d`; for a SAC, a transfer to the issuer burns.
7. **Event.** `Clawback { account, amount, destination }` ([Events](#events)).

**Extraction order.** The seize and the issuer's extraction are separate invocations by different parties, and Soroban admits one per transaction, so the pool sits mismatched for at least a ledger between them. Nothing in the contract enforces which comes first; under a `None` settlement the extraction must follow the seize:

- **Seize, then extract.** Between the two the pool holds `amount` more than the claims against it. No holder is affected, and the extraction returns it to exact collateralization.
- **Extract, then seize.** Between the two the pool holds `amount` less than the claims against it, so it cannot honour them all: the shortfall lands on whichever holders withdraw last, none of whom is the target. It becomes permanent if the seize then turns out to be unbuildable — the auditor produces no proof ([Roles and Separation](#roles-and-separation)).

The confidential debit strictly precedes the SEP-41 transfer, matching `withdraw`. Clawback is the one operation that reduces the sum of claims without a `Withdraw` ([Balance Conservation](protocol/security.md#balance-conservation)), and it invokes no `Hooks` callback: the freeze gate would reject exactly the account it acts on ([Interface](protocol/interface.md)).

### Forced Revocation

Escrowed allowances are invisible to `clawback`, which sees only `C_spend` and `C_receive`. `force_revoke_spender(account, spender, operator)` moves them into reach: with `account` frozen (`AccountNotFrozen` otherwise), it performs the owner's `revoke_spender` fold ([Revoke Spender](protocol/operations/revoke-spender.md)) under the admin gate in place of the owner's authorization and emits the same `RevokeSpender` event, carrying `a_tilde` and `allowance_salt`. No proof is involved, and expired delegations are revocable: expiry blocks spending but not reclamation. Like `clawback`, it invokes no `Hooks` callback.

The owner and the auditor fold the event as they would an owner-initiated one ([Wallet State and Recovery](protocol/wallet-state.md); [Spender Allowance Auditing](protocol/auditing.md#spender-allowance-auditing)). For the auditor the archive dependence of [Spender Allowance Auditing](protocol/auditing.md#spender-allowance-auditing) applies unchanged: `r_a` is not derivable from `a_tilde` and `σ_a`, so its standing opening of `C_spend` survives the fold only if it observed the delegation's last `SetSpender` / `SpenderTransfer` event.

### Anti-Replay and the Freeze

`C_spend` and `C_receive` are public inputs, so any change to either between proof construction and submission — an inbound transfer, a merge, a revoke — fails verification with `InvalidProof`. The freeze holds the commitments still. An auditor key rotation in the same window fails the same way ([In-flight proofs across rotation](protocol/auditing.md#in-flight-proofs-across-rotation)).

Commitment equality is not freshness. A seizure of `alpha` from `(C, O)` leaves `(C - alpha·G, O)`, and a zero-blinding credit of `alpha` restores `(C, O)` exactly — a public deposit followed by a merge once the account is unfrozen, or a `force_revoke_spender` fold of an allowance committed as `Com(alpha, 0)` while it is still frozen — with every other public input unchanged. The `nonce` input advances on every seizure ([Contract Flow](#contract-flow)) and never returns to an earlier value, so the retained proof cannot execute a second seizure the auditor did not approve.

A recovery resets the source to `(O, O)` ([Recovery Flow](#recovery-flow)), from which a `force_revoke_spender` fold of an allowance committed as `Com(alpha, 0)` rebuilds `(alpha·G, O)` while the source stays frozen, so a proof built before the recovery against that state and never submitted would verify again. `recover` therefore advances the nonce as well.

`ConfidentialClawback: ConfidentialCompliance` forces a `freeze` / `unfreeze` implementation but constrains nothing about the deployment's `Hooks`. Wiring `NoHooks` next to a `ConfidentialClawback` impl yields a `freeze` that writes the flag and an `is_frozen` that returns `true` while every token operation stays ungated, so the target spends out before the seizure lands and the admin's only signal is an `InvalidProof` once the commitments have moved. A deployment that enables clawback MUST wire `ComplianceHooks`, or a custom `Hooks` impl that gates the same seven positions ([Customizing the Hooks Trait](#customizing-the-hooks-trait)).

### Wallet and Auditor Consequences

`Clawback` is a receiving-side reset and a `T_0` anchor, alongside `Merge` ([Recovery](protocol/wallet-state.md#recovery); [Terminology](indexer.md#terminology)). It is not a checkpoint: it carries no `b_tilde`, so its effect on the spendable side is absorbed into the next owner-initiated proof operation. The owner applies the `Merge` row of [Wallet State and Recovery](protocol/wallet-state.md) followed by `W_spend.v -= amount`; the auditor advances its standing opening identically ([Sender-auditor opening capability](protocol/auditing.md#sender-auditor-opening-capability)). A `RevokeSpender` emitted by `force_revoke_spender` is indistinguishable from an owner-initiated one for both consumers.

---

## Permissioned Profile

The permissioned profile is the configuration for regulated assets whose issuer must see every balance and may have to enforce rules on them. It is delivered as `PermissionedHooks`, a `Hooks` implementation a deployment wires instead of `ComplianceHooks`, plus the `ConfidentialPermissioned` trait, which requires `ConfidentialClawback` and accepts only a `Hooks` type that implements the `PermissionedHooksType` marker. It adds one circuit, for [Recovery](#recovery), and changes no core entry point.

The profile splits compliance by what the chain can see. Rules over public addresses (eligibility, freeze) run on-chain. Rules over hidden balances and amounts are evaluated off-chain by the issuer's compliance service, which holds the designated auditor key and therefore decrypts every operation; it either monitors and remediates, or, when configured as the approver, authorizes each deposit and transfer before it settles.

```rust
struct PermissionedConfig {
    auditor_id: u32,           // Designated Auditor
    approver: Option<Address>, // Approval Gate
}
```

`PermissionedConfig` is stored under its own key; `ComplianceConfig` is unchanged. `PermissionedHooks` differs from `ComplianceHooks` as follows:

- **Fails closed.** Every callback reverts with `PermissionedNotConfigured` without a `PermissionedConfig`, with `NotConfigured` without a `ComplianceConfig`, and with `EligibilityRequired` when the `ComplianceConfig` has neither a policy nor SAC passthrough.
- **Spender.** The spender of a delegated flow passes the freeze, policy and SAC gates, not the policy gate alone; under SAC passthrough it must therefore be an authorized holder of the base asset, which registration already requires. `revoke_spender` still gates only the owner.

Neither setter leaves a permissioned deployment without an eligibility gate: `set_permissioned_config` reverts with `EligibilityRequired` when the `ComplianceConfig` has neither a policy nor SAC passthrough, and once a `PermissionedConfig` exists, `set_compliance_config` rejects such a configuration with the same error.

SAC passthrough is an effective eligibility gate only over a credit asset whose issuer sets `AUTH_REQUIRED`, which neither setter nor `PermissionedHooks` checks. Over native XLM the SAC's `authorized()` approves every address. Over a credit asset without the flag it approves every contract address without a balance entry and every holder whose trustline or balance entry the issuer has not deauthorized; setting the flag later leaves the entries created before it authorized until the issuer deauthorizes them, which needs `AUTH_REVOCABLE`. Since an issuer without `AUTH_IMMUTABLE` can clear the flag at any time, the requirement rests with the deployer.

### Designated Auditor

The compliance service can monitor, approve and seize only what it can decrypt, so every account of a permissioned deployment is bound to one auditor. `PermissionedConfig.auditor_id` is fixed by the first `set_permissioned_config` call, which requires the id to resolve in the auditor registry; a later call with another id reverts with `AuditorAlreadySet`. Auditor keys under that id still rotate ([Auditor Key Management and Rotation](protocol/auditing.md#auditor-key-management-and-rotation)), so a change of compliance service is a key rotation. The new key opens nothing of an account's balance before the account's next checkpoint operation ([Decryption capability across rotation](protocol/auditing.md#decryption-capability-across-rotation)), which a frozen account, or one whose owner has lost its key, never reaches. Until then the new service can neither evaluate a rule over the account's balance nor build its clawback or recovery proof, so the outgoing service MUST hand over the openings it holds along with the role.

`register` reverts with `AuditorNotAllowed` for any other id. The binding is checked only there: `PermissionedHooks` fails closed and the id cannot change, so every account registered under it is bound to the designated auditor. An account bound to another auditor exists only where a deployment switched to `PermissionedHooks` after accounts had registered, and the compliance service cannot decrypt its operations. Such a deployment MUST freeze every such account before its first `set_permissioned_config`, while `PermissionedHooks` still rejects every operation, and keep it frozen; the contract cannot enumerate them, so the operator takes them from the `auditor_id` of the `Register` events in the archive. Their balances leave through `clawback` or [Recovery](#recovery).

### Approval Gate

When `PermissionedConfig.approver` is set, `deposit`, `confidential_transfer` and `confidential_transfer_from` additionally require the approver's authorization. The hook calls `approver.require_auth_for_args(args)` inside the token's own invocation, so the host binds the authorization to the network, to this contract and to the entry point being executed; `args` bind the rest:

| Entry point | `args` |
|:---|:---|
| `deposit` | `(from, to, amount, sequence)` |
| `confidential_transfer` | `(from, to, payload, sequence)` |
| `confidential_transfer_from` | `(spender, from, to, payload, sequence)` |
| `recover` | `(from, to, payload, nonce, sequence)` |

`payload` is the operation's decoded payload ([Interface](protocol/interface.md)), so an authorization covers one statement: any valid proof of it is acceptable, and no other payload is. The approver obtains the amount of a transfer from the recipient-auditor ciphertexts in that payload ([Per-Transfer Auditor Ciphertexts](protocol/auditing.md#per-transfer-auditor-ciphertexts)). `sequence` is `credit_sequence(to)`, the number of credits settled into `to` while an approver was set; every operation that carries it advances it. `nonce` is `clawback_nonce(from)`, which every seizure and recovery of `from` advances ([Anti-Replay and the Freeze](#anti-replay-and-the-freeze)), so a seizure voids an outstanding recovery authorization.

The approval is additional. The operation's own authorizer, its proof and every other gate are still required, and an approver cannot move, create or destroy value. `set_spender`, `merge` and `revoke_spender` change no ownership and require no approval. `withdraw` credits no confidential account and requires none either, so holders can exit while the approver is unavailable; a rule over outgoing value, such as a lockup or a limit on outgoing volume, therefore binds transfers but not withdrawals. A deployment that needs it on withdrawals calls `require_approval` from its own `on_withdraw` ([Customizing the Hooks Trait](#customizing-the-hooks-trait)); such a `Hooks` type keeps every check of `PermissionedHooks` and may implement `PermissionedHooksType`. `clawback` is an administrative override and requires no approval. `recover` requires it unconditionally ([Recovery](#recovery)).

**Revocation.** The contract keeps no record of authorizations: an authorization is spent by its nonce and lapses at its expiry ledger, both chosen by the approver. The host records a spent nonce under the approver's address alone, whatever the invocation, until the signature expiration ledger of the authorization that spent it. The approver therefore voids a single authorization by spending its nonce in any other invocation that requires its authorization, under a signature expiration ledger no earlier than the original's; under an earlier one the record lapses first and the original becomes usable again. Rotating the approver's key, replacing the approver through `set_permissioned_config` and disabling the gate only suspend outstanding authorizations: an authorization is checked against the configured approver and its current signers when the operation executes, so re-adding the old key or reinstating the approver revives the unexpired ones. Under the counting rule of the next paragraph, a suspended authorization stays on the books of the service that signed it, which a different service approving in its place cannot see. A deployment therefore reinstates an approver, or re-adds a key, that a different service has replaced only once every authorization signed by that approver or key has expired or been voided. Credits settled while the gate is disabled advance no sequence. A change of the compliance configuration voids nothing either; the freeze, policy and SAC gates are evaluated at execution.

**Outstanding authorizations.** A credit adds to the recipient's `C_receive` whatever it holds and binds `sequence`, so of two credits approved against the same sequence only the first settles and the other needs a fresh authorization: of two approved deposits of 8 into an account holding 90 under a limit of 100, one settles. Authorizations for consecutive sequences, issued ahead of settlement, settle in that order; otherwise an account receives one approved credit per authorization round trip. A debit binds the sender's resulting balance through its payload (`c_spend_new`, or `c_a_new` for a delegated transfer) and the recipient's `sequence`, and a change of the sender's commitment voids nothing: an authorization signed against a balance the sender has since left settles once the balance returns to that value. A recovery binds `nonce` and, through its payload, the source's total. The approver therefore counts every authorization it has signed against each rule until the authorization settles or is voided, its expiry ledger has passed, or the recipient's `sequence` or, for a recovery, `nonce` has advanced past the signed value; all three are visible on-chain and none reverses. Of these, only the expiry ledger is fixed when the approver signs, so the approver keeps expiries short. Authorizations that carry the same recipient and the same `sequence` exclude each other, since only one of them can settle, so each rule counts such a set once, at the most that any one of its members charges that rule: a transfer of 50 from `A` to `R` and a deposit of 80 from `X` to `R` against the same `sequence` count 50 toward a limit on `A`'s outgoing volume and 80 toward one on `R`'s incoming volume.

**Who the approver may be.** The approver must not be a party to the operation it approves (`from`, `to`, `spender` for a delegated transfer, or `operator` for a recovery): the hook reverts with `ApproverIsParty`. A party approving its own operation gives no independent check, and an approver that also authorized the invocation would authorize it twice. `set_permissioned_config` rejects this contract's own address with `InvalidApprover`. Three host behaviours bound the guarantee above:

- A detached address credential binds `args`, a nonce and an expiry ledger. This is the form an approver service should issue.
- A transaction whose source account is the approver satisfies the gate through that account's signature on the envelope. The entry still carries `args`, but has no expiry of its own; such envelopes need time bounds.
- A contract approver that itself invokes the token is authorized without `args` being matched and without its `__check_auth` running. Any path through which that contract calls the token must itself check the token address, the entry point and the full `args`; a generic forwarding function, even one gated by the contract's own authorization, approves whatever it forwards.

The approver signing key, the designated auditor's decryption key and the admin roles belong in separate custody, so that the approver's decisions are visible to someone who does not hold its key. While the approver is unavailable, the gated operations stop; the deployment's `set_permissioned_config` role can replace the approver or disable the gate.

### Recovery

A holder that has lost its spending key holds a balance no owner proof can move. `recover(from, to, data, operator)` moves the whole committed balance of a frozen `from` into `to`, an account the holder registered under a new key, keeping the amount out of the public inputs: `to` is credited with a commitment to the same value under a blinding it derives as for an incoming transfer. No underlying moves, and the sum of claims is unchanged.

The operator first freezes `from` and runs `force_revoke_spender` for each of its delegations, including expired ones, which the contract cannot enumerate and the operator takes from the event archive ([Forced Revocation](#forced-revocation)); an allowance left in escrow stays with `from` for a later `recover`. The designated auditor builds the proof from the openings it holds by the standing capability of [Per-Transfer Auditor Ciphertexts](protocol/auditing.md#per-transfer-auditor-ciphertexts).

The proof authorizes nothing. Anyone holding the openings can build it, which for an account with zero blinding is anyone ([Roles and Separation](#roles-and-separation)), so the decision rests with the operator and the approver: `recover` reverts with `RecoveryRequiresApprover` in a deployment without an approver, and the approver authorizes the `recover` arguments of the [Approval Gate](#approval-gate). Since the approver cannot be `operator`, the two authorizations come from two addresses wherever the access-control check authenticates `operator` itself; an `only_owner` check ignores the argument, so an owner that is also the approver recovers alone. A replay needs the same source commitments and a fresh approval, and moves the same value to the same recipient.

The reset returns `from` to `(O, O)`, from which public deposits and merges would rebuild any zero-blinding commitment, and a proof that consumed one, such as a withdrawal, would verify again. A recovered account therefore stays frozen for good: `unfreeze` reverts for it with `AccountRecovered`. An account whose owner lost its key could not spend again in any case, since `register` reverts for a registered address; a `recover` on an account whose owner still holds its key retires that address for the token.

#### Recovery Circuit

The recover circuit proves that `C_transfer` commits to the source's committed total under the blinding the recipient derives, and that the recipient and its auditor can decrypt it. It is the recipient half of the transfer circuit (T5–T9, T13, T_a1–T_a4, [Transfer](protocol/operations/transfer.md)) over the openings of both source commitments.

**Circuit constraints:**

| # | Constraint |
|:--|:---|
| RV1 | `C_spend = Com(v_s, r_s)` (prover knows the spendable opening) |
| RV2 | `C_receive = Com(v_r, r_r)` (prover knows the receiving opening) |
| RV3 | `v_s, v_r, v_s + v_r ∈ [0, 2^127)` (range validity, [Integer Embedding and Range Proofs](protocol/primitives.md#integer-embedding-and-range-proofs)) |
| RV4 | `R_e = r_e · H` |
| RV5 | `s = ECDH(r_e, PVK_B)` |
| RV6 | `r_transfer = Poseidon2(delta_transfer_blind, s, sigma)` ([Anti-Poisoning Constraint](protocol/keys-and-commitments.md#anti-poisoning-constraint)) |
| RV7 | `C_transfer = Com(v_s + v_r, r_transfer)` |
| RV8 | `v_tilde = v_s + v_r + Poseidon2(delta_transfer_amount, s, sigma)` |
| RV9 | `r_e ≠ 0` |
| RV_a1–RV_a4 | `v_tilde_aud_r` and `r_tilde_aud_r` encrypt `v_s + v_r` and `r_transfer` on the recipient-auditor channel ([Per-Transfer Auditor Ciphertexts](protocol/auditing.md#per-transfer-auditor-ciphertexts)) |

**Public inputs (17 fields):**

| Input | Notes |
|:---|:---|
| `C_spend`, `C_receive` | Loaded from `from`'s `spendable_commitment` and `receiving_commitment`, in this order |
| `PVK_B` | Loaded from `to`'s `viewing_public_key` |
| `addr_f` | Loaded from instance storage ([Address-to-Field Encoding](protocol/primitives.md#address-to-field-encoding)) |
| `K_aud_r` | Fetched from the auditor registry under `to`'s `auditor_id` |
| `C_transfer`, `R_e`, `v_tilde`, `sigma`, `v_tilde_aud_r`, `r_tilde_aud_r` | Prover-supplied as `RecoverPayload`, in this order |

`addr_f` is referenced by no gate; its membership binds the proof to one contract, on the `register` / `acct_f` precedent ([Registration](protocol/operations/register.md)).

**Private witnesses:** `v_s`, `r_s`, `v_r`, `r_r`, `r_e`, with `r_s` and `r_r` each witnessed as two limbs ([Folded openings](protocol/proof-system.md#folded-openings)). The witness holds no long-term key; its amount and openings are of the kind every transfer proof witnesses ([Zero-knowledge setting](../README.md#zero-knowledge-setting)).

#### Recovery Flow

`recover(from, to, data, operator)` runs, after the deployment's access-control check on `operator`:

1. **Preconditions.** Both configurations are set and keep an eligibility gate, as for `PermissionedHooks` ([Permissioned Profile](#permissioned-profile)); an approver is configured, else `RecoveryRequiresApprover`; `is_frozen(from)`, else `AccountNotFrozen`; `to` passes the freeze, policy and SAC gates, which also rejects `to = from`; the approver authorizes `(from, to, payload, nonce, sequence)` and is none of `from`, `to` and `operator`, else `ApproverIsParty`.
2. **Public inputs.** Assembled in the [Recovery Circuit](#recovery-circuit) order through `append_point` / `append_field`. `data` decodes to `RecoverData { payload, proof }`.
3. **Verification** against `CircuitType::Recover`.
4. **State update.** `from`: `C_spend <- O`, `C_receive <- O`, `ClawbackNonce(from) <- ClawbackNonce(from) + 1` ([Anti-Replay and the Freeze](#anti-replay-and-the-freeze)), and `Recovered(from) <- true` ([Recovery](#recovery)). `to`: `C_receive <- C_receive + C_transfer` and `CreditSequence(to) <- CreditSequence(to) + 1`.
5. **Event.** `Recovered { from, to, r_e_point, v_tilde, sigma, v_tilde_aud_r, r_tilde_aud_r }` ([Events](#events)).

Like `clawback`, it invokes no `Hooks` callback.

`to`'s owner and auditor apply the event as a `Transfer` received ([Wallet State and Recovery](protocol/wallet-state.md#update-rules)). `from`'s openings become `(0, 0)` on both sides, and its history restarts at the event as at `Register` ([Recovery](protocol/wallet-state.md#recovery)).

### Differences from the RWA Token

The profile shares no code with the library's RWA token (`stellar_tokens::rwa`): it has no identity registry, claim verification or compliance module, and eligibility is whatever the [Policy Contract](#policy-contract) or the SAC decides. Where both define the same behaviour, they differ:

| | RWA token | Permissioned profile |
|:---|:---|:---|
| Freeze on recovery | The old account need not be frozen; its freeze, a partially frozen amount included, carries over to the new account | `from` must be frozen and stays frozen for good; `to` must be unfrozen and stays unfrozen |
| Identity on recovery | The new account must be the recovery target the identity verifier holds for the old one | Not checked; the operator and the approver decide |
| Authorization of recovery | The operator | The operator and the approver; a deployment without an approver cannot recover |
| Frozen spender | Spends within its allowance | Rejected with `AccountFrozen` |

---

## Interface Summary

```rust
impl Token {
    // Core arguments as declared in protocol/interface.md, plus the compliance entry.
    fn __constructor(e: Env, admin: Address, token: Address, verifier: Address,
                     auditor: Address, compliance: Option<ComplianceConfig>);

    // Freeze (Contract-Level Freeze)
    fn freeze(e: Env, account: Address, operator: Address);
    fn unfreeze(e: Env, account: Address, operator: Address);
    fn is_frozen(e: Env, account: Address) -> bool;

    // Config rotation (admin auth per Admin Authority, reverts when compliance.is_none())
    // Replaces the entire ComplianceConfig in one call.
    fn set_compliance_config(e: Env, config: ComplianceConfig, operator: Address);

    // Reads
    fn compliance_config(e: Env) -> Option<ComplianceConfig>;

    // Clawback, opt-in via ConfidentialClawback (required by the permissioned profile)
    fn clawback(e: Env, account: Address, amount: i128, destination: Option<Address>,
                data: Bytes /* XDR ClawbackData { proof } */, operator: Address);
    fn force_revoke_spender(e: Env, account: Address, spender: Address, operator: Address);
    fn clawback_nonce(e: Env, account: Address) -> u32;

    // Permissioned profile, via ConfidentialPermissioned (admin auth per Admin Authority)
    fn set_permissioned_config(e: Env, auditor_id: u32, approver: Option<Address>, operator: Address);
    fn permissioned_config(e: Env) -> Option<PermissionedConfig>;
    fn credit_sequence(e: Env, account: Address) -> u32;
    fn recover(e: Env, from: Address, to: Address,
               data: Bytes /* XDR RecoverData { payload, proof } */, operator: Address);
}
```

`operator` is the address whose authorization the deployment's access-control module checks ([Admin Authority](#admin-authority)).

### Events

| Event | Fields |
|:---|:---|
| `Frozen`, `Unfrozen` | `account` |
| `ComplianceConfigChanged` | `policy`, `sac_passthrough` |
| `Clawback` | `account` (topic), `amount`, `destination` |
| `RevokeSpender` | as [Event Schema](protocol/interface.md#event-schema), when emitted by `force_revoke_spender` |
| `PermissionedConfigChanged` | `auditor_id`, `approver` |
| `Recovered` | `from`, `to` (topics), `r_e_point`, `v_tilde`, `sigma`, `v_tilde_aud_r`, `r_tilde_aud_r` |

### Errors

The seizure entry points add three variants to `ComplianceError`:

| Error | Code | Raised when |
|:---|:--|:---|
| `AccountNotFrozen` | 3604 | the target of `clawback` or `force_revoke_spender`, or the source of `recover`, is not frozen |
| `InvalidClawbackAmount` | 3605 | `amount <= 0` |
| `InvalidClawbackDestination` | 3606 | `destination` is `Some` naming the contract's own address |

The permissioned profile adds:

| Error | Code | Raised when |
|:---|:--|:---|
| `PermissionedNotConfigured` | 3607 | `PermissionedHooks` or a `ConfidentialPermissioned` entry point runs without a `PermissionedConfig` |
| `AuditorNotAllowed` | 3608 | `register` names an auditor other than the designated one |
| `AuditorAlreadySet` | 3609 | `set_permissioned_config` names an auditor other than the stored one |
| `InvalidApprover` | 3610 | the approver is the contract's own address |
| `ApproverIsParty` | 3611 | the approver is `from`, `to` or `spender` of the operation, or `operator` of a `recover` |
| `EligibilityRequired` | 3612 | the compliance configuration of a permissioned deployment has neither a policy nor SAC passthrough |
| `RecoveryRequiresApprover` | 3613 | `recover` runs in a deployment without an approver |
| `AccountRecovered` | 3614 | `unfreeze` names an account `recover` has run against |

---

Up: [Index](README.md#companions)
