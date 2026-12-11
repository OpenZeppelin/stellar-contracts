# Agent Guide

Start here when contributing to this repository with an AI coding agent. The rules live in the
same files that human contributors use:

- [`GUIDELINES.md`](GUIDELINES.md) — coding conventions, testing, linting and documentation.
- [`ARCHITECTURE.md`](ARCHITECTURE.md) — repository layout, design decisions and constraints;
  read this first for context.
- [`CONTRIBUTING.md`](CONTRIBUTING.md) — contribution process, build and test commands, coverage
  gate, and commit and PR conventions.
- [`RELEASING.md`](RELEASING.md) — release process.

## Slash commands

- `/code-quality` — review the current package/file against the full
  checklist. Lists violations and offers to apply fixes (all, a subset,
  or none), then runs `cargo +nightly fmt` / `cargo clippy` /
  `cargo test`. Local maintainer tool — not wired into CI. See
  `.claude/commands/code-quality.md`.
- `/release` — the full release, step by step with confirmation: READMEs,
  version bump, audit report, docs site, GitHub release (tag + crates.io
  publish), Wizard, skill upkeep. See `.claude/commands/release.md`.
- `/version-bump` — README and `Cargo.toml` version bump plus lockfile
  refresh. Steps 1–2 of `/release`. See `.claude/commands/version-bump.md`.

## Using the library

For agents integrating this library into another project, [`llms.txt`](llms.txt) is the discovery
entry point for packages, examples and audits.
