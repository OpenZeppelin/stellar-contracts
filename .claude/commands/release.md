---
name: release
description: Run the full stellar-contracts release (READMEs, version bump, audit report, docs site, GitHub release and crates.io publish, Wizard, skill upkeep), confirming with the user at each step
user_invocable: true
---

# Release

The release process — inputs and preflight, the checklist and its steps — is in [`RELEASING.md`](../../RELEASING.md). Follow it from top to bottom, under the rules below.

## Rules

- **One gate per step**: show the evidence (is the step needed?) and the plan together, then wait for "proceed", "skip" or changes. Steps 1–3 share one gate.
- **Outward-facing actions** (open or merge a PR, push, create or publish a release) need their own "yes", with the exact command shown.
- Re-print the checklist after each step: `[x]` done, `[~]` skipped (reason), `[ ]` pending.
- Companion skills live in their own repos. Read them from the user's local checkout, or else from GitHub. If neither has the file, ask the user; don't improvise.

| Repo (default branch)        | Companion skill                                    |
| ---------------------------- | -------------------------------------------------- |
| stellar-contracts (`main`)   | `.claude/commands/version-bump.md`                 |
| docs (`main`)                | `.claude/skills/update-stellar-docs.md`            |
| contracts-wizard (`master`)  | `.claude/skills/stellar-release-update/SKILL.md`   |
| Dev3 (`main`)                | pointer skills in `languages/soroban/`             |

## Wrap-up

Print the final checklist, `RELEASE_SHA`, and links to every PR, the release, and the publish run. List what's left for the user.
