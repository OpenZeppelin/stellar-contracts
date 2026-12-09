---
name: release
description: Run a stellar-contracts release end to end (release PR with READMEs, version bump, changelog and audit report; docs site; GitHub release and crates.io publish; Wizard; skill upkeep), following RELEASING.md and confirming with the user at each step. Use when asked to cut, prepare or publish a release or release candidate (vX.Y.Z or vX.Y.Z-rc.N), including a patch on an older version line.
---

# Release

The process is defined in [`RELEASING.md`](../../../RELEASING.md); read it in full before starting.
This skill adds only what an agent driving the release needs: what to ask, the confirmation gates,
and the reporting. Each step below links to the section of `RELEASING.md` that says what the step
consists of. Do exactly what that section says; if it disagrees with this skill, `RELEASING.md`
wins, and the mismatch goes into step 9.

## Rules

- **One gate per step**: show the evidence (is the step needed?) and the plan together, then wait
  for "proceed", "skip" or changes. Steps 1–3 share one gate.
- **Outward-facing actions** (push, open or merge a PR, create or publish a release, run a
  workflow) need their own "yes", with the exact command shown.
- Re-print the checklist after each step: `[x]` done, `[~]` skipped (reason), `[ ]` pending.
- Companion skills live in their own repos. Read them from the user's local checkout, or else from
  GitHub. If neither has the file, ask the user; don't improvise.

| Repo (default branch)       | Companion skill                                  |
| --------------------------- | ------------------------------------------------ |
| stellar-contracts (`main`)  | `.claude/skills/version-bump/SKILL.md`           |
| docs (`main`)               | `.claude/skills/update-stellar-docs.md`          |
| contracts-wizard (`master`) | `.claude/skills/stellar-release-update/SKILL.md` |
| Dev3 (`main`)               | pointer skills in `languages/soroban/`           |

## Inputs and preflight

Ask for: the new version (`-rc.N` means RC), the release line (`main`, or a patch on an older
line), and the audit PDF path (or "not available").

For a patch on an older line, first fetch and select or create the line's branch as in
[Release lines and branches](../../../RELEASING.md#release-lines-and-branches); pushing it is
outward-facing. The preflight runs on that branch once the fix is merged into it: stop if the
release diff does not contain the fix.

Run the checks in [Inputs and preflight](../../../RELEASING.md#inputs-and-preflight) and show the
results: clean tree, fetched tags, no existing tag or release, `PREFLIGHT_SHA`, and the release
diff, which every gate reuses as evidence. Confirm `PREV_TAG` with the user.

For an RC, follow [Versions and release candidates](../../../RELEASING.md#versions-and-release-candidates),
which says which steps an RC skips (mark them `[~]`, "RC"), what `RELEASE_SHA` is and what the
notes are.

## Checklist

```text
[ ] 1. Update READMEs, ARCHITECTURE.md and llms.txt
[ ] 2. Bump the version and refresh the Cargo.lock files
[ ] 3. Roll CHANGELOG.md and add the audit report to audits/
[ ] 4. Update docs.openzeppelin.com
[ ] 5. Merge the release PR and record RELEASE_SHA
[ ] 6. Draft the GitHub release
[ ] 7. Publish the GitHub release (creates the tag, which starts publish-crates.yml)
[ ] 8. Merge the Wizard PR
[ ] 9. Update the release skills
```

### 1–3. Prepare the release PR

Follow [The release PR](../../../RELEASING.md#the-release-pr) on a new branch from
`PREFLIGHT_SHA`: run the `version-bump` skill for steps 1–2, then step 3 per
[Changelog](../../../RELEASING.md#changelog) and [Audit reports](../../../RELEASING.md#audit-reports)
(skip the report if there is none). Show the rolled changelog section next to the release diff.

Open the PR.

### 4. Update the docs site

Follow [Docs site](../../../RELEASING.md#docs-site) through the docs companion skill. Its plan of
page changes is this gate. The PR to the docs repo can merge before the release is published.

### 5. Merge the release PR and record RELEASE_SHA

Follow [Record `RELEASE_SHA`](../../../RELEASING.md#record-release_sha). Show the log it
prescribes and ask whether those commits belong in the release.

### 6. Draft the release

Follow [Draft the release](../../../RELEASING.md#draft-the-release): write the notes it
prescribes for this kind of release, show the full draft, then create the draft release.

### 7. Publish the release

Before asking, show the result of every check in
[Publish the release](../../../RELEASING.md#publish-the-release). Then ask for
"yes, publish v<X.Y.Z>".

Publish, run the checks that section lists for after publication, and watch the
`publish-crates.yml` run. If it fails, report what was published and stop: the recovery in
[If the publish run fails](../../../RELEASING.md#if-the-publish-run-fails) is the user's decision.

### 8. Merge the Wizard PR

Follow [Contracts Wizard](../../../RELEASING.md#contracts-wizard), only after step 7. If there is
no PR, follow the Wizard companion skill.

### 9. Update the release skills

List what didn't match `RELEASING.md` or the skills during this run: moved files, changed
conventions, obsolete or missing steps. Propose edits to the affected files only (`RELEASING.md`,
this skill, `version-bump`, the companion skills); skip this step if nothing came up. For Dev3, edit
`languages/soroban/`, not `build/`.

## Wrap-up

Print the final checklist, `RELEASE_SHA`, and links to every PR, the release, and the publish run.
List what's left for the user.
