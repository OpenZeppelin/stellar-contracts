# Agent Guide

Start here when contributing to this repository with an AI coding agent. The rules live in the
same files that human contributors use:

- [`GUIDELINES.md`](GUIDELINES.md) — repository map, commands, coding conventions and testing.
- [`ARCHITECTURE.md`](ARCHITECTURE.md) — in-depth design doc — read this first for context.
- [`CONTRIBUTING.md`](CONTRIBUTING.md) — workflow, PR rules, AI-usage policy.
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

## Working on contributions

`CONTRIBUTING.md` is the canonical reference for the human workflow,
including the **start-with-an-issue** rule and the explicit AI-usage
policy. Two points worth reinforcing:

- New features need a discussed issue first. PRs without an associated
  issue may be redirected.
- AI output is a first draft. Treat it that way: read every line, run
  `cargo +nightly fmt`, `cargo clippy`, and `cargo test` locally before
  opening a PR. The maintainers close low-effort, unreviewed AI submissions
  without detailed review.

## Using the library

For agents integrating this library into another project, [`llms.txt`](llms.txt) is the discovery
entry point for packages, examples and audits.
