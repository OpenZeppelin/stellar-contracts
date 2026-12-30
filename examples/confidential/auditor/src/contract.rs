//! Confidential Auditor Example Contract.
//!
//! A deployable [`ConfidentialAuditor`] registry. The `manager` role creates
//! auditor ids by binding each one to its auditor's address; from then on only
//! that address registers and rotates the key under the id, each time with a
//! proof that it knows the key's secret. `register_key`, `rotate_key`,
//! `get_key` and `get_auditor` use the trait's default implementations.
//!
//! # Security
//!
//! An account's `auditor_id` is fixed when it registers, so the key under the
//! id decides who reads its auditor ciphertexts and who can produce the
//! auditor half of a clawback. Keeping key changes with the auditor means the
//! `manager` cannot take over the accounts bound to an id it bound to another
//! address, even when it also holds the token's seizure role.

use soroban_sdk::{contract, contractimpl, symbol_short, Address, BytesN, Env, Symbol, Vec};
use stellar_access::access_control::{self as access_control, AccessControl};
use stellar_confidential::auditor::{storage as auditor, ConfidentialAuditor, KeyPossessionProof};
use stellar_macros::only_role;

const MANAGER_ROLE: Symbol = symbol_short!("manager");

#[contract]
pub struct ConfidentialAuditorContract;

#[contractimpl]
impl ConfidentialAuditorContract {
    pub fn __constructor(e: &Env, admin: Address, manager: Address) {
        access_control::set_admin(e, &admin);
        access_control::grant_role_no_auth(e, &manager, &MANAGER_ROLE, &admin);
    }
}

#[contractimpl(contracttrait)]
impl ConfidentialAuditor for ConfidentialAuditorContract {
    #[only_role(operator, "manager")]
    fn bind_auditor(e: &Env, auditor_id: u32, auditor: Address, operator: Address) {
        auditor::bind_auditor(e, auditor_id, &auditor);
    }
}

#[contractimpl(contracttrait)]
impl AccessControl for ConfidentialAuditorContract {}
