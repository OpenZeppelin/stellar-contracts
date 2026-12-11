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
