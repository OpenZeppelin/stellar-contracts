# Releasing

Publishing the GitHub release `v<X.Y.Z>` creates the tag, and the tag triggers
`.github/workflows/publish-crates.yml`, which publishes the crates it lists to crates.io (skipped
for `-rc.` tags). A published crate can only be yanked, never deleted. No release branch is
needed, except for a patch on an older version line.

<!-- TODO: how a release candidate is promoted to final, and how the changelog is assembled. -->

In Claude Code, `/release` walks through this process step by step with confirmation, and
`/version-bump` covers the version bump of the release PR; see
[`.claude/skills/release/SKILL.md`](.claude/skills/release/SKILL.md) and
[`.claude/skills/version-bump/SKILL.md`](.claude/skills/version-bump/SKILL.md).

## Inputs and preflight

A release needs: the new version (`-rc.N` means RC), the release line (`main`, or a patch on an
older line), and the audit PDF path (or "not available").

- Patch on an older line: reuse that line's branch if one exists, otherwise create one from the
  line's last tag (pushing it is outward-facing).
- `git status` is clean; `git fetch origin --tags`; `v<X.Y.Z>` exists neither as a tag nor as a
  release.
- Record `PREFLIGHT_SHA` = tip of `origin/main` (or of the line's branch).
- `PREV_TAG` = newest non-RC tag that is an ancestor of it:
  `git tag --merged <PREFLIGHT_SHA> --sort=-v:refname | grep -v -- -rc | head -1`.
- Release diff: `git log --oneline` and `git diff --stat` over `<PREV_TAG>..<PREFLIGHT_SHA>`.

## The release PR

On a new branch from `PREFLIGHT_SHA`: the version bump below, then the audit report. Copy the
PDF into `audits/`, matching the naming pattern already used there, and add its row to
[`audits/README.md`](audits/README.md); skip if there's no report or it's an unaudited RC.

If a package is new, or about to be published for the first time, add it to
`publish-crates.yml`: a publish step after the crates it depends on, and a dry-run step (or a
`# Skipped:` note if it depends on unpublished workspace versions).

Open the PR.

### Version bump

The old version is `[workspace.package] version` in the root `Cargo.toml`. The working tree must
be clean.

#### 1. Docs

- READMEs: update every `"=OLD"` pin of a `stellar-*` crate. Add new packages, modules and
  examples, and remove deleted ones.
- New packages also go in the root README and the repository layout in `ARCHITECTURE.md`. Check
  `ARCHITECTURE.md` for added or removed modules.

#### 2. Cargo.toml

- Root: `[workspace.package] version` and the `stellar-*` entries in `[workspace.dependencies]`.
  Never change third-party versions.
- Crates in the root `exclude` list pin the version themselves: `examples/rwa/sign-claim`,
  `bench/rwa-batch` (its own version and its `stellar-*` deps).

#### 3. Lockfiles

`cargo build` at the root, then `cargo build --manifest-path <crate>/Cargo.toml` for
`bench/rwa-batch` and `examples/rwa/sign-claim`. Never regenerate a lockfile from scratch.

#### 4. Verify

```bash
grep -rn '"=OLD"' --include='*.md' .
grep -rnE 'version = "=?OLD"' --include=Cargo.toml . | grep -v /target/   # review hits: third-party deps may match
```

All `Cargo.lock` files show up in `git diff`.

## Docs site

Follow the docs companion skill. The changes go up as a PR to the docs repo, which can merge
before the release is published.

## Merge the release PR and record RELEASE_SHA

Once the release PR is merged: fetch, set `RELEASE_SHA` = tip of the base branch, and show
`git log <PREFLIGHT_SHA>..<RELEASE_SHA> --oneline`. Those commits weren't in the release diff, so
check whether they belong in the release. Every later command uses `RELEASE_SHA`.

## Draft the release

Generate the detailed notes:

```bash
gh api repos/OpenZeppelin/stellar-contracts/releases/generate-notes \
  -f tag_name=v<X.Y.Z> -f target_commitish=<RELEASE_SHA> -f previous_tag_name=<PREV_TAG> --jq .body
```

Above that, write sections in the same format as the last release (`gh release view <PREV_TAG>`):
summary, breaking changes, security. Then:

```bash
gh release create v<X.Y.Z> --draft --target <RELEASE_SHA> --title v<X.Y.Z> --notes-file <file> \
  [--prerelease]  # RC
  [--latest=false]  # patch on an older line
```

A draft does not create the tag.

## Publish the release

Before publishing: the draft targets `RELEASE_SHA`, the tag doesn't exist yet, and CI is green on
`RELEASE_SHA`.

Run `gh release edit v<X.Y.Z> --draft=false`, then check that the tag points at `RELEASE_SHA` and
watch the `publish-crates.yml` run. If it fails partway, report which crates were published and
stop.

## After the release

### Contracts Wizard

The Wizard's CI compiles against crates.io, so its PR merges only after the release is published.
Look for the PR by version (`v<X.Y.Z>` in the title, branch `wizard/stellar-v<X.Y.Z>`), not by
"stellar". If there's no PR, follow the Wizard companion skill. RCs normally skip this step.

### Release skills

List what didn't match the skills during the release: moved files, changed conventions, obsolete
or missing steps. Propose edits to the affected skill files only. For Dev3, edit
`languages/soroban/`, not `build/`.

## Installing releases

Whatever the process: install from tagged releases only, never from `main`.
