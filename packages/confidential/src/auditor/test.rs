extern crate std;

use ark_ec::{AffineRepr, CurveGroup};
use ark_ff::{BigInteger, PrimeField};
use ark_grumpkin::{Affine as ArkPoint, Fq as ArkCoord, Fr as ArkScalar};
use soroban_sdk::{
    contract,
    testutils::{Address as _, Events},
    Address, BytesN, Env, Event,
};
use stellar_contract_utils::crypto::grumpkin::Grumpkin;

use crate::{
    auditor::{
        storage::{
            bind_auditor, get_auditor, get_key, possession_challenge, register_key, rotate_key,
            validate_point, verify_key_possession, AuditorStorageKey, KeyPossessionProof,
        },
        AuditorBound, AuditorRegistered, AuditorRotated,
    },
    GENERATOR_H,
};

#[contract]
struct MockContract;

/// Grumpkin generator `G = (1, Y)` with `Y =
/// 17631683881184975370165255887551781615748388533673675138860`.
///
/// This is the canonical on-curve point shipped with `ark-grumpkin`, a valid
/// curve point whose discrete logarithm to `H` nobody knows.
const GRUMPKIN_G_BYTES: [u8; 64] = [
    // x = 1 (32-byte big-endian)
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
    // y (32-byte big-endian)
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0xcf, 0x13, 0x5e, 0x75, 0x06, 0xa4, 0x5d, 0x63,
    0x2d, 0x27, 0x0d, 0x45, 0xf1, 0x18, 0x12, 0x94, 0x83, 0x3f, 0xc4, 0x8d, 0x82, 0x3f, 0x27, 0x2c,
];

/// Grumpkin group order `q` in big-endian bytes.
const ORDER_BE: [u8; 32] = [
    0x30, 0x64, 0x4e, 0x72, 0xe1, 0x31, 0xa0, 0x29, 0xb8, 0x50, 0x45, 0xb6, 0x81, 0x81, 0x58, 0x5d,
    0x97, 0x81, 0x6a, 0x91, 0x68, 0x71, 0xca, 0x8d, 0x3c, 0x20, 0x8c, 0x16, 0xd8, 0x7c, 0xfd, 0x47,
];

// ################## HELPERS ##################

/// `H` as an `ark-grumpkin` point. `Affine::new` checks that it is on the
/// curve and in the prime-order group.
fn ark_h() -> ArkPoint {
    ArkPoint::new(
        ArkCoord::from_be_bytes_mod_order(&GENERATOR_H[..32]),
        ArkCoord::from_be_bytes_mod_order(&GENERATOR_H[32..]),
    )
}

fn encode_point(e: &Env, p: &ArkPoint) -> BytesN<64> {
    let mut bytes = [0u8; 64];
    bytes[..32].copy_from_slice(&p.x().expect("not the identity").into_bigint().to_bytes_be());
    bytes[32..].copy_from_slice(&p.y().expect("not the identity").into_bigint().to_bytes_be());
    BytesN::from_array(e, &bytes)
}

fn encode_scalar(e: &Env, s: ArkScalar) -> BytesN<32> {
    let mut bytes = [0u8; 32];
    bytes.copy_from_slice(&s.into_bigint().to_bytes_be());
    BytesN::from_array(e, &bytes)
}

/// The public key `k·H`.
fn public_key(e: &Env, k: u64) -> BytesN<64> {
    encode_point(e, &(ark_h() * ArkScalar::from(k)).into_affine())
}

/// Proves knowledge of `k` for `point` under `auditor_id`, with nonce `n`, as
/// an honest prover would against the registry in whose context it runs.
/// Passing a `point` other than `k·H` models a registrant who does not know
/// the key's secret.
fn prove(e: &Env, auditor_id: u32, point: &BytesN<64>, k: u64, n: u64) -> KeyPossessionProof {
    let nonce_point = encode_point(e, &(ark_h() * ArkScalar::from(n)).into_affine());
    let c = possession_challenge(e, auditor_id, point, &nonce_point);
    let s =
        ArkScalar::from(n) + ArkScalar::from_be_bytes_mod_order(&c.to_array()) * ArkScalar::from(k);
    KeyPossessionProof { c, s: encode_scalar(e, s) }
}

