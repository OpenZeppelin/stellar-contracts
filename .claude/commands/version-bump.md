---
name: version-bump
description: Bump the stellar-contracts version across READMEs and Cargo.toml files, then refresh the Cargo.lock files
user_invocable: true
---

# Version Bump

Steps 1–2 of `/release`; also runnable on its own. Ask for the new version, and confirm
the old one (`[workspace.package] version` in the root `Cargo.toml`). The working tree must be
clean. List every file to be changed and wait for confirmation before editing.

Make the changes and run the verification described in
[Version bump](../../RELEASING.md#version-bump) of `RELEASING.md`.
