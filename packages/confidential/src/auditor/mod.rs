//! # Auditor Key Registry
//!
//! Stores Grumpkin public keys used by the confidential token to
//! produce auditor ECDH ciphertexts. Each key is indexed by a `u32`
//! `auditor_id` and a single deployment can serve multiple confidential tokens.
//!
//! ## Why a Separate Contract
//!
//! Auditor keys are referenced by the confidential token on every operation
//! that produces an auditor ciphertext (withdraw, transfer, spender transfer,
//! set spender). Keeping them in a separate registry allows:
//!
//! - **Reuse**: one registry can serve many confidential tokens;
//! - **Lifecycle**: registration and rotation can evolve (e.g. versioned keys,
//!   activation ledgers) without redeploying the confidential token;
//! - **Isolation**: binding ids (the registry operator) and managing keys (the
//!   bound auditors) are privileges distinct from token admin powers.
//!
//! ## Ownership
//!
//! An account's `auditor_id` is fixed at registration, so whoever controls the
//! key under that id reads the account's auditor ciphertexts and holds the
//! auditor half of a clawback. The registry therefore splits the two powers:
//!
//! - the registry operator creates an id by binding it to the auditor's
//!   [`Address`] ([`ConfidentialAuditor::bind_auditor`]), once;
//! - only that address registers and rotates the key under the id
//!   ([`ConfidentialAuditor::register_key`],
//!   [`ConfidentialAuditor::rotate_key`]), so the operator cannot take over the
//!   accounts bound to it.
//!
//! The binding is permanent. Ids registered by a registry that predates it
//! hold a key and no auditor; binding one, to an address the operator
//! chooses, is the one-time migration that gives it an owner
//! (`docs/protocol/auditing.md#auditor-key-management-and-rotation`).
//!
//! ## Point Encoding
//!
//! Keys are Grumpkin affine points encoded as [`BytesN<64>`], with the first
//! 32 bytes holding the `x` coordinate and the last 32 bytes holding the `y`
//! coordinate, each in big-endian byte order. Both coordinates live in the
//! Grumpkin coordinate field `F_r`, which coincides with the BN254 scalar
//! field. The identity point is `(0, 0)`.
//!
//! ## Validation
//!
//! The key write paths, `register_key` and `rotate_key`, run the same checks,
//! delegated to [`stellar_contract_utils::crypto::grumpkin::Grumpkin`]:
//!
//! 1. **Not identity**: `(x, y) ≠ (0, 0)`. The identity is a valid group
//!    element, but using it as a public key would make every auditor ECDH
//!    ciphertext trivially decryptable, since the salt is public on-chain.
//! 2. **Canonical + on curve**: each coordinate is a canonical 32-byte
//!    representative (`< r`) and `(x, y)` satisfies `y² ≡ x³ - 17 (mod r)`
//!    (Grumpkin: `a = 0`, `b = -17`). The two checks are fused because the
//!    underlying validator rejects non-canonical encodings to keep byte
//!    equality on validated points sound.
//! 3. **Proof of possession**: a Schnorr proof that the registrant knows `k`
//!    with `K = k·H` ([`storage::verify_key_possession`],
//!    `docs/protocol/auditing.md#key-proof-of-possession`). It rejects keys the
//!    registrant cannot open: copies of another party's public key, points
//!    derived from public data, and points nobody knows the secret of, which
//!    would silently switch auditing off and make clawback unprovable. It does
//!    not stop a registrant who knowingly registers a key another party can
//!    open; that party can prove it, and doing so appoints it as the auditor.

pub mod storage;

#[cfg(test)]
mod test;

use soroban_sdk::{contracterror, contractevent, contracttrait, Address, BytesN, Env};
pub use storage::{
    bind_auditor, get_auditor, get_key, possession_challenge, register_key, rotate_key,
    verify_key_possession, AuditorStorageKey, KeyPossessionProof,
};

/// Trait for managing Grumpkin auditor public keys used by the confidential
/// token.
///
/// The confidential token queries [`ConfidentialAuditor::get_key`] on every
/// operation that produces an auditor ciphertext (withdraw, transfer, spender
/// transfer, set spender). [`ConfidentialAuditor::bind_auditor`] is a
/// privileged operation expected to be gated by the implementor's
/// access-control scheme; [`ConfidentialAuditor::register_key`] and
/// [`ConfidentialAuditor::rotate_key`] are authorized by the auditor bound to
/// the id.
#[contracttrait]
pub trait ConfidentialAuditor {
    /// Binds `auditor_id` to the address allowed to register and rotate its
    /// key.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `auditor_id` - The identifier to bind.
    /// * `auditor` - The address that will own the key under `auditor_id`.
    /// * `operator` - The address authorizing the invocation.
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
    /// No default implementation is provided because this is a privileged
    /// operation that requires custom access control. Access control should be
    /// enforced on `operator` before calling [`storage::bind_auditor`] for the
    /// implementation.
    fn bind_auditor(e: &Env, auditor_id: u32, auditor: Address, operator: Address);