/// Binds `auditor_id` to a fresh address and registers `k·H` under it.
fn bind_and_register(e: &Env, auditor_id: u32, k: u64) -> (Address, BytesN<64>) {
    let auditor = Address::generate(e);
    let point = public_key(e, k);
    bind_auditor(e, auditor_id, &auditor);
    register_key(e, auditor_id, &point, &prove(e, auditor_id, &point, k, 1_000 + k));
    (auditor, point)
}

/// Adds `q` to a canonical 32-byte scalar: the same residue, another encoding.
fn add_order(s: &BytesN<32>) -> [u8; 32] {
    let s = s.to_array();
    let mut out = [0u8; 32];
    let mut carry = 0u16;
    for i in (0..32).rev() {
        let sum = s[i] as u16 + ORDER_BE[i] as u16 + carry;
        out[i] = sum as u8;
        carry = sum >> 8;
    }
    assert_eq!(carry, 0, "s < q, so s + q < 2^256");
    out
}

/// Extracts the `x` and `y` literals of `pub global H` from the Noir library.
fn noir_h() -> (std::string::String, std::string::String) {
    let lib = include_str!("../../circuits/lib/src/lib.nr");
    let start = lib.find("pub global H:").expect("lib.nr defines H");
    let body = &lib[start..start + lib[start..].find("};").expect("H closes")];
    let coord = |name: &str| {
        let at = body.find(name).expect("coordinate present") + name.len();
        body[at..].split(',').next().expect("literal").trim().trim_start_matches("0x").into()
    };
    (coord("x:"), coord("y:"))
}

fn hex(bytes: &[u8]) -> std::string::String {
    bytes.iter().map(|b| std::format!("{b:02x}")).collect()
}

// ################## GENERATOR H ##################

#[test]
fn generator_h_matches_noir_library() {
    let (x, y) = noir_h();
    assert_eq!(hex(&GENERATOR_H[..32]), x);
    assert_eq!(hex(&GENERATOR_H[32..]), y);
}

#[test]
fn generator_h_reproduces_noir_scalar_mul_vectors() {
    // `circuits/lib/testdata/scalar_mul.json` (0xdead·H) and
    // `circuits/lib/testdata/pvk_from_vk.json` (vk·H, a full-width scalar).
    let e = Env::default();
    let h = BytesN::from_array(&e, &GENERATOR_H);
    let o = Grumpkin::identity(&e);
    let zero = BytesN::from_array(&e, &[0u8; 32]);
    let vectors: [(&str, &str, &str); 2] = [
        (
            "000000000000000000000000000000000000000000000000000000000000dead",
            "1b46b003b88a6c34549dc74115f088f4b231a151397526bc10cbf1d15b457646",
            "29116280600c10ead1fdbd9ab4b571896030679bf554d7f1ebf681e5147de21b",
        ),
        (
            "208fbdb70d2faacf04f987b54f12aeeaeb432acc29d650c86ce0f6275b958eb8",
            "2e7421c0e86a4c8eed823edf851c364ecee448bf70eae2a95befe3dd9364cc45",
            "0b060655740aabef84e7305bb886b75da8d258f346381f03925d69645292fe7a",
        ),
    ];

    for (scalar, x, y) in vectors {
        let mut s = [0u8; 32];
        for (i, byte) in s.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&scalar[2 * i..2 * i + 2], 16).unwrap();
        }
        let got = Grumpkin::double_scalar_mul(&e, &h, &BytesN::from_array(&e, &s), &o, &zero);
        assert_eq!(hex(&got.to_array()[..32]), x, "x of {scalar}·H");
        assert_eq!(hex(&got.to_array()[32..]), y, "y of {scalar}·H");
    }
}

// ################## BINDING ##################

