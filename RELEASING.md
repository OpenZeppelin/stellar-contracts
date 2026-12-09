# Releasing

This guide is for maintainers with write access to this repository. It is the release process for
humans and agents alike: in Claude Code, `/release` and `/version-bump` walk through the same steps
with a confirmation at each one (see [`AGENTS.md`](AGENTS.md#releasing)).

A release goes through these stages:

1. A release PR on `main` bumps the version, rolls the [changelog](#changelog) and adds the
   [audit report](#audit-reports).
2. The docs site is updated in its own repository.
3. Publishing the GitHub release `vX.Y.Z` creates the tag, and the tag triggers
   [`publish-crates.yml`](.github/workflows/publish-crates.yml), which publishes the crates to
   crates.io.
4. The Contracts Wizard is updated once the crates are on crates.io.

Treat publication as permanent: a crate version on crates.io cannot be replaced, only yanked and
followed by a new version. Check everything before step 3.

The commands in this guide call the `OpenZeppelin/stellar-contracts` remote `origin`. In a fork
set up as in [`CONTRIBUTING.md`](CONTRIBUTING.md#a-typical-workflow), that remote is `upstream`.

## Release lines and branches

Releases are cut from `main`, and the GitHub release targets a commit on `main`. No release branch
is needed, except for a patch on an older version line.

What the history shows:

- Every stable release except `v0.7.2` and `v0.7.3` is a commit on `main`. The branches
  `release-v0.1.0`, `release-v0.2.0`, `release-v0.3.0` and `release-v0.4.1` point at the same
  commits as their tags. `release/v0.8.0` holds an earlier preparation of `v0.8.0` that was not
  used: `v0.8.0` is the merge of the release PR on `main`.
- `v0.7.2` and `v0.7.3` are patches on the 0.7 line, released after `v0.8.0-rc.1` had been tagged on
  `main`. Each was cut on its own branch from the line's previous tag: `release-v0.7.2` from
  `v0.7.1`, and `release-v0.7.3` from `v0.7.2`. Neither tag is an ancestor of `main`.

For a patch on an older line, reuse that line's branch only if it contains the line's last tag
(`git merge-base --is-ancestor vA.B.C origin/<branch>`; `release/v0.8.0` does not contain
`v0.8.0`). Otherwise create a branch from that tag, named `release-vX.Y.Z` like the existing ones:

```bash
git fetch origin --tags
git switch -c release-vX.Y.Z vA.B.C   # vA.B.C: the line's last tag
git push -u origin release-vX.Y.Z
```

Land the fix on that branch through reviewed PRs before the preflight (for `v0.7.2`, the SDK fix
was on the line before the version bump): a branch just created from the tag has an empty
release diff, and the diff you review must contain the fix.

The release PR, the draft release and the tag then use that branch instead of `main`. Port the
patch's changelog section to `main` as well, so `CHANGELOG.md` on `main` lists every release. If
the patch has an audit report, port that too: the PDF, its row in `audits/README.md` and any
fix-review row. `main` holds the index of every report, and a line cut before the index existed
has no `audits/README.md` to add the row to.

This guide covers the lines that have `publish-crates.yml`, 0.7 and later. The earlier lines were
distributed differently (by Git tag up to 0.3, by hand to crates.io from 0.4 to 0.6) and are not
covered: work out the procedure from the line's own tree before patching one of them.

An older line has its own set of files, and the steps below apply to the files that exist on it:
the crates in its root `exclude` list, its `Cargo.lock` files (`git ls-files '*Cargo.lock'`; the
0.7 line has two, without `bench/rwa-batch`) and its own `publish-crates.yml`, which decides
which crates are published and in which order.
On a line whose `examples/rwa/sign-claim/Cargo.toml` inherits fields from the workspace (`v0.7.1`
to `v0.8.0`), that example builds outside the workspace only after the fix of #969 is applied to
the branch.

A security fix can ship both as a patch on an older line and in the next release from `main`: the
fix for advisory
[GHSA-jpg9-m7w4-c7wc](https://github.com/OpenZeppelin/stellar-contracts/security/advisories/GHSA-jpg9-m7w4-c7wc)
shipped in `v0.7.3` and `v0.8.0`. Vulnerabilities are reported as described in
[`SECURITY.md`](SECURITY.md).

## Versions and release candidates

Final tags are `vX.Y.Z`. Release candidates are GitHub prereleases tagged `vX.Y.Z-rc.N`, with `N`
starting at 1; they are cut for the audit. Always include the `.N`:
`publish-crates.yml` skips a tag only when its name contains `-rc.`, so a tag such as
`v0.3.0-rc` (the form of the first RCs of `v0.1.0`, `v0.2.0` and `v0.3.0`) would not be skipped.

An RC is tagged on the commit of `main` that goes to the audit, with no release PR. In the
manifests the workspace version stays at the previous release during the RC period: every RC since
`v0.5.0-rc.1` (and `v0.2.0-rc`) carries the previous version, for example `v0.9.0-rc.1` still says
`0.8.0` in `Cargo.toml`. (`v0.1.0-rc`, `v0.3.0-rc` and `v0.3.0-rc.2` already carried the target
version.) An RC therefore gets no version bump and no changelog section, and it is cut before its
audit, so it normally has no report; README and documentation are updated for the final release.
RCs are not published to crates.io, and they normally skip the Wizard.

The release notes of an unaudited RC are the audit warning used for every RC so far:

```markdown
This is a release candidate for the audit purposes.

> [!WARNING]
> This release has not yet been audited, and not ready for use in production.
```

When an audit report for the RC is supplied with it, the notes name the commit and the scope the
report covers instead of the warning, and the report is filed as described in
[Audit reports](#audit-reports).

Draft and publish the RC as described in [Publishing](#publishing), with `--prerelease` and with
`RELEASE_SHA` set to the commit under audit.

Promotion to final: audit fixes land on `main` through normal PRs. When the audit needs a new
snapshot, tag the next RC (`-rc.2`, ...) the same way. Once the audit is closed, the final release
is the release PR merged on `main` after the fixes; the final tag points at that merge, not at an RC
commit. Its changelog and release notes cover every change since the previous stable release,
including the fixes made during the RC period.

## Preparing the release

### Inputs and preflight

Decide:

- the new version (`-rc.N` means a release candidate);
- the release line: `main`, or a patch on an older line (see
  [Release lines and branches](#release-lines-and-branches));
- the audit report PDF, or that there is none.

Then run the preflight. The later commands reuse its variables:

```bash
VERSION=X.Y.Z                       # the new version, without the "v"
git status --short                  # must print nothing
git fetch origin --tags
git tag -l "v$VERSION"              # must print nothing
gh release view "v$VERSION"         # must fail with "release not found"
PREFLIGHT_SHA=$(git rev-parse origin/main)   # older line: the tip of the line's branch
PREV_TAG=$(git tag --merged "$PREFLIGHT_SHA" --sort=-v:refname | grep -v -- -rc | head -1)
echo "$PREV_TAG"
```

`PREV_TAG` is the newest non-RC tag that is an ancestor of `PREFLIGHT_SHA`; check that it is the
release you expect. On `main` this skips the patches of older lines: for `v0.8.0` it was `v0.7.1`.

The release diff, which every later step uses as evidence:

```bash
git log --oneline "$PREV_TAG..$PREFLIGHT_SHA"
git diff --stat "$PREV_TAG..$PREFLIGHT_SHA"
```

### The release PR

Create a branch from `PREFLIGHT_SHA` and make these changes in one PR (for an example, see
[#950, "Release prep v0.8.0"](https://github.com/OpenZeppelin/stellar-contracts/pull/950)).

**Version bump.** `OLD` is the current `[workspace.package] version` in the root `Cargo.toml`, `NEW`
the version being released.

- READMEs: update every `"=OLD"` pin of a `stellar-*` crate (root `README.md` and the package
  READMEs), and the example tag in `llms.txt`. Read the install examples afterwards: each must
  select `NEW`, also where the search for `OLD` finds nothing. Add new packages, modules and
  examples, and remove deleted ones.
- Root `Cargo.toml`: `[workspace.package] version` and the `stellar-*` entries in
  `[workspace.dependencies]`. Never change third-party versions.
- The crates in the root `exclude` list pin the version themselves: `examples/rwa/sign-claim` and
  `bench/rwa-batch` (its own version and its `stellar-*` dependencies).
- Lockfiles: run `cargo build` at the root, then
  `cargo build --manifest-path <crate>/Cargo.toml` for `bench/rwa-batch` and
  `examples/rwa/sign-claim`. Never regenerate a lockfile from scratch.
- Verify that no tracked file still carries the old version:

  ```bash
  OLD=A.B.C   # the version before the bump
  git grep -n "\"=$OLD\"" -- '*.md' '*Cargo.toml'
  git grep -nE "version = \"=?$OLD\"" -- '*Cargo.toml'   # review hits: third-party deps may match
  git grep -n "v$OLD" -- llms.txt
  ```

  On `main`, all three `Cargo.lock` files (root, `bench/rwa-batch`, `examples/rwa/sign-claim`)
  show up in `git diff --stat`; on an older line, every lockfile that line tracks. A hit in
  `examples/upgradeable/v1` is expected only when `OLD` is the version that fixture pins on
  purpose (see [`GUIDELINES.md`](GUIDELINES.md#packages-and-manifests)).

**Packages added or removed.** Decide first which packages this release publishes. Every new
package goes into:

- [`ARCHITECTURE.md`](ARCHITECTURE.md#repository-layout) (repository layout); also check it for
  added or removed modules;
- [`llms.txt`](llms.txt) (package list).

A package that this release publishes, whether it is new or published for the first time, also
goes into:

- the root [`README.md`](README.md): the list of published crates and the `"=NEW"` pins under
  [Usage](README.md#usage), and out of the note on crates that are not on crates.io yet;
- [`llms.txt`](llms.txt): the docs.rs links;
- [`publish-crates.yml`](.github/workflows/publish-crates.yml): a publish step after the crates
  it depends on, and a dry-run step, or a `# Skipped:` note if it depends on unpublished
  workspace versions.

A package that stays unpublished is named in the README note instead. A removed package comes
out of the same files.

**Changelog.** Roll `## Unreleased` into the new version's section, as described in
[Changelog](#changelog).

**Audit report.** Add the report, as described in [Audit reports](#audit-reports). Skip this when
there is no report.

Open the PR against `main` (or the line's branch).

### Docs site

The public documentation lives in [OpenZeppelin/docs](https://github.com/OpenZeppelin/docs), under
`content/stellar-contracts/`, with the sidebar in `src/navigation/stellar.json`. Update it from the
release diff: new pages for new crates or major modules, every page that references a changed or
removed API, and the navigation. The procedure is written down in that repository's
`.claude/skills/update-stellar-docs.md`. The changes go up as a PR to the docs repository, which
can merge before the release is published.

## Changelog

[`CHANGELOG.md`](CHANGELOG.md) lists the user-facing changes of every stable release, newest
first, in [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) form.

- Contributors add an entry under `## Unreleased` with each user-facing change; the entry format
  is in [`CONTRIBUTING.md`](CONTRIBUTING.md#commit-and-pr-conventions).
- In the release PR, rename `## Unreleased` to `## X.Y.Z (YYYY-MM-DD)`, with the planned
  publication date (UTC), and add an empty `## Unreleased` above it. Check the section against the
  release diff: every user-facing change since `PREV_TAG` is listed, including the fixes made
  during the RC period. If publication slips to another day, correct the date in a follow-up PR.
- Release candidates get no section of their own; their changes belong to the final release.
- A patch on an older line adds its section on its branch, and the same section is ported to
  `main`, in version order. A branch cut from a tag up to `v0.8.0` has no `CHANGELOG.md`: add the
  section on `main` only, and write the release notes from it.

The GitHub release notes of a final release are built from that section. Generate the detailed
list of PRs:

```bash
gh api repos/OpenZeppelin/stellar-contracts/releases/generate-notes \
  -f tag_name="v$VERSION" -f target_commitish="$RELEASE_SHA" -f previous_tag_name="$PREV_TAG" \
  --jq .body
```

Above it, write sections in the same format as the last release (`gh release view "$PREV_TAG"`):
a summary (`## What's New (summary)`, from the changelog's non-breaking entries), breaking changes
(`## Breaking Changes`, the `**Breaking:**` entries) and security (`## Security`, the
`### Security` entries). The generated list follows as `## What's Changed (detailed)`.

## Audit reports

The audit report of a release goes into [`audits/`](audits/) in the release PR:

- Name the PDF `YYYY-MM-vX.Y.Z[-<scope>].pdf`, where `YYYY-MM` is the month printed on the report's
  cover. The scope suffix is omitted for the audit of the release as a whole, which after the
  first release covers the changes since the previously audited state. A report limited to one
  module carries the module name, and a follow-up review of later changes to an already audited
  target carries `diff` (for example `2025-10-v0.5.0-diff.pdf`).
- Add a row to [`audits/README.md`](audits/README.md): date, target release, the audited commit or
  diff exactly as the report states it, auditor, scope, and a link to the PDF. If the report names
  the commit at which its fixes were merged, add it to the
  [fix reviews](audits/README.md#fix-reviews) table as well.

A release without a report skips this step, and so does a release candidate cut before its
audit. A report supplied for a release candidate, which has no release PR, goes in through a PR
to `main` of its own, and keeps the candidate as its target (for example
`2025-07-v0.3.0-rc.2.pdf`).

## Publishing

### Record `RELEASE_SHA`

Once the release PR is merged, set `RELEASE_SHA` to its merge commit:

```bash
RELEASE_PR=123   # the number of the release PR
git fetch origin
RELEASE_SHA=$(gh pr view "$RELEASE_PR" --json mergeCommit --jq .mergeCommit.oid)
git log --oneline "$PREFLIGHT_SHA..$RELEASE_SHA"
```

Apart from the release PR itself, the commits in that log were not part of the release diff you
checked, so decide whether they belong in the release. Every later command uses `RELEASE_SHA`.

### Draft the release

Write the notes into a file: as described in [Changelog](#changelog) for a final release, or the
[release-candidate notes](#versions-and-release-candidates) for a release candidate. Then create a
draft:

```bash
gh release create "v$VERSION" --draft --target "$RELEASE_SHA" --title "v$VERSION" \
  --notes-file notes.md
```

Add `--prerelease` for a release candidate, and `--latest=false` for a patch on an older line.
A draft does not create the tag.

### Publish the release

Before publishing, check that:

- the draft targets `RELEASE_SHA` (`gh release view "v$VERSION" --json isDraft,targetCommitish`);
- the tag does not exist yet (`git ls-remote --tags origin "v$VERSION"` prints nothing);
- CI is green on `RELEASE_SHA` (`gh run list --commit "$RELEASE_SHA"`). The Rust workflow runs on
  pushes to `main` and on pull requests, so on an older line nothing runs on the merge commit:
  start by hand, on the line's branch (`gh workflow run <file> --ref` with the branch), every
  workflow of that line whose path filters match the files changed since the previous release,
  release PR included (`git diff --no-renames --name-only "$PREV_TAG" "$RELEASE_SHA"`): the Rust
  workflow, and where the line has them `noir.yml` for the circuits and `docs.yml` for the
  documents of the confidential package. Check that each of them has a successful run on `RELEASE_SHA`.

Then publish:

```bash
gh release edit "v$VERSION" --draft=false
```

For a patch on an older line, pass `--latest=false` again, or GitHub marks the patch as the
latest release.

Publishing creates the tag. Check that it points at `RELEASE_SHA`
(`git fetch origin --tags && git rev-list -n 1 "v$VERSION"`), then find the publish run with
`gh run list --workflow publish-crates.yml --commit "$RELEASE_SHA"` and follow it with
`gh run watch` and its ID.

### What `publish-crates.yml` does

The workflow runs on every pushed tag matching `v*`, and on a manual `workflow_dispatch`. Both of
its jobs are skipped when the ref name contains `-rc.`.

1. **Dry run.** Installs Rust with the `wasm32v1-none` target and the Stellar CLI, runs
   `stellar contract build`, then `cargo publish -p <crate> --dry-run --no-verify` for the crates
   without versioned workspace dependencies: `stellar-access`, `stellar-accounts`,
   `stellar-contract-utils`, `stellar-governance` and `stellar-macros`. The other crates cannot be
   dry-run checked, because the versions of their workspace dependencies are not on crates.io yet;
   their build is covered by `stellar contract build`.
2. **Publish.** Runs only after the dry run succeeds, with `CARGO_REGISTRY_TOKEN` taken from the
   `CRATES_IO_TOKEN` repository secret. After the same build it runs
   `cargo publish -p <crate> --no-verify`, leaf crates first and dependents after them:
   `stellar-access`, `stellar-accounts`, `stellar-contract-utils`, `stellar-governance`,
   `stellar-macros`, then `stellar-tokens`, `stellar-fee-abstraction`, `stellar-confidential` and
   `stellar-finance`.

The workflow does not publish `stellar-zk-email` (not published to crates.io yet),
`stellar-test-utils`, `bench/rwa-batch` or the examples.

### If the publish run fails

In both cases, never retag or move the tag. What is published must be the code of the tag: when
the cause of the failure is in a package, so that the fix changes the released code, release the
fix as a new version instead of following the steps below.

- **The dry run fails:** nothing was published. When the cause is outside the repository (a
  runner or registry outage), rerun the failed run of the tag with `gh run rerun` and its ID; it
  runs the code of the tag. When the cause is in the workflow, fix it on the branch the release
  was cut from. A manual run publishes the code of the ref it runs on, so pin the commit you
  checked on a temporary branch named after it, and run the workflow there. Run the commands one
  at a time, and go on only if the diff lists nothing but the workflow fix:

  ```bash
  PUBLISH_REF=main   # or the line's branch
  git fetch origin
  FIX_SHA=$(git rev-parse "origin/$PUBLISH_REF")
  git diff --stat "v$VERSION" "$FIX_SHA"
  RECOVERY="publish-v$VERSION-$(git rev-parse --short "$FIX_SHA")"
  git push origin "$FIX_SHA:refs/heads/$RECOVERY" &&
    gh workflow run publish-crates.yml --ref "$RECOVERY"
  gh run list --workflow publish-crates.yml --branch "$RECOVERY" --json databaseId,headSha
  ```

  The run's `headSha` must be `FIX_SHA`. Follow it with `gh run watch`, then delete the temporary
  branch. For `v0.7.0` the tag run failed in the dry run, and a manual run on `main`, whose only
  change since the tag was the workflow fix, published the crates.
- **The publish job fails partway:** some crates are already on crates.io. Find out which (the run
  log, or crates.io). A rerun of the whole job stops at the first crate whose version is already
  published, so publish the remaining crates with the commands and in the order of the publish steps
  in the tag's own `publish-crates.yml`, from a checkout of the tag and with a crates.io token that
  can publish them: run `stellar contract build`, then `cargo publish -p` with the crate name and
  `--no-verify` for each remaining crate.

## After the release

### Contracts Wizard

The CI of the [Contracts Wizard](https://github.com/OpenZeppelin/contracts-wizard) compiles
against the crates on crates.io, so its PR merges only after the crates are published.
Look for the PR by version (`vX.Y.Z` in the title, branch `wizard/stellar-vX.Y.Z`), not by
"stellar". If there is none, follow that repository's
`.claude/skills/stellar-release-update/SKILL.md`. RCs normally skip this step.

### Keep the procedures current

Note what did not match this guide or the release skills during the release: moved files, changed
conventions, obsolete or missing steps. Update this file and the skills in
[`.claude/skills/release/SKILL.md`](.claude/skills/release/SKILL.md) and
[`.claude/skills/version-bump/SKILL.md`](.claude/skills/version-bump/SKILL.md) in a follow-up PR.

## Installing releases

Consumers install from tagged releases only (the crates on crates.io, or a `vX.Y.Z` tag), never
from `main`.
