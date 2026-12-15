extern crate std;

use ark_ec::{AffineRepr, CurveGroup};
use ark_ff::{BigInteger, PrimeField};
use ark_grumpkin::{Affine as ArkPoint, Fq as ArkCoord, Fr as ArkScalar};
use soroban_sdk::{
    testutils::{Address as _, AuthorizedFunction, AuthorizedInvocation, MockAuth, MockAuthInvoke},
    Address, BytesN, Env, IntoVal, Symbol,
};
use stellar_confidential::{
    auditor::{possession_challenge, KeyPossessionProof},
    GENERATOR_H,
};

use crate::contract::{ConfidentialAuditorContract, ConfidentialAuditorContractClient};

struct Setup<'a> {
    e: Env,
    client: ConfidentialAuditorContractClient<'a>,
    manager: Address,
    auditor: Address,
}

fn setup<'a>() -> Setup<'a> {
    let e = Env::default();
    let admin = Address::generate(&e);
    let manager = Address::generate(&e);
    let auditor = Address::generate(&e);
    let address = e.register(ConfidentialAuditorContract, (&admin, &manager));
    let client = ConfidentialAuditorContractClient::new(&e, &address);
    Setup { e, client, manager, auditor }
}

fn h() -> ArkPoint {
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

/// The public key `k·H`.
fn public_key(e: &Env, k: u64) -> BytesN<64> {
    encode_point(e, &(h() * ArkScalar::from(k)).into_affine())
}

/// What an auditor client produces: a proof that it knows `k` for `k·H`,
/// bound to this registry and `auditor_id`.
fn prove(s: &Setup, auditor_id: u32, k: u64, n: u64) -> KeyPossessionProof {
    let e = &s.e;
    let point = public_key(e, k);
    let nonce_point = encode_point(e, &(h() * ArkScalar::from(n)).into_affine());
    let c = e.as_contract(&s.client.address, || {
        possession_challenge(e, auditor_id, &point, &nonce_point)
    });
    let response =
        ArkScalar::from(n) + ArkScalar::from_be_bytes_mod_order(&c.to_array()) * ArkScalar::from(k);
    let mut s_bytes = [0u8; 32];
    s_bytes.copy_from_slice(&response.into_bigint().to_bytes_be());
    KeyPossessionProof { c, s: BytesN::from_array(e, &s_bytes) }
}

/// Binds `auditor_id` to `s.auditor` and registers `k·H` under it.
fn bind_and_register(s: &Setup, auditor_id: u32, k: u64) -> BytesN<64> {
    let point = public_key(&s.e, k);
    s.client.bind_auditor(&auditor_id, &s.auditor, &s.manager);
    s.client.register_key(&auditor_id, &point, &prove(s, auditor_id, k, 100 + k));
    point
}

#[test]
fn bind_register_and_get_key_works() {
    let s = setup();
    s.e.mock_all_auths();

    let point = public_key(&s.e, 7);
    let proof = prove(&s, 1, 7, 3);
    s.client.bind_auditor(&1u32, &s.auditor, &s.manager);
    s.client.register_key(&1u32, &point, &proof);

    // The key is authorized by the auditor alone, over the exact key and proof.
    assert_eq!(
        s.e.auths(),
        std::vec![(
            s.auditor.clone(),
            AuthorizedInvocation {
                function: AuthorizedFunction::Contract((
                    s.client.address.clone(),
                    Symbol::new(&s.e, "register_key"),
                    (1u32, point.clone(), proof).into_val(&s.e),
                )),
                sub_invocations: std::vec![],
            }
        )]
    );
    assert_eq!(s.client.get_key(&1u32), point);
    assert_eq!(s.client.get_auditor(&1u32), Some(s.auditor.clone()));
}

#[test]
fn rotate_key_works() {
    let s = setup();
    s.e.mock_all_auths();

    bind_and_register(&s, 1, 7);
    let new = public_key(&s.e, 8);
    s.client.rotate_key(&1u32, &new, &prove(&s, 1, 8, 4));

    assert_eq!(s.e.auths().len(), 1);
    assert_eq!(s.e.auths()[0].0, s.auditor);
    assert_eq!(s.client.get_key(&1u32), new);
}

#[test]
#[should_panic(expected = "Error(Auth, InvalidAction)")]
fn manager_cannot_rotate_auditor_key() {
    // The takeover the binding closes: a manager that rotates an id's key
    // becomes the auditor of every account bound to it. It has a valid proof
    // for its own key, but not the auditor's authorization.
    let s = setup();
    s.e.mock_all_auths();
    bind_and_register(&s, 1, 7);

    let manager_key = public_key(&s.e, 666);
    let proof = prove(&s, 1, 666, 5);
    s.client
        .mock_auths(&[MockAuth {
            address: &s.manager,
            invoke: &MockAuthInvoke {
                contract: &s.client.address,
                fn_name: "rotate_key",
                args: (1u32, manager_key.clone(), proof.clone()).into_val(&s.e),
                sub_invokes: &[],
            },
        }])
        .rotate_key(&1u32, &manager_key, &proof);
}

#[test]
#[should_panic(expected = "Error(Auth, InvalidAction)")]
fn manager_cannot_register_key_for_auditor() {
    let s = setup();
    s.e.mock_all_auths();
    s.client.bind_auditor(&1u32, &s.auditor, &s.manager);

    let point = public_key(&s.e, 7);
    let proof = prove(&s, 1, 7, 3);
    s.client
        .mock_auths(&[MockAuth {
            address: &s.manager,
            invoke: &MockAuthInvoke {
                contract: &s.client.address,
                fn_name: "register_key",
                args: (1u32, point.clone(), proof.clone()).into_val(&s.e),
                sub_invokes: &[],
            },
        }])
        .register_key(&1u32, &point, &proof);
}

#[test]
#[should_panic(expected = "Error(Contract, #2000)")]
fn bind_by_non_manager_panics() {
    let s = setup();
    s.e.mock_all_auths();
    let stranger = Address::generate(&s.e);

    s.client.bind_auditor(&1u32, &s.auditor, &stranger);
}

#[test]
#[should_panic(expected = "Error(Contract, #3305)")]
fn bind_twice_panics() {
    let s = setup();
    s.e.mock_all_auths();

    s.client.bind_auditor(&1u32, &s.auditor, &s.manager);
    s.client.bind_auditor(&1u32, &s.manager, &s.manager);
}

#[test]
#[should_panic(expected = "Error(Contract, #3306)")]
fn register_unbound_id_panics() {
    let s = setup();
    s.e.mock_all_auths();

    s.client.register_key(&1u32, &public_key(&s.e, 7), &prove(&s, 1, 7, 3));
}

#[test]
#[should_panic(expected = "Error(Contract, #3300)")]
fn register_duplicate_id_panics() {
    let s = setup();
    s.e.mock_all_auths();

    bind_and_register(&s, 1, 7);
    s.client.register_key(&1u32, &public_key(&s.e, 8), &prove(&s, 1, 8, 4));
}

#[test]
#[should_panic(expected = "Error(Contract, #3304)")]
fn register_with_invalid_proof_panics() {
    let s = setup();
    s.e.mock_all_auths();
    s.client.bind_auditor(&1u32, &s.auditor, &s.manager);

    // A proof for another key: the registrant does not know the secret of the
    // key it submits.
    s.client.register_key(&1u32, &public_key(&s.e, 7), &prove(&s, 1, 8, 3));
}

#[test]
#[should_panic(expected = "Error(Contract, #3301)")]
fn get_unknown_id_panics() {
    let s = setup();

    s.client.get_key(&42u32);
}

#[test]
#[should_panic(expected = "Error(Contract, #3301)")]
fn rotate_unknown_id_panics() {
    let s = setup();
    s.e.mock_all_auths();

    s.client.rotate_key(&7u32, &public_key(&s.e, 7), &prove(&s, 7, 7, 3));
}

#[test]
#[should_panic(expected = "Error(Contract, #3302)")]
fn register_identity_panics() {
    let s = setup();
    s.e.mock_all_auths();
    s.client.bind_auditor(&1u32, &s.auditor, &s.manager);

    s.client.register_key(&1u32, &BytesN::from_array(&s.e, &[0u8; 64]), &prove(&s, 1, 7, 3));
}

#[test]
#[should_panic(expected = "Error(Contract, #3303)")]
fn register_off_curve_panics() {
    let s = setup();
    s.e.mock_all_auths();
    s.client.bind_auditor(&1u32, &s.auditor, &s.manager);

    // (1, 2) is canonical but `2² ≠ 1³ - 17 (mod r)`.
    let mut buf = [0u8; 64];
    buf[31] = 1;
    buf[63] = 2;

    s.client.register_key(&1u32, &BytesN::from_array(&s.e, &buf), &prove(&s, 1, 7, 3));
}

#[test]
#[should_panic(expected = "Error(Contract, #3303)")]
fn register_non_canonical_panics() {
    let s = setup();
    s.e.mock_all_auths();
    s.client.bind_auditor(&1u32, &s.auditor, &s.manager);

    let mut buf = [0u8; 64];
    // Set y = 0xFF...FF, which exceeds the Grumpkin coordinate modulus.
    for byte in &mut buf[32..] {
        *byte = 0xff;
    }
    // Ensure x is non-zero so we hit the non-canonical branch, not identity.
    buf[31] = 1;

    s.client.register_key(&1u32, &BytesN::from_array(&s.e, &buf), &prove(&s, 1, 7, 3));
}

#[test]
fn register_n_keys_round_trip() {
    let s = setup();
    s.e.mock_all_auths();

    // Register 5 distinct keys; every get_key must return the key that was
    // registered under its id.
    let points: std::vec::Vec<BytesN<64>> =
        (0..5u32).map(|i| bind_and_register(&s, i, 11 + u64::from(i))).collect();

    for (i, point) in points.iter().enumerate() {
        assert_eq!(s.client.get_key(&(i as u32)), *point);
    }
}

#[test]
fn proof_verification_fits_the_instruction_budget() {
    // The SDK enforces the Mainnet per-transaction limits on every test
    // invocation; this pins the margin. Native contracts are not charged for
    // guest Wasm execution, so the deployed contract costs more than the
    // figure measured here.
    let s = setup();
    s.e.mock_all_auths();
    s.client.bind_auditor(&1u32, &s.auditor, &s.manager);

    let point = public_key(&s.e, 7);
    let proof = prove(&s, 1, 7, 3);
    s.client.register_key(&1u32, &point, &proof);

    let resources = s.e.cost_estimate().resources();
    let limits = stellar_test_utils::mainnet_limits();
    let headroom = i64::from(stellar_test_utils::LIBRARY_HEADROOM_PERCENT);
    assert!(resources.instructions * 100 <= limits.instructions * headroom);
    assert!(resources.mem_bytes * 100 <= limits.mem_bytes * headroom);
}