#[test]
fn bind_auditor_stores_and_emits() {
    let e = Env::default();
    let address = e.register(MockContract, ());
    let auditor = Address::generate(&e);

    e.as_contract(&address, || {
        assert_eq!(get_auditor(&e, 1), None);
        bind_auditor(&e, 1, &auditor);
        assert_eq!(get_auditor(&e, 1), Some(auditor.clone()));

        let events = e.events().all();
        assert_eq!(events.events().len(), 1);
        assert_eq!(
            events.events().first().unwrap(),
            &AuditorBound { auditor_id: 1, auditor: auditor.clone() }.to_xdr(&e, &address)
        );
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3305)")]
fn bind_auditor_twice_panics() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        bind_auditor(&e, 1, &Address::generate(&e));
        bind_auditor(&e, 1, &Address::generate(&e));
    });
}

// ################## REGISTRATION ##################

#[test]
fn register_and_get_key_works() {
    let e = Env::default();
    e.mock_all_auths();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let (auditor, point) = bind_and_register(&e, 1, 7);

        assert_eq!(get_key(&e, 1), point);
        assert_eq!(get_auditor(&e, 1), Some(auditor.clone()));

        let events = e.events().all();
        assert_eq!(events.events().len(), 2);
        assert_eq!(
            events.events().first().unwrap(),
            &AuditorBound { auditor_id: 1, auditor }.to_xdr(&e, &address)
        );
        assert_eq!(
            events.events().get(1).unwrap(),
            &AuditorRegistered { auditor_id: 1, point }.to_xdr(&e, &address)
        );
    });
}

#[test]
#[should_panic(expected = "Error(Auth, InvalidAction)")]
fn register_without_auditor_auth_panics() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let point = public_key(&e, 7);
        bind_auditor(&e, 1, &Address::generate(&e));
        register_key(&e, 1, &point, &prove(&e, 1, &point, 7, 3));
    });
}

#[test]
fn register_multiple_keys_round_trip() {
    let e = Env::default();
    e.mock_all_auths();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        for i in 0..5u32 {
            let (_, point) = bind_and_register(&e, i, 11 + u64::from(i));
            assert_eq!(get_key(&e, i), point);
        }
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3300)")]
fn register_duplicate_id_panics() {
    let e = Env::default();
    e.mock_all_auths();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        bind_and_register(&e, 1, 7);
        let point = public_key(&e, 8);
        register_key(&e, 1, &point, &prove(&e, 1, &point, 8, 3));
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3306)")]
fn register_unbound_id_panics() {
    let e = Env::default();
    e.mock_all_auths();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let point = public_key(&e, 7);
        register_key(&e, 1, &point, &prove(&e, 1, &point, 7, 3));
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3301)")]
fn get_unknown_id_panics() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let _ = get_key(&e, 42);
    });
}

// ################## PROOF OF POSSESSION ##################

#[test]
fn verify_key_possession_accepts_full_width_secret() {
    // The secret of the `pvk_from_vk.json` vector, a 254-bit scalar.
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let k = ArkScalar::from_be_bytes_mod_order(&[
            0x20, 0x8f, 0xbd, 0xb7, 0x0d, 0x2f, 0xaa, 0xcf, 0x04, 0xf9, 0x87, 0xb5, 0x4f, 0x12,
            0xae, 0xea, 0xeb, 0x43, 0x2a, 0xcc, 0x29, 0xd6, 0x50, 0xc8, 0x6c, 0xe0, 0xf6, 0x27,
            0x5b, 0x95, 0x8e, 0xb8,
        ]);
        let n = ArkScalar::from_be_bytes_mod_order(&[0xc3; 32]);
        let point = encode_point(&e, &(ark_h() * k).into_affine());
        let nonce_point = encode_point(&e, &(ark_h() * n).into_affine());
        let c = possession_challenge(&e, 3, &point, &nonce_point);
        let s = n + ArkScalar::from_be_bytes_mod_order(&c.to_array()) * k;

        verify_key_possession(&e, 3, &point, &KeyPossessionProof { c, s: encode_scalar(&e, s) });
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3302)")]
fn verify_key_possession_rejects_forged_identity_proof() {
    // For `K = O` the term `c·K` vanishes, so `R' = s·H` for any `s`, and
    // hashing that `R'` yields a proof nobody needed a secret for. The helper
    // refuses it without the caller running `validate_point` first.
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let identity = BytesN::from_array(&e, &[0u8; 64]);
        let s = encode_scalar(&e, ArkScalar::from(5u64));
        let nonce_point = encode_point(&e, &(ark_h() * ArkScalar::from(5u64)).into_affine());
        let c = possession_challenge(&e, 1, &identity, &nonce_point);
        let h = BytesN::from_array(&e, &GENERATOR_H);
        let recomputed = Grumpkin::double_scalar_mul(&e, &h, &s, &Grumpkin::neg(&e, &identity), &c);
        assert_eq!(recomputed, nonce_point);

        verify_key_possession(&e, 1, &identity, &KeyPossessionProof { c, s });
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3303)")]
fn verify_key_possession_rejects_off_curve_point() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        // (1, 2) is canonical but off the curve: the helper reports it as the
        // registry does, not as a point arithmetic failure.
        let mut buf = [0u8; 64];
        buf[31] = 1;
        buf[63] = 2;
        let proof = prove(&e, 1, &public_key(&e, 7), 7, 3);

        verify_key_possession(&e, 1, &BytesN::from_array(&e, &buf), &proof);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3304)")]
