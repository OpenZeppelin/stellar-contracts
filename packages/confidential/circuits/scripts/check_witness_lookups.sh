#!/usr/bin/env bash
# Fails if any compiled package could feed witness data into Barretenberg's
# fixed-base lookup tables.
#
# bb lowers MULTI_SCALAR_MUL to its fixed-base lookup tables whenever a base
# point is an ACIR constant equal to one of its precomputed generators, which
# `G` and `H` are, and that takes every operation circuit to 2^15 rows, against
# 2^13 and 2^14 with witness bases. `commit`, `commit_folded` and `scalar_mul`
# in `lib/src/lib.nr` pass them as witnesses to prevent that. Proofs are
# zero-knowledge, so the lookup commitments are masked either way.
# This script inspects the compiled ACIR for the two ways that can regress: a
# blackbox outside the set below, or a MULTI_SCALAR_MUL base point with a
# constant coordinate.
#
# Requires the pinned `nargo` (which ships `noir-inspector`) declared in
# `.github/workflows/noir.yml`. Run from anywhere; the script anchors to the
# circuits/ root.
set -euo pipefail

cd "$(dirname "$0")/.."

# The blackboxes the circuits use: POSEIDON2_PERMUTATION, RANGE, and
# MULTI_SCALAR_MUL with witness bases.
ALLOWED="MULTI_SCALAR_MUL POSEIDON2_PERMUTATION RANGE"

nargo compile --workspace >/dev/null

status=0
for artifact in target/*.json; do
    if ! noir-inspector print-acir "$artifact" | awk -v file="$artifact" -v allowed="$ALLOWED" '
        BEGIN { n = split(allowed, a, " "); for (i = 1; i <= n; i++) ok[a[i]] = 1 }
        match($0, /BLACKBOX::[A-Z0-9_]+/) {
            name = substr($0, RSTART + 10, RLENGTH - 10)
            if (!(name in ok)) {
                printf "%s: BLACKBOX::%s is not in the plookup-free set\n", file, name
                bad = 1
                next
            }
            if (name != "MULTI_SCALAR_MUL") next
            # noir-inspector prints `points: [x, y, ...]`, two operands per point,
            # with a witness as `w<index>` and a constant as its value.
            if (!match($0, /points: \[[^]]*\]/)) {
                printf "%s: cannot parse MULTI_SCALAR_MUL operands: %s\n", file, $0
                bad = 1
                next
            }
            ops = substr($0, RSTART + 9, RLENGTH - 10)
            k = split(ops, vals, /, /)
            if (k == 0 || k % 2 != 0) {
                printf "%s: cannot parse MULTI_SCALAR_MUL operands: %s\n", file, $0
                bad = 1
                next
            }
            for (i = 1; i <= k; i++) {
                if (vals[i] !~ /^w[0-9]+$/) {
                    printf "%s: MULTI_SCALAR_MUL takes a constant base point\n", file
                    bad = 1
                    break
                }
            }
        }
        END { exit bad }
    '; then
        status=1
    fi
done

if [ "$status" -ne 0 ]; then
    echo "Witness data can reach a lookup table; see the header of $0." >&2
fi
exit "$status"
