# Verification keys

UltraHonk verification keys for the per-operation circuits, two files per circuit. These are committed artifacts -- the integration contract with the verifier (#701).

- **`<name>.vk.json`** -- bb's JSON form of the key, produced by `bb write_vk -t evm --output_format json`: the key's field elements as hex strings, its hash, and the bb version and scheme that wrote it. This is the review-friendly form. It is *not* the byte layout the verifier parses.
- **`<name>.vk.bin`** -- the binary key the on-chain verifier consumes (`UltraHonkVerifier::new` in `ultrahonk-soroban-verifier`), bb's default `write_vk` output as is: 1888 bytes made of 59 big-endian 32-byte field elements, a header of three (`log_circuit_size`, `num_public_inputs` including the 8 pairing-point limbs, `pub_inputs_offset`) followed by 28 G1 commitments as `x`, `y` pairs. The field elements are those of the matching `.vk.json`, in the same order.

Reproducible from the circuit sources with the pinned toolchain:

| Tool   | Version          |
|:-------|:-----------------|
| nargo  | `1.0.0`          |
| bb     | `6.1.0`          |

Both versions are pinned in `.github/workflows/noir.yml`. CI re-runs the extraction and diffs against the files here; any drift fails the build.

## Proving

Proofs the deployed verifier accepts must be generated with the same pinned toolchain and bb's `evm` verifier target:

```bash
nargo execute --package circuit_<name> <witness_name>
bb prove -t evm -b target/circuit_<name>.json -w target/<witness_name>.gz \
   -k vks/<name>.vk.bin -o <out_dir>
```

- `-t evm` selects the zero-knowledge flavour with a Keccak Fiat-Shamir transcript, the only flavour the contract's verifier accepts. `-t evm-no-zk` writes the same key but a shorter proof, which the verifier rejects on length. The `noir-*` and `starknet*` targets use other transcripts and keys.
- Proofs are 7616 bytes for the circuits of 2^13 rows (`register`, `withdraw`, `clawback`) and 8000 bytes for those of 2^14 rows (`transfer`, `set_spender`, `spender_transfer`, `recover`). bb also writes `public_inputs`, the user public inputs as 32-byte big-endian field elements, which is the byte layout the contract assembles.

## Regenerating

```bash
cd packages/confidential/circuits
./scripts/extract_vks.sh     # regenerates the *.vk.json (CI-diffed)
./scripts/build_vk_bins.sh   # regenerates the *.vk.bin (the on-chain form)
```

Both scripts compile the circuits with the same pinned toolchain, so the two formats stay in lockstep -- always run both when a circuit changes and commit the result in the same PR. CI re-runs both scripts and diffs the output against the committed `.vk.json` and `.vk.bin`.

If the diff is intentional (the circuit changed), regenerate and commit in the same PR. If unintentional (e.g. toolchain bumped without an explicit decision), do **not** regenerate -- track down the source first.
