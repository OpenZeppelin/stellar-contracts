# Agent Guide

Start here when contributing to this repository with an AI coding agent. The rules live in the
same files that human contributors use; read the ones your change touches before writing or
reviewing code:

- [`GUIDELINES.md`](GUIDELINES.md) — coding conventions, testing, linting and documentation.
- [`ARCHITECTURE.md`](ARCHITECTURE.md) — repository layout, design decisions and constraints.
- [`CONTRIBUTING.md`](CONTRIBUTING.md) — contribution process, build and test commands, coverage
  gate, and commit and PR conventions.

Some packages add conventions of their own; `GUIDELINES.md` lists them under
[Package-specific guidelines](GUIDELINES.md#package-specific-guidelines).

## Build, test and review

Use the toolchain versions in [`README.md`](README.md#usage) and the commands in
[`CONTRIBUTING.md`](CONTRIBUTING.md#a-typical-workflow). Review changed code against
`GUIDELINES.md` and `ARCHITECTURE.md` before submitting it.

For a local code-quality review, run `/code-quality` in Claude Code. Codex and other agents should
read and follow [the same procedure](.claude/skills/code-quality/SKILL.md) when asked to review
code quality. The procedure reads the documents above instead of defining another set of
conventions.

## Releasing

Maintainers cut releases as described in [`RELEASING.md`](RELEASING.md). In Claude Code,
`/release` and `/version-bump` walk through that process step by step; other agents follow the
same procedures in [`.claude/skills/release/SKILL.md`](.claude/skills/release/SKILL.md) and
[`.claude/skills/version-bump/SKILL.md`](.claude/skills/version-bump/SKILL.md).

## Using the library

For agents integrating this library into another project, [`llms.txt`](llms.txt) is the discovery
entry point for packages, examples, API reference and audits.
