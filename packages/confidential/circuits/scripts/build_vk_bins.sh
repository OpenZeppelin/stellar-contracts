#!/usr/bin/env bash
# Builds the binary verification keys consumed on-chain by the UltraHonk
# verifier (`ultrahonk-soroban-verifier`) and writes them under
# `vks/<circuit>.vk.bin`, one file per per-operation circuit, alongside the
# human-readable `vks/<circuit>.vk.json` produced by `extract_vks.sh`.
#
# The file is bb's `write_vk` output as is: 1888 bytes made of 59 big-endian
# 32-byte field elements, a header of three (log_circuit_size,
# num_public_inputs including the 8 pairing-point limbs, pub_inputs_offset)
# followed by 28 G1 commitments as x, y pairs. `-t evm` selects the Keccak
# transcript; the zk and non-zk targets write the same key.
#
# Requires the pinned `nargo` and `bb` versions declared in
# `.github/workflows/noir.yml`. Run from anywhere; the script anchors to the
# circuits/ root. Keep the circuit list in sync with `extract_vks.sh`.
set -euo pipefail

cd "$(dirname "$0")/.."

CIRCUITS=(
    "register"
    "withdraw"
    "transfer"
    "set_spender"
    "spender_transfer"
    "clawback"
    "recover"
)

OUT_DIR="vks"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

VK_LEN=1888

mkdir -p "$OUT_DIR"

for name in "${CIRCUITS[@]}"; do
    pkg="circuit_${name}"
    bytecode="target/${pkg}.json"

    echo "==> Compiling ${pkg}"
    nargo compile --package "$pkg"

    echo "==> Writing VK for ${pkg}"
    stage="${TMP_DIR}/${name}"
    mkdir -p "$stage"
    bb write_vk -t evm -b "$bytecode" -o "$stage"

    out="${OUT_DIR}/${name}.vk.bin"
    out_len="$(wc -c < "${stage}/vk")"
    if [ "$out_len" -ne "$VK_LEN" ]; then
        echo "    ERROR: expected a bb VK of ${VK_LEN} bytes, got ${out_len}." >&2
        echo "    The bb VK layout may have changed; re-check it against the verifier." >&2
        exit 1
    fi
    cp "${stage}/vk" "$out"
    echo "    wrote ${out} (${out_len} bytes)"
done

echo "Done."
