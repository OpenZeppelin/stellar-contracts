<!-- markdownlint-disable MD024 -->

# Changelog

All notable changes to this project will be documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)

## Unreleased

### Changed

- Bump `soroban-sdk` to 30.0.0 and `soroban-poseidon` to 30.0.0. Building contracts requires
  stellar-cli 30.0.0 or later. `stellar-confidential` is published separately from the other
  crates, once an `ultrahonk_soroban_verifier` release on soroban-sdk 30 is on crates.io
  ([#1021](https://github.com/OpenZeppelin/stellar-contracts/pull/1021)).
- Smart accounts: `do_check_auth` rejects a context after the first when none of its rule's signers is in the `AuthPayload`, so a rule that relies on its policies alone, such as a social recovery rule, authorizes only the root of the authorization entry. `social_recovery::enforce` also rejects a completion with an authenticated signer. A key can no longer retire an executable recovery attempt by declaring the completion as a sub-invocation that never runs ([#1025](https://github.com/OpenZeppelin/stellar-contracts/pull/1025)).
- Smart accounts: `weighted_threshold::set_signer_weight` removes a signer from the policy's signer weights when its weight is set to 0, so `get_signer_weights` no longer lists it.
