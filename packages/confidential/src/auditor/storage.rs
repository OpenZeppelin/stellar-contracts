use soroban_sdk::{contracttype, panic_with_error, Address, Bytes, BytesN, Env, TryFromVal, Val};
use stellar_contract_utils::crypto::grumpkin::Grumpkin;

use crate::{
    auditor::{
        emit_auditor_bound, emit_auditor_registered, emit_auditor_rotated, AuditorError,
        AUDITOR_KEY_EXTEND_AMOUNT, AUDITOR_KEY_TTL_THRESHOLD, KEY_POSSESSION_TAG,
    },
    GENERATOR_H,
};

/// Storage keys for the auditor registry.
#[contracttype]
pub enum AuditorStorageKey {
    /// Maps `auditor_id` to its Grumpkin public key encoded as `(x, y)`.
    Key(u32),
    /// Maps `auditor_id` to the address allowed to register and rotate its
    /// key.
    Auditor(u32),
}

/// Schnorr proof that the auditor knows the secret key `k` of a key
/// `K = k·H`, bound to this registry, the `auditor_id` and `K`.
///
/// The prover samples a fresh nonzero nonce `n`, uniform modulo the Grumpkin
/// group order `q` (drawing it below `r`, as auditor clients draw the key, is
/// statistically indistinguishable), and computes `R = n·H`, the challenge
/// `c = possession_challenge(auditor_id, K, R)` and the response
/// `s = n + c·k mod q`, reading `c` as a 256-bit big-endian integer. Reusing
/// a nonce across two challenges reveals `k`.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct KeyPossessionProof {
    /// The challenge, a SHA-256 digest ([`possession_challenge`]).
    pub c: BytesN<32>,
    /// The response, a canonical big-endian Grumpkin scalar.
    pub s: BytesN<32>,
}

// ################## QUERY STATE ##################

/// Returns the Grumpkin public key registered under `auditor_id`.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `auditor_id` - The identifier of the auditor whose key is requested.
///
/// # Errors
///
/// * [`AuditorError::AuditorNotRegistered`] - When `auditor_id` has no
///   registered key.
pub fn get_key(e: &Env, auditor_id: u32) -> BytesN<64> {
    get_persistent_entry(e, &AuditorStorageKey::Key(auditor_id))
        .unwrap_or_else(|| panic_with_error!(e, AuditorError::AuditorNotRegistered))
}

/// Returns the auditor bound to `auditor_id`, or `None` if the id is not
/// bound.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `auditor_id` - The identifier whose auditor is requested.
pub fn get_auditor(e: &Env, auditor_id: u32) -> Option<Address> {
    get_persistent_entry(e, &AuditorStorageKey::Auditor(auditor_id))
}

// ################## CHANGE STATE ##################

/// Binds `auditor_id` to the address allowed to register and rotate its key.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `auditor_id` - The identifier to bind.
/// * `auditor` - The address that will own the key under `auditor_id`.
///
/// # Errors
///
/// * [`AuditorError::AuditorAlreadyBound`] - When `auditor_id` is already
///   bound.
///
/// # Events
///
/// * topics - `["auditor_bound", auditor_id: u32]`
/// * data - `[auditor: Address]`
///
/// # Notes
///
/// An id is bound once and the binding cannot change. Binding an id that
/// already holds a key, registered before the registry required an owner, is
/// the one-time migration that gives the key an owner; until then the key
/// keeps serving reads and cannot be rotated.
///
/// # Security Warning
///
/// **IMPORTANT**: This function bypasses authorization checks and should
/// only be used:
/// - During contract initialization/construction
/// - In admin functions that implement their own authorization logic
///
/// Using this function in public-facing methods may create significant
/// security risks as it could allow unauthorized modifications.
pub fn bind_auditor(e: &Env, auditor_id: u32, auditor: &Address) {
    let key = AuditorStorageKey::Auditor(auditor_id);
    if e.storage().persistent().has(&key) {
        panic_with_error!(e, AuditorError::AuditorAlreadyBound);
    }

    e.storage().persistent().set(&key, auditor);
    emit_auditor_bound(e, auditor_id, auditor);
}