fn register_with_wrong_challenge_panics() {
    let e = Env::default();
    e.mock_all_auths();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let point = public_key(&e, 7);
        let mut proof = prove(&e, 1, &point, 7, 3);
        let mut c = proof.c.to_array();
        c[31] ^= 1;
        proof.c = BytesN::from_array(&e, &c);

        bind_auditor(&e, 1, &Address::generate(&e));
        register_key(&e, 1, &point, &proof);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3304)")]
fn register_with_wrong_response_panics() {
    let e = Env::default();
    e.mock_all_auths();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let point = public_key(&e, 7);
        let mut proof = prove(&e, 1, &point, 7, 3);
        let mut s = proof.s.to_array();
        s[31] ^= 1;
        proof.s = BytesN::from_array(&e, &s);

        bind_auditor(&e, 1, &Address::generate(&e));
        register_key(&e, 1, &point, &proof);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3304)")]
fn register_with_non_canonical_response_panics() {
    // `s + q` is the same residue, so without the range check the proof would
    // verify under a second encoding.
    let e = Env::default();
    e.mock_all_auths();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let point = public_key(&e, 7);
        let mut proof = prove(&e, 1, &point, 7, 3);
        proof.s = BytesN::from_array(&e, &add_order(&proof.s));

        bind_auditor(&e, 1, &Address::generate(&e));
        register_key(&e, 1, &point, &proof);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3304)")]
fn proof_for_another_auditor_id_panics() {
    let e = Env::default();
    e.mock_all_auths();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let point = public_key(&e, 7);
        let proof = prove(&e, 2, &point, 7, 3);

        bind_auditor(&e, 1, &Address::generate(&e));
        register_key(&e, 1, &point, &proof);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3304)")]
