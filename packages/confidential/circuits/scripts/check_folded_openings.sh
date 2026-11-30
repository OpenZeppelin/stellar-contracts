#!/usr/bin/env bash
# Proves `commit_folded` openings with Barretenberg and checks which blinding
# encodings it accepts.
#
# A folded blinding is a sum mod q and can lie in [r, q), above the F_r
# modulus. `commit_folded` in `lib/src/lib.nr` opens it as two limbs and
# leaves the bound on them to bb's check on MULTI_SCALAR_MUL scalars. That
# check belongs to the pinned bb rather than to the circuit source, and
# `nargo test` runs the ACVM solver, which does not apply it. A bb that
# stopped accepting [r, q) would regenerate the VKs and pass every other CI
# step while an account whose blinding lands there could no longer prove
# (#982).
#
# Each input set under `gadgets/commit_folded/vectors/` is solved with nargo
# and proved with the bb flags of `vks/README.md`:
#   r_plus_4   blinding r + 4; the proof must verify.
#   q_minus_1  blinding q - 1; the proof must verify.
#   q_plus_1   blinding 1 as the limbs of q + 1; the proof must not verify.
#              The solver accepts these limbs and `bb prove` exits 0 on
#              them, so the rejection shows only in `bb verify`.
#
# Requires the pinned `nargo` and `bb` versions declared in
# `.github/workflows/noir.yml`. Run from anywhere; the script anchors to the
# circuits/ root.
set -euo pipefail

cd "$(dirname "$0")/.."

PKG="gadget_commit_folded"
BYTECODE="target/${PKG}.json"
ACCEPTED=("r_plus_4" "q_minus_1")
REJECTED=("q_plus_1")

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

nargo compile --package "$PKG" >/dev/null
bb write_vk -s ultra_honk --oracle_hash keccak -b "$BYTECODE" -o "${TMP_DIR}/vk"

for name in "${ACCEPTED[@]}" "${REJECTED[@]}"; do
    nargo execute --package "$PKG" -p "vectors/${name}" "folded_${name}" >/dev/null
done

verifies() {
    bb prove -s ultra_honk --oracle_hash keccak \
        -b "$BYTECODE" -w "target/folded_$1.gz" -o "${TMP_DIR}/$1" \
        && bb verify -s ultra_honk --oracle_hash keccak \
            -k "${TMP_DIR}/vk/vk" -p "${TMP_DIR}/$1/proof" -i "${TMP_DIR}/$1/public_inputs"
}

status=0
for name in "${ACCEPTED[@]}"; do
    echo "==> ${name}: bb must verify"
    if ! verifies "$name"; then
        echo "bb does not open the blinding in vectors/${name}.toml" >&2
        status=1
    fi
done
for name in "${REJECTED[@]}"; do
    echo "==> ${name}: bb must reject"
    if verifies "$name"; then
        echo "bb verifies the limbs in vectors/${name}.toml" >&2
        status=1
    fi
done

if [ "$status" -ne 0 ]; then
    echo "bb's bound on folded blindings changed; see the header of $0." >&2
fi
exit "$status"