    /// Registers the first Grumpkin public key under `auditor_id`. Requires
    /// the authorization of the auditor bound to the id.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `auditor_id` - The identifier to register the key under.
    /// * `point` - The Grumpkin public key, encoded as 32 bytes of `x` followed
    ///   by 32 bytes of `y` (big-endian).
    /// * `proof` - Proof that the auditor knows the secret key of `point`.
    ///
    /// # Errors
    ///
    /// * [`AuditorError::AuditorAlreadyRegistered`] - When a key is already
    ///   registered under `auditor_id`.
    /// * [`AuditorError::AuditorNotBound`] - When `auditor_id` has no bound
    ///   auditor.
    /// * [`AuditorError::IdentityPoint`] - When the point is the identity.
    /// * [`AuditorError::PointNotOnCurve`] - When the point is non-canonical or
    ///   does not satisfy the Grumpkin curve equation.
    /// * [`AuditorError::InvalidProof`] - When `proof` does not verify.
    ///
    /// # Events
    ///
    /// * topics - `["auditor_registered", auditor_id: u32]`
    /// * data - `[point: BytesN<64>]`
    fn register_key(e: &Env, auditor_id: u32, point: BytesN<64>, proof: KeyPossessionProof) {
        storage::register_key(e, auditor_id, &point, &proof);
    }

    /// Replaces the Grumpkin public key registered under `auditor_id`.
    /// Requires the authorization of the auditor bound to the id.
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
    /// * [`AuditorError::IdentityPoint`] - When the point is the identity.
    /// * [`AuditorError::PointNotOnCurve`] - When the point is non-canonical or
    ///   does not satisfy the Grumpkin curve equation.
    /// * [`AuditorError::InvalidProof`] - When `proof` does not verify.
    ///
    /// # Events
    ///
    /// * topics - `["auditor_rotated", auditor_id: u32]`
    /// * data - `[old_point: BytesN<64>, new_point: BytesN<64>]`
    fn rotate_key(e: &Env, auditor_id: u32, new_point: BytesN<64>, proof: KeyPossessionProof) {
        storage::rotate_key(e, auditor_id, &new_point, &proof);
    }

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
    fn get_key(e: &Env, auditor_id: u32) -> BytesN<64> {
        storage::get_key(e, auditor_id)
    }

    /// Returns the auditor bound to `auditor_id`, or `None` if the id is not
    /// bound.
    ///
    /// # Arguments
    ///
    /// * `e` - Access to the Soroban environment.
    /// * `auditor_id` - The identifier whose auditor is requested.
    fn get_auditor(e: &Env, auditor_id: u32) -> Option<Address> {
        storage::get_auditor(e, auditor_id)
    }
}

// ################## ERRORS ##################

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum AuditorError {
    /// Indicates a key is already registered under `auditor_id`.
    AuditorAlreadyRegistered = 3300,
    /// Indicates no key is registered under `auditor_id`.
    AuditorNotRegistered = 3301,
    /// Indicates the point is the identity `(0, 0)`, which is forbidden as an
    /// auditor public key.
    IdentityPoint = 3302,
    /// Indicates the point is non-canonical or does not satisfy
    /// `y² ≡ x³ - 17 (mod r)`.
    PointNotOnCurve = 3303,
    /// Indicates the proof of possession of the key does not verify.
    InvalidProof = 3304,
    /// Indicates `auditor_id` is already bound to an auditor.
    AuditorAlreadyBound = 3305,
    /// Indicates `auditor_id` is not bound to an auditor.
    AuditorNotBound = 3306,
}

// ################## CONSTANTS ##################

const DAY_IN_LEDGERS: u32 = 17280;
pub const AUDITOR_KEY_EXTEND_AMOUNT: u32 = 30 * DAY_IN_LEDGERS;
pub const AUDITOR_KEY_TTL_THRESHOLD: u32 = AUDITOR_KEY_EXTEND_AMOUNT - DAY_IN_LEDGERS;

/// Domain-separation tag that opens the challenge preimage of a
/// [`KeyPossessionProof`]
/// (`docs/protocol/domain-separators.md#byte-string-tags`).
pub const KEY_POSSESSION_TAG: &[u8] = b"openzeppelin/confidential-token/v1:auditor-key-possession";

// ################## EVENTS ##################

/// Event emitted when an `auditor_id` is bound to its auditor.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AuditorBound {
    #[topic]
    pub auditor_id: u32,
    pub auditor: Address,
}

/// Emits an event indicating an `auditor_id` has been bound to its auditor.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `auditor_id` - The identifier that was bound.
/// * `auditor` - The address that owns the key under `auditor_id`.
pub fn emit_auditor_bound(e: &Env, auditor_id: u32, auditor: &Address) {
    AuditorBound { auditor_id, auditor: auditor.clone() }.publish(e);
}

/// Event emitted when a new auditor key is registered.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AuditorRegistered {
    #[topic]
    pub auditor_id: u32,
    pub point: BytesN<64>,
}

/// Emits an event indicating an auditor key has been registered.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `auditor_id` - The identifier the key was registered under.
/// * `point` - The Grumpkin public key.
pub fn emit_auditor_registered(e: &Env, auditor_id: u32, point: &BytesN<64>) {
    AuditorRegistered { auditor_id, point: point.clone() }.publish(e);
}

/// Event emitted when an auditor key is rotated.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AuditorRotated {
    #[topic]
    pub auditor_id: u32,
    pub old_point: BytesN<64>,
    pub new_point: BytesN<64>,
}

/// Emits an event indicating an auditor key has been rotated.
///
/// # Arguments
///
/// * `e` - Access to the Soroban environment.
/// * `auditor_id` - The identifier whose key was rotated.
/// * `old_point` - The previously registered key.
/// * `new_point` - The newly registered key.
pub fn emit_auditor_rotated(
    e: &Env,
    auditor_id: u32,
    old_point: &BytesN<64>,
    new_point: &BytesN<64>,
) {
    AuditorRotated { auditor_id, old_point: old_point.clone(), new_point: new_point.clone() }
        .publish(e);
}