/// Registers the first Grumpkin public key under `auditor_id`, authorized by
/// the auditor bound to the id.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `auditor_id` - The identifier to register the key under.
/// * `point` - The Grumpkin public key.
/// * `proof` - Proof that the auditor knows the secret key of `point`.
///
/// # Errors
///
/// * [`AuditorError::AuditorAlreadyRegistered`] - When a key is already
///   registered under `auditor_id`.
/// * [`AuditorError::AuditorNotBound`] - When `auditor_id` has no bound
///   auditor.
/// * refer to [`validate_point`] errors.
/// * refer to [`verify_key_possession`] errors.
///
/// # Events
///
/// * topics - `["auditor_registered", auditor_id: u32]`
/// * data - `[point: BytesN<64>]`
pub fn register_key(e: &Env, auditor_id: u32, point: &BytesN<64>, proof: &KeyPossessionProof) {
    let key = AuditorStorageKey::Key(auditor_id);
    if e.storage().persistent().has(&key) {
        panic_with_error!(e, AuditorError::AuditorAlreadyRegistered);
    }
    require_auditor_auth(e, auditor_id);

    verify_key_possession(e, auditor_id, point, proof);

    e.storage().persistent().set(&key, point);
    emit_auditor_registered(e, auditor_id, point);
}

/// Replaces the Grumpkin public key registered under `auditor_id`, authorized
/// by the auditor bound to the id.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `auditor_id` - The identifier whose key is being rotated.
/// * `new_point` - The new Grumpkin public key.
/// * `proof` - Proof that the auditor knows the secret key of `new_point`.
///
/// # Errors
///
/// * [`AuditorError::AuditorNotRegistered`] - When `auditor_id` has no
///   registered key.
/// * [`AuditorError::AuditorNotBound`] - When `auditor_id` has no bound
///   auditor.
/// * refer to [`validate_point`] errors.
/// * refer to [`verify_key_possession`] errors.
///
/// # Events
///
/// * topics - `["auditor_rotated", auditor_id: u32]`
/// * data - `[old_point: BytesN<64>, new_point: BytesN<64>]`
pub fn rotate_key(e: &Env, auditor_id: u32, new_point: &BytesN<64>, proof: &KeyPossessionProof) {
    let key = AuditorStorageKey::Key(auditor_id);
    let old_point: BytesN<64> = e
        .storage()
        .persistent()
        .get(&key)
        .unwrap_or_else(|| panic_with_error!(e, AuditorError::AuditorNotRegistered));
    require_auditor_auth(e, auditor_id);

    verify_key_possession(e, auditor_id, new_point, proof);

    e.storage().persistent().set(&key, new_point);
    emit_auditor_rotated(e, auditor_id, &old_point, new_point);
}

// ################## LOW-LEVEL HELPERS ##################

/// Validates that `point` is a usable Grumpkin auditor public key.
///
/// The point is rejected when any of the following holds:
///
/// 1. `(x, y) = (0, 0)` (identity, which would make every auditor ECDH
///    ciphertext trivially decryptable);
/// 2. either coordinate is non-canonical (`x ≥ r` or `y ≥ r`), or `(x, y)` does
///    not satisfy `y² ≡ x³ - 17 (mod r)`. The Grumpkin validator fuses these
///    two checks: a non-canonical encoding has multiple bytewise
///    representations of the same logical point, which would defeat any
///    uniqueness check downstream contracts may run against the raw key bytes.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `point` - The candidate Grumpkin public key.
///
/// # Errors
///
/// * [`AuditorError::IdentityPoint`] - When the point is the identity.
/// * [`AuditorError::PointNotOnCurve`] - When the point is non-canonical or
///   does not satisfy the Grumpkin curve equation.
pub fn validate_point(e: &Env, point: &BytesN<64>) {
    if !Grumpkin::is_not_identity(point) {
        panic_with_error!(e, AuditorError::IdentityPoint);
    }
    if !Grumpkin::is_on_curve(e, point) {
        panic_with_error!(e, AuditorError::PointNotOnCurve);
    }
}

