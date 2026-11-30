use stellar_confidential_lib::commit_folded;

// Minimal circuit wrapping `commit_folded(v, r_lo, r_hi)`. Exists so
// `nargo info` can report the per-primitive constraint cost and so
// `scripts/check_folded_openings.sh` can prove a folded opening with
// Barretenberg. Public inputs are the commitment coordinates; private
// witnesses are the opening.
fn main(v: Field, r_lo: Field, r_hi: Field, cx: pub Field, cy: pub Field) {
    let c = commit_folded(v, r_lo, r_hi);
    assert(c.x == cx);
    assert(c.y == cy);
}
