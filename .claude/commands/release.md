---
name: release
description: Run the full stellar-contracts release (READMEs, version bump, audit report, docs site, GitHub release and crates.io publish, Wizard, skill upkeep), confirming with the user at each step
user_invocable: true
---

# Release

The process is defined in [`RELEASING.md`](../../RELEASING.md). Each step below links to the
section of `RELEASING.md` that says what the step consists of.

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

## Inputs and preflight

Ask for the inputs and run the checks in
[Inputs and preflight](../../RELEASING.md#inputs-and-preflight). Confirm `PREV_TAG` with the
user. The release diff is reused as evidence by every gate.

## Checklist

```text
[ ] 1. Update READMEs, ARCHITECTURE.md and llms.txt
[ ] 2. Bump the version and refresh the Cargo.lock files
[ ] 3. Add the audit report to audits/
[ ] 4. Update docs.openzeppelin.com
[ ] 5. Merge the release PR and record RELEASE_SHA
[ ] 6. Draft the GitHub release
[ ] 7. Publish the GitHub release (creates the tag, publishes to crates.io)
[ ] 8. Publish stellar-confidential
[ ] 9. Merge the Wizard PR
[ ] 10. Update the release skills
```

### 1–3. Prepare the release PR

Follow [The release PR](../../RELEASING.md#the-release-pr): `version-bump` for steps
1–2, then the audit report for step 3. If a package is new, or about to be published for the
first time, ask the user which packages should be published.

### 4. Update the docs site

Follow [Docs site](../../RELEASING.md#docs-site) through the docs companion skill. Its plan of
page changes is this gate.

### 5. Merge the release PR and record RELEASE_SHA

Follow [Merge the release PR and record RELEASE_SHA](../../RELEASING.md#merge-the-release-pr-and-record-release_sha).
Show the log it prescribes and ask whether those commits belong in the release.

### 6. Draft the release

Follow [Draft the release](../../RELEASING.md#draft-the-release). Show the full draft, then
create the draft release.

### 7. Publish the release

Before asking, show the checks in [Publish the release](../../RELEASING.md#publish-the-release).
Then ask for "yes, publish v<X.Y.Z>".

Publish as that section says.

### 8. Publish stellar-confidential

Before asking, show the verifier check in
[Publish stellar-confidential](../../RELEASING.md#publish-stellar-confidential) and the ref to
dispatch on. Then ask for "yes, publish stellar-confidential v<X.Y.Z>".

Dispatch as that section says. If the publish waits for a verifier release, skip with that reason.

### 9. Merge the Wizard PR

Follow [Contracts Wizard](../../RELEASING.md#contracts-wizard).

### 10. Update the release skills

List what didn't match the skills during this run: moved files, changed conventions, obsolete or missing steps. Propose edits to the affected skill files only; skip this step if nothing came up. For Dev3, edit `languages/soroban/`, not `build/`.

## Wrap-up

Print the final checklist, `RELEASE_SHA`, and links to every PR, the release, and the publish runs. List what's left for the user, including a skipped step 8 and the verifier release it waits on.