fn proof_for_another_registry_panics() {
    let e = Env::default();
    e.mock_all_auths();
    let address = e.register(MockContract, ());
    let other_registry = e.register(MockContract, ());

    let point = e.as_contract(&address, || public_key(&e, 7));
    let proof = e.as_contract(&other_registry, || prove(&e, 1, &point, 7, 3));

    e.as_contract(&address, || {
        bind_auditor(&e, 1, &Address::generate(&e));
        register_key(&e, 1, &point, &proof);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3304)")]
fn copied_public_key_panics() {
    // The registrant copies a key another party registered and proves with a
    // secret of its own.
    let e = Env::default();
    e.mock_all_auths();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let (_, victim_key) = bind_and_register(&e, 1, 7);
        let proof = prove(&e, 2, &victim_key, 99, 3);

        bind_auditor(&e, 2, &Address::generate(&e));
        register_key(&e, 2, &victim_key, &proof);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3304)")]
fn key_derived_from_public_key_panics() {
    // `K = t·PVK` with `t` public: the registrant knows `t` but not the
    // viewing key behind `PVK`, so it cannot open `K`.
    let e = Env::default();
    e.mock_all_auths();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let pvk = public_key(&e, 0xdead);
        let t = 5u64;
        let derived = Grumpkin::mul(&e, &pvk, u128::from(t));
        let proof = prove(&e, 1, &derived, t, 3);

        bind_auditor(&e, 1, &Address::generate(&e));
        register_key(&e, 1, &derived, &proof);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3304)")]
fn key_without_known_secret_panics() {
    // `G` is on the curve, but nobody knows its discrete logarithm to `H`.
    let e = Env::default();
    e.mock_all_auths();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let point = BytesN::from_array(&e, &GRUMPKIN_G_BYTES);
        let proof = prove(&e, 1, &point, 1, 3);

        bind_auditor(&e, 1, &Address::generate(&e));
        register_key(&e, 1, &point, &proof);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3302)")]
fn register_identity_point_panics() {
    let e = Env::default();
    e.mock_all_auths();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let point = BytesN::from_array(&e, &[0u8; 64]);
        let proof = prove(&e, 1, &public_key(&e, 7), 7, 3);

        bind_auditor(&e, 1, &Address::generate(&e));
        register_key(&e, 1, &point, &proof);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3303)")]
fn register_off_curve_point_panics() {
    let e = Env::default();
    e.mock_all_auths();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        // (1, 2) is canonical but `2² ≠ 1³ - 17 (mod r)`, so it is off the
        // Grumpkin curve.
        let mut buf = [0u8; 64];
        buf[31] = 1;
        buf[63] = 2;
        let proof = prove(&e, 1, &public_key(&e, 7), 7, 3);

        bind_auditor(&e, 1, &Address::generate(&e));
        register_key(&e, 1, &BytesN::from_array(&e, &buf), &proof);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3303)")]
fn register_non_canonical_x_panics() {
    let e = Env::default();
    e.mock_all_auths();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        // `x = r` is the smallest non-canonical encoding; the Grumpkin
        // validator rejects it as off-curve to keep byte equality sound.
        let mut buf = [0u8; 64];
        buf[..32].copy_from_slice(&[
            0x30, 0x64, 0x4e, 0x72, 0xe1, 0x31, 0xa0, 0x29, 0xb8, 0x50, 0x45, 0xb6, 0x81, 0x81,
            0x58, 0x5d, 0x28, 0x33, 0xe8, 0x48, 0x79, 0xb9, 0x70, 0x91, 0x43, 0xe1, 0xf5, 0x93,
            0xf0, 0x00, 0x00, 0x01,
        ]);
        buf[63] = 1;
        let proof = prove(&e, 1, &public_key(&e, 7), 7, 3);

        bind_auditor(&e, 1, &Address::generate(&e));
        register_key(&e, 1, &BytesN::from_array(&e, &buf), &proof);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3303)")]
fn register_non_canonical_y_panics() {
    let e = Env::default();
    e.mock_all_auths();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let mut buf = [0u8; 64];
        buf[31] = 1;
        // `y = 2^256 - 1` is well above `r`.
        for byte in &mut buf[32..] {
            *byte = 0xff;
        }
        let proof = prove(&e, 1, &public_key(&e, 7), 7, 3);

        bind_auditor(&e, 1, &Address::generate(&e));
        register_key(&e, 1, &BytesN::from_array(&e, &buf), &proof);
    });
}

// ################## ROTATION ##################

#[test]
fn rotate_key_replaces_in_place() {
    let e = Env::default();
    e.mock_all_auths();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let (_, old) = bind_and_register(&e, 1, 7);
        let new = public_key(&e, 8);
        rotate_key(&e, 1, &new, &prove(&e, 1, &new, 8, 4));

        assert_eq!(get_key(&e, 1), new);
        // AuditorBound, AuditorRegistered, AuditorRotated.
        let events = e.events().all();
        assert_eq!(events.events().len(), 3);
        assert_eq!(
            events.events().get(2).unwrap(),
            &AuditorRotated { auditor_id: 1, old_point: old, new_point: new }.to_xdr(&e, &address)
        );
    });
}

