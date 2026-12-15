# Domain Separation Constants

Each $$\delta$$ is a small positive integer in $$\mathbb{F}\_r$$, fixed for the protocol version and used as a Poseidon2 leading-input domain tag. Numeric values are assigned sequentially from 1; the protocol version is implicit in the deployment, and any change to a circuit's constraint that uses these tags requires a new deployment with a fresh verification key ([Governance and Upgradeability](system-model.md#governance-and-upgradeability), [Structured Reference String](proof-system.md#structured-reference-string)).

| $$\delta$$ | Value | Absorbed by | Context |
|:---|:---:|:---|:---|
| $$\delta\_{\text{addr}}$$ | 1 | Contract | Soroban Address compression into a single $$\mathbb{F}\_r$$ Field ([Address-to-Field Encoding](primitives.md#address-to-field-encoding)) |
| $$\delta\_{\text{vk}}$$ | 2 | Circuit | Viewing key derivation from spending key and contract address ([Viewing Key](keys-and-commitments.md#viewing-key)) |
| $$\delta\_{\text{dvk}}$$ | 3 | Circuit | Delegation viewing key derivation ([Delegation Viewing Key](keys-and-commitments.md#delegation-viewing-key)) |
| $$\delta\_{\text{spend\\\_r}}$$ | 4 | Circuit | Deterministic randomness for spendable balance commitments ([Update rules](wallet-state.md#update-rules)) |
| $$\delta\_{\text{transfer\\\_blind}}$$ | 5 | Circuit | ECDH-derived transfer blinding factor ([ECDH-Derived Blinding](keys-and-commitments.md#ecdh-derived-blinding) Definition 1) |
| $$\delta\_{\text{transfer\\\_amount}}$$ | 6 | Circuit | ECDH-derived transfer amount encryption ([ECDH-Derived Blinding](keys-and-commitments.md#ecdh-derived-blinding) Definition 1) |
| $$\delta\_{\text{enc\\\_bal}}$$ | 7 | Circuit | Encrypted balance scalar masking ([Encrypted Balance Scalar](keys-and-commitments.md#encrypted-balance-scalar)) |
| $$\delta\_{\text{enc\\\_allow}}$$ | 8 | Circuit | Encrypted allowance scalar masking ([`a_tilde`](account-state.md#a_tilde)) |
| $$\delta\_{\text{allow\\\_r}}$$ | 9 | Circuit | Deterministic randomness for spender allowance commitments ([`allowance_commitment`](account-state.md#allowance_commitment)) |
| $$\delta\_{\text{esc\\\_dvk}}$$ | 10 | Circuit | Delegation key escrow (spender ECDH) ([Delegation Key Escrow](operations/set-spender.md#delegation-key-escrow)) |
| $$\delta\_{\text{aud\\\_s}}$$ | 11 | Circuit | Sender / owner-auditor channel sponge, three lanes ([Poseidon2 Hash](primitives.md#poseidon2-hash), [Per-Transfer Auditor Ciphertexts](auditing.md#per-transfer-auditor-ciphertexts)) |
| $$\delta\_{\text{aud\\\_r}}$$ | 12 | Circuit | Recipient-auditor channel sponge, two lanes ([Poseidon2 Hash](primitives.md#poseidon2-hash), [Per-Transfer Auditor Ciphertexts](auditing.md#per-transfer-auditor-ciphertexts)) |
| $$\delta\_{\text{ecdh}}$$ | 13 | Circuit | ECDH shared-secret scalar extraction ([Elliptic Curve Diffie-Hellman](primitives.md#elliptic-curve-diffie-hellman)) |
| $$\delta\_{\text{eph}}$$ | 14 | Off-circuit | Deterministic ephemeral-scalar derivation ([ECDH-Derived Blinding](keys-and-commitments.md#ecdh-derived-blinding)) |
| $$\delta\_{\text{disc\\\_bind}}$$ | 15 | Off-chain | Disclosure ciphertext to the disclosure recipient, aggregate variant ([Aggregate Disclosures](../selective-disclosure/circuits/aggregate.md)) |
| $$\delta\_{\text{disc}}$$ | 16 | Off-chain | Disclosure ciphertext to the disclosure recipient ([Disclosure Ciphertext to Recipient](../selective-disclosure/protocol.md#disclosure-ciphertext-to-recipient)) |
| $$\delta\_{\text{esc\\\_allow\\\_r\\\_aud}}$$ | 17 | Circuit | Allowance-blinding escrow to the owner's auditor (S14, [Spender Allowance Auditing](auditing.md#spender-allowance-auditing)); fixture `circuits/lib/testdata/encrypt_esc_allow_r_auditor.json` |

This table assigns all seventeen values; no other document assigns them. Tag 1 is absorbed by the contract rather than by a circuit — it derives $$\text{addr\\\_f}$$ and $$\text{op}\_i$$ on-chain and the circuits receive them as opaque public inputs ([Usage sites](primitives.md#usage-sites)) — and is part of the on-chain wire contract all the same. Tags 14–16 are never absorbed inside a core circuit or on-chain — 14 is derived off-circuit ([ECDH-Derived Blinding](keys-and-commitments.md#ecdh-derived-blinding) makes its derivation normative for every operation whose originator holds a viewing key), and 15–16 belong to the off-chain selective-disclosure layer ([Domain Separators](../selective-disclosure/README.md#domain-separators)) — so they are not part of the on-chain wire contract, but all three are part of the cross-client contract because two wallets serving the same account must agree on them ([Vectors this specification requires](../sdk/conformance.md#vectors-this-specification-requires)); `circuits/lib/src/lib.nr` accordingly implements 1–13 and 17. All seventeen values MUST still be distinct and each MUST be confined to a single sponge mode, so a deployment treats them as one namespace. Tag 17's construction is specified in [Spender Allowance Auditing](auditing.md#spender-allowance-auditing).

**Provenance.** Sequential small integers are the simplest assignment that satisfies the requirement of *distinctness* across all Poseidon2 invocations in this protocol -- [Threat Model](system-model.md#threat-model) models Poseidon2 as a pseudorandom function, so evaluations whose leading input differs are computationally independent. Distinctness alone is not sufficient: each tag must also be confined to a single sponge mode, since the multi-lane forms of [Poseidon2 Hash](primitives.md#poseidon2-hash) share `lane[0]` with the single-output form on the same inputs; $$\delta\_{\text{aud\\\_s}}$$ is the one tag ever squeezed three-wide, and the widths it is read at agree on their shared lanes ([Mode exclusivity](primitives.md#mode-exclusivity)). The values themselves carry no semantic meaning; the binding is purely positional and the table is the only authoritative source. Implementations MUST hardcode these exact numeric values.

**Cross-protocol collision.** Future protocols that share Grumpkin / BN254 / Poseidon2 with this protocol -- e.g. an unrelated payments protocol that uses small-integer Poseidon2 domains -- could in principle pick the same numeric values for unrelated purposes. The protocol assumes that the surrounding inputs to Poseidon2 (key material, structural witnesses) sufficiently disambiguate even in such a case; no Poseidon2 invocation in this protocol is keyed solely on a $$\delta$$ value. If stronger isolation is desired, implementers may instead use the alternate scheme $$\delta\_X = \text{Poseidon2}(0, \text{ASCII}(\text{"openzeppelin/confidential-token/v1:X"}))$$, but this is a deployment-time choice that must be applied uniformly and disclosed in the deployment's circuit-binding documentation.

## Byte-String Tags

Inputs hashed with SHA-256 rather than Poseidon2 open with an ASCII tag instead of a $$\delta$$, following the naming of the alternate scheme above. They share no hash function with the $$\delta$$ values, so the two namespaces cannot collide.

| Tag | Value | Absorbed by | Context |
|:---|:---|:---|:---|
| `KEY_POSSESSION_TAG` | `openzeppelin/confidential-token/v1:auditor-key-possession` | Contract | Challenge of the auditor key proof of possession ([Key proof of possession](auditing.md#key-proof-of-possession)) |

The value is the exact byte string, with no length prefix or terminator. Every client that registers or rotates an auditor key MUST hardcode it ([Auditor Client](../sdk/auditor-client.md)); changing it changes the proofs the auditor contract accepts, so it takes a new auditor contract.

---

Previous: [Interface](interface.md) · Up: [Index](../README.md#protocol)
