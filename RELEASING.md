# Releasing

Publishing the GitHub release `v<X.Y.Z>` creates the tag, and the tag triggers
`.github/workflows/publish-crates.yml`, which publishes the crates it lists to crates.io (skipped
for `-rc.` tags). `stellar-confidential` is published separately, see
[Publish stellar-confidential](#publish-stellar-confidential). A published crate can only be
yanked, never deleted. No release branch is needed, except for a patch on an older version line.

In Claude Code, `/release` walks through this process step by step with confirmation, and
`/version-bump` covers the version bump of the release PR; see
[`.claude/commands/release.md`](.claude/commands/release.md) and
[`.claude/commands/version-bump.md`](.claude/commands/version-bump.md).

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

In [`CHANGELOG.md`](CHANGELOG.md), rename `## Unreleased` to the new version and add an empty
`## Unreleased` above it.

Open the PR.

### Version bump

The old version is `[workspace.package] version` in the root `Cargo.toml`. The working tree must
be clean.

#### 1. Docs

- READMEs: update every `"=OLD"` pin of a `stellar-*` crate. Add new packages, modules and
  examples, and remove deleted ones.
- New packages also go in the root README, `llms.txt` and the repository layout in
  `ARCHITECTURE.md`. Check `ARCHITECTURE.md` for added or removed modules.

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

## Publish stellar-confidential

`stellar-confidential` depends on `ultrahonk_soroban_verifier`, whose releases trail soroban-sdk
majors, so `publish-confidential.yml` publishes it on manual dispatch. The run fails if the
verifier still comes from git, and verifies the package before uploading it. RCs skip this step,
and so do older lines whose `publish-crates.yml` still publishes it.

Check the verifier dependency in `packages/confidential/Cargo.toml` at `RELEASE_SHA`:

- `version` only: dispatch on the tag.
- `git` and `rev`: find the newest published verifier `V` that requires the workspace's
  soroban-sdk major, and check that its verifier source matches `rev`:

  ```bash
  curl -s -A release-check https://crates.io/api/v1/crates/ultrahonk_soroban_verifier \
    | jq -r '.versions[] | select(.yanked | not) | .num'
  curl -s -A release-check https://crates.io/api/v1/crates/ultrahonk_soroban_verifier/<V>/dependencies \
    | jq -r '.dependencies[] | select(.crate_id == "soroban-sdk" and .kind == "normal") | .req'
  d=$(mktemp -d) && mkdir "$d/crate" "$d/rev"
  curl -sL -A release-check https://static.crates.io/crates/ultrahonk_soroban_verifier/ultrahonk_soroban_verifier-<V>.crate \
    | tar -xz -C "$d/crate"
  curl -sL https://codeload.github.com/NethermindEth/rs-soroban-ultrahonk/tar.gz/<rev> | tar -xz -C "$d/rev"
  diff -r "$d"/rev/*/crates/ultrahonk-soroban-verifier/src "$d/crate/ultrahonk_soroban_verifier-<V>/src"
  diff "$d"/rev/*/crates/ultrahonk-soroban-verifier/Cargo.toml \
    "$d/crate/ultrahonk_soroban_verifier-<V>/Cargo.toml.orig"
  ```

  If no release requires the workspace's soroban-sdk major, the publish waits for one. The source
  matches `rev` when `src/` is identical and the manifests differ at most in `version`. If the
  source differs from `rev`, the new verifier can change the proof system and VK format, so it
  goes through a PR on `main` that moves `rev` and migrates the circuits and VKs as needed.
  Otherwise create `release-confidential-v<X.Y.Z>`
  from the tag, set the dependency to `version = "<V>"` without `git` and `rev`, then run
  `cargo update -p ultrahonk_soroban_verifier`,
  `cargo test -p stellar-confidential -p confidential-verifier-example` (the example loads the
  committed VKs into the real verifier) and `cargo publish -p stellar-confidential --dry-run`.
  Commit, push the branch, and open a PR to `main` with the same dependency change.

Dispatch on the tag or the branch and watch the run:

```bash
gh workflow run publish-confidential.yml --ref <v<X.Y.Z> or release-confidential-v<X.Y.Z>>
```

If the run fails before its publish step, nothing was uploaded; report the error and stop.

## After the release

### Contracts Wizard

The Wizard's CI compiles against crates.io, so its PR merges only after the release is published.
Look for the PR by version (`v<X.Y.Z>` in the title, branch `wizard/stellar-v<X.Y.Z>`), not by
"stellar". If there's no PR, follow the Wizard companion skill. RCs normally skip this step.

## Installing releases

Whatever the process: install from tagged releases only, never from `main`.