#[test]
#[should_panic(expected = "Error(Auth, InvalidAction)")]
fn rotate_without_auditor_auth_panics() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        write_legacy_key(&e, 1, &public_key(&e, 7));
        bind_auditor(&e, 1, &Address::generate(&e));

        let new = public_key(&e, 8);
        rotate_key(&e, 1, &new, &prove(&e, 1, &new, 8, 4));
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3304)")]
fn rotate_with_proof_for_old_key_panics() {
    let e = Env::default();
    e.mock_all_auths();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let (_, old) = bind_and_register(&e, 1, 7);
        let new = public_key(&e, 8);
        rotate_key(&e, 1, &new, &prove(&e, 1, &old, 7, 4));
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3301)")]
fn rotate_unknown_id_panics() {
    let e = Env::default();
    e.mock_all_auths();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let point = public_key(&e, 7);
        rotate_key(&e, 7, &point, &prove(&e, 7, &point, 7, 3));
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3302)")]
fn rotate_to_identity_point_panics() {
    let e = Env::default();
    e.mock_all_auths();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        let (_, old) = bind_and_register(&e, 1, 7);
        rotate_key(&e, 1, &BytesN::from_array(&e, &[0u8; 64]), &prove(&e, 1, &old, 7, 4));
    });
}

// ################## MIGRATION ##################

/// Writes a key the way a registry built before the binding did: under
/// `Key(auditor_id)`, with no auditor.
fn write_legacy_key(e: &Env, auditor_id: u32, point: &BytesN<64>) {
    e.storage().persistent().set(&AuditorStorageKey::Key(auditor_id), point);
}

#[test]
fn legacy_key_is_served_until_bound_then_rotates() {
    let e = Env::default();
    e.mock_all_auths();
    let address = e.register(MockContract, ());
    let auditor = Address::generate(&e);

    e.as_contract(&address, || {
        let legacy = BytesN::from_array(&e, &GRUMPKIN_G_BYTES);
        write_legacy_key(&e, 4, &legacy);
        assert_eq!(get_key(&e, 4), legacy);
        assert_eq!(get_auditor(&e, 4), None);

        bind_auditor(&e, 4, &auditor);
        assert_eq!(get_key(&e, 4), legacy);

        let new = public_key(&e, 21);
        rotate_key(&e, 4, &new, &prove(&e, 4, &new, 21, 5));
        assert_eq!(get_key(&e, 4), new);
        assert_eq!(get_auditor(&e, 4), Some(auditor.clone()));
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3306)")]
fn legacy_key_cannot_rotate_before_binding() {
    let e = Env::default();
    e.mock_all_auths();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        write_legacy_key(&e, 4, &BytesN::from_array(&e, &GRUMPKIN_G_BYTES));
        let new = public_key(&e, 21);
        rotate_key(&e, 4, &new, &prove(&e, 4, &new, 21, 5));
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #3305)")]
fn legacy_key_binds_once() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        write_legacy_key(&e, 4, &BytesN::from_array(&e, &GRUMPKIN_G_BYTES));
        bind_auditor(&e, 4, &Address::generate(&e));
        bind_auditor(&e, 4, &Address::generate(&e));
    });
}

// ################## VALIDATION ##################

#[test]
fn validate_point_accepts_generator() {
    let e = Env::default();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        validate_point(&e, &BytesN::from_array(&e, &GRUMPKIN_G_BYTES));
        validate_point(&e, &BytesN::from_array(&e, &GENERATOR_H));
    });
}

#[test]
fn storage_key_round_trip() {
    let e = Env::default();
    e.mock_all_auths();
    let address = e.register(MockContract, ());

    e.as_contract(&address, || {
        // Direct reads by storage key match the values the getters return.
        let (auditor, point) = bind_and_register(&e, 9, 7);

        let stored: BytesN<64> = e.storage().persistent().get(&AuditorStorageKey::Key(9)).unwrap();
        assert_eq!(stored, point);
        let owner: Address = e.storage().persistent().get(&AuditorStorageKey::Auditor(9)).unwrap();
        assert_eq!(owner, auditor);
    });
}