/// Verifies a Schnorr proof that the caller knows the secret key `k` of
/// `point = k·H`.
///
/// The point first goes through [`validate_point`], so the function is safe to
/// call on its own: for the identity `c·K` vanishes, and any `s` with
/// `c = possession_challenge(auditor_id, O, s·H)` would pass.
///
/// Recomputes the nonce point `R' = s·H - c·K` with one joint 256-bit
/// multiplication and accepts iff `c` equals
/// [`possession_challenge`]`(auditor_id, K, R')` and `s` is a canonical
/// scalar, which keeps the proof non-malleable
/// (`docs/protocol/auditing.md#key-proof-of-possession`).
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `auditor_id` - The identifier the key is registered under.
/// * `point` - The Grumpkin public key `K`.
/// * `proof` - The proof `(c, s)`.
///
/// # Errors
///
/// * refer to [`validate_point`] errors.
/// * [`AuditorError::InvalidProof`] - When `s` is not a canonical scalar or the
///   recomputed challenge differs from `c`.
pub fn verify_key_possession(
    e: &Env,
    auditor_id: u32,
    point: &BytesN<64>,
    proof: &KeyPossessionProof,
) {
    validate_point(e, point);
    if !Grumpkin::is_canonical_scalar(&proof.s) {
        panic_with_error!(e, AuditorError::InvalidProof);
    }
    let nonce_point = Grumpkin::double_scalar_mul(
        e,
        &BytesN::from_array(e, &GENERATOR_H),
        &proof.s,
        &Grumpkin::neg(e, point),
        &proof.c,
    );
    if possession_challenge(e, auditor_id, point, &nonce_point) != proof.c {
        panic_with_error!(e, AuditorError::InvalidProof);
    }
}

/// Returns the challenge of a [`KeyPossessionProof`]:
///
/// `SHA-256(KEY_POSSESSION_TAG ‖ registry ‖ auditor_id ‖ K ‖ R)`
///
/// where `registry` is the 56-byte strkey of this contract's address,
/// `auditor_id` is 4 bytes big-endian and `K`, `R` are 64-byte point
/// encodings. Every field has a fixed length, so the preimage is unambiguous.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `auditor_id` - The identifier the key is registered under.
/// * `point` - The Grumpkin public key `K`.
/// * `nonce_point` - The prover's nonce point `R`.
pub fn possession_challenge(
    e: &Env,
    auditor_id: u32,
    point: &BytesN<64>,
    nonce_point: &BytesN<64>,
) -> BytesN<32> {
    let mut preimage = Bytes::from_slice(e, KEY_POSSESSION_TAG);
    preimage.append(&e.current_contract_address().to_string().to_bytes());
    preimage.extend_from_array(&auditor_id.to_be_bytes());
    preimage.append(&point.into());
    preimage.append(&nonce_point.into());
    e.crypto().sha256(&preimage).to_bytes()
}

/// Requires the authorization of the auditor bound to `auditor_id`.
///
/// # Errors
///
/// * [`AuditorError::AuditorNotBound`] - When `auditor_id` has no bound
///   auditor.
fn require_auditor_auth(e: &Env, auditor_id: u32) {
    get_auditor(e, auditor_id)
        .unwrap_or_else(|| panic_with_error!(e, AuditorError::AuditorNotBound))
        .require_auth();
}

/// Helper function that tries to retrieve a persistent storage value and
/// extend its TTL if the entry exists.
fn get_persistent_entry<T: TryFromVal<Env, Val>>(e: &Env, key: &AuditorStorageKey) -> Option<T> {
    e.storage().persistent().get::<_, T>(key).inspect(|_| {
        e.storage().persistent().extend_ttl(
            key,
            AUDITOR_KEY_TTL_THRESHOLD,
            AUDITOR_KEY_EXTEND_AMOUNT,
        );
    })
}
