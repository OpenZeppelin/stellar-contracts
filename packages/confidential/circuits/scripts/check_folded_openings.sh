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
#   q_plus_1   blinding 1 as the limbs of q + 1; it must fail to solve or to
#              verify. The solver rejects these limbs as a Grumpkin scalar.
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
bb write_vk -t evm -b "$BYTECODE" -o "${TMP_DIR}/vk"

verifies() {
    nargo execute --package "$PKG" -p "vectors/$1" "folded_$1" >/dev/null \
        && bb prove -t evm -b "$BYTECODE" -w "target/folded_$1.gz" \
            -k "${TMP_DIR}/vk/vk" -o "${TMP_DIR}/$1" \
        && bb verify -t evm \
            -k "${TMP_DIR}/vk/vk" -p "${TMP_DIR}/$1/proof" -i "${TMP_DIR}/$1/public_inputs"
}

status=0
for name in "${ACCEPTED[@]}"; do
    echo "==> ${name}: bb must verify"
    if ! verifies "$name"; then
        echo "the blinding in vectors/${name}.toml does not solve or verify" >&2
        status=1
    fi
done
for name in "${REJECTED[@]}"; do
    echo "==> ${name}: nargo or bb must reject"
    if verifies "$name"; then
        echo "bb verifies the limbs in vectors/${name}.toml" >&2
        status=1
    fi
done

if [ "$status" -ne 0 ]; then
    echo "bb's bound on folded blindings changed; see the header of $0." >&2
fi
exit "$status"
