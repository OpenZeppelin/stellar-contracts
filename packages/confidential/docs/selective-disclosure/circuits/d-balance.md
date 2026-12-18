# Circuit D-balance: Holder Discloses Current Spendable Balance

The account holder proves a property of their **current** spendable balance to a third party. Unlike the transfer-event variants ([D-recipient](d-recipient.md), [D-sender](d-sender.md), [D-auditor](d-auditor.md)), D-balance attests to present state, not a past event: the proof opens the on-chain Pedersen commitment $$C\_{\text{spend}}$$ that records the holder's latest spend-side balance ([Balance Commitments](../../protocol/keys-and-commitments.md#balance-commitments), [Wallet State and Recovery](../../protocol/wallet-state.md)) using the holder's retained opening $$(v\_s, r\_s)$$. Typical uses are reporting-threshold attestations — "spendable balance is at least $$V\_{\text{threshold}}$$" for solvency, and "spendable balance is at most $$V\_{\text{threshold}}$$" for non-reportability once the recipient has extended the bound to the total ([Verifier flow](#verifier-flow)).

The holder maintains $$(v\_s, r\_s)$$ as normal wallet state — every successful transfer settles a fresh opening ([Wallet State and Recovery](../../protocol/wallet-state.md)) and the wallet retains the latest pair. D-balance therefore needs the current spendable opening, which the wallet either holds locally or reconstructs from the latest checkpoint per [Recovery](../../protocol/wallet-state.md#recovery); ordinary spend-proof construction is under the same condition.

## Public inputs

| Symbol | Source |
|:---|:---|
| $$\text{addr\\\_f}$$ | compressed contract-address Field, loaded from instance storage |
| $$\text{PVK}\_A$$ | disclosing account's stored `viewing_public_key` |
| $$C\_{\text{spend}}$$ | on-chain Pedersen commitment to the holder's current spend-side balance, read from the account's `confidential_balance` record ([Account Data Model](../../protocol/account-state.md#account-data-model), [Read Methods](../../protocol/interface.md#read-methods)) |
| $$V\_{\text{threshold}}$$ | (predicate variant only) threshold value |
| $$P\_R, \nu$$ | disclosure recipient pubkey and nonce |
| $$R\_{\text{disc}}, \tilde{v}\_{\text{disc}}$$ | (value-revealing variant only) disclosure ciphertext |

## Private witnesses

$$sk\_A$$, $$vk\_A$$, $$v\_s$$, $$r\_s$$ (two limbs; [Folded openings](../../protocol/proof-system.md#folded-openings)), and $$r\_{\text{disc}}$$ when the value-revealing variant is in use.

## Constraints

| # | Constraint |
|:--|:---|
| D1 | $$vk\_A = \text{Poseidon}(\delta\_{\text{vk}}, sk\_A, \text{addr\\\_f})$$ |
| D2 | $$\text{PVK}\_A = vk\_A \cdot H$$ |
| DB3 | $$C\_{\text{spend}}$$ opens to $$(v\_s, r\_s)$$ under the Grumpkin Pedersen scheme of [Pedersen Commitments](../../protocol/primitives.md#pedersen-commitments) |
| DB4 | (predicate variant) $$v\_s \geq V\_{\text{threshold}}$$ **or** $$v\_s \leq V\_{\text{threshold}}$$, fixed per `circuit_id` |
| D5 | $$v\_s \in [0, 2^{127})$$ |
| U1–U3 | (value-revealing variant) disclosure ciphertext of $$v\_s$$ to recipient ([Disclosure Ciphertext to Recipient](../protocol.md#disclosure-ciphertext-to-recipient)) |

Two `circuit_id` shapes are exposed: a **predicate-only** form (`disclose_balance_ge` / `disclose_balance_le`) that includes DB4 and omits U1–U3, where the proof's mere validity asserts the predicate; and a **value-revealing** form (`disclose_balance_value`) that includes U1–U3 and omits DB4, where the recipient decrypts $$\tilde{v}\_{\text{disc}}$$ to learn $$v\_s$$ exactly.

D1, D2 bind the proof to the disclosing account. DB3 forces the witnessed $$v\_s$$ to be the value the on-chain commitment opens to — by Pedersen binding ([Pedersen Commitments](../../protocol/primitives.md#pedersen-commitments)), no alternative opening exists with non-negligible probability. D5 prevents the predicate from being satisfied by a wrapped-negative $$v\_s$$ that doesn't represent any real balance.

**Distinguishing from D-auditor balance variant ([Circuit D-auditor: Auditor Discloses a Transfer](d-auditor.md)).** [Circuit D-auditor: Auditor Discloses a Transfer](d-auditor.md)'s balance variant decrypts the sender's *post-transfer* balance, and with its `lane[2]` sibling the full opening, from a specific transfer event — event-anchored, historical, requires auditor cooperation. D-balance is holder-side, reflects *current* on-chain state, and supports predicate-only disclosure that [Circuit D-auditor: Auditor Discloses a Transfer](d-auditor.md)'s variant does not. Capability does not distinguish them: the auditor tracks the current opening $$(v\_s, r\_s)$$ of every scoped account's $$C\_{\text{spend}}$$ forward through checkpoints, merges, and revokes ([Per-Transfer Auditor Ciphertexts](../../protocol/auditing.md#per-transfer-auditor-ciphertexts), [Auditor Visibility Properties](../../protocol/auditing.md#auditor-visibility-properties)), so it could satisfy DB3 against the live commitment as readily as the holder. What distinguishes D-balance is who is bound: D1 and D2 tie the proof to the holder's $$sk\_A$$, making it the holder's own attestation, whereas an auditor-produced current-balance proof would bind through auditor key ownership (A1) instead. No such variant is specified here; a recipient that needs a backstop with auditor attestation uses D-auditor over a recent event, and a recipient that needs predicate-only disclosure, or a statement the holder rather than the auditor stands behind, uses D-balance.

## Verifier flow

D-balance has no on-chain event to reference, so the bundle is:

$$\text{Bundle}\_{\text{balance}} = (\text{circuit\\\_id}, \text{account}, \pi, R\_{\text{disc}}, \tilde{v}\_{\text{disc}}?)$$

where `account` is the disclosing address (agreed during the request, not blindly accepted from the prover) and $$\tilde{v}\_{\text{disc}}$$ is omitted in the predicate-only variant. The recipient performs [Verifier Protocol](../protocol.md#verifier-protocol) with the following substitutions:

1. **Resolve account state.** Read `confidential_balance(account)`, extracting $$\text{PVK}\_A$$ and $$C\_{\text{spend}}$$.
2. **Resolve auxiliary state.** Read $$\text{addr\\\_f}$$ from instance storage.
3. **Construct the public-input vector.** Combine the resolved on-chain state, the recipient's $$(P\_R, \nu)$$, the agreed $$V\_{\text{threshold}}$$ (predicate variants), and the bundle's $$(R\_{\text{disc}}, \tilde{v}\_{\text{disc}})$$. As in [Proof Bundle](../protocol.md#proof-bundle) the verifier MUST NOT accept $$\text{PVK}\_A$$, $$C\_{\text{spend}}$$, or $$V\_{\text{threshold}}$$ from the bundle.
4. **Verify proof and decrypt** as in [Verifier Protocol](../protocol.md#verifier-protocol) steps 5–6 (decryption applies only to the value-revealing variant).

The recipient and prover MUST agree on $$V\_{\text{threshold}}$$ during the request — otherwise the holder could pick a threshold the recipient never authorized and produce a proof against it. The freshness of the disclosure is the ledger at which the recipient read $$C\_{\text{spend}}$$: if $$C\_{\text{spend}}$$ changed between proving and verification — by the holder's own operation, or without the holder's participation through a compliance clawback or forced revocation ([Contract Flow](../../compliance.md#contract-flow), [Forced Revocation](../../compliance.md#forced-revocation)) — verification fails naturally; the prover then re-runs against the new commitment.

The statement covers $$C\_{\text{spend}}$$ alone: value credited to $$C\_{\text{receive}}$$ and not yet merged ([Merge](../../protocol/operations/merge.md)) and value escrowed in spender allowances ([Spender Delegation](../../protocol/account-state.md#spender-delegation)) lie outside it. `disclose_balance_le` therefore bounds, and `disclose_balance_value` reveals, the spendable balance rather than the holder's total, while a `disclose_balance_ge` bound holds for both. A recipient that needs the total adds two checks at the ledger at which it reads $$C\_{\text{spend}}$$: the account's $$C\_{\text{receive}}$$ is the identity $$\mathcal{O}$$, and the holder has no open spender delegation. The contract cannot enumerate an account's delegations, so the second check runs against the event archive ([Indexing and Off-Chain State Recovery](../../indexer.md)): every `SetSpender` event for the account is followed by a `RevokeSpender` event for the same spender. The first check lets a third party stall the disclosure with a small transfer or deposit to the account until the holder merges and proves again.

---

Previous: [D-auditor](d-auditor.md) · Up: [Index](../../README.md#companions) · Next: [Aggregate Disclosures](aggregate.md)
