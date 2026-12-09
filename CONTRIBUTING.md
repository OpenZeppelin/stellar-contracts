# Contributing to OpenZeppelin Stellar Soroban Contracts

We really appreciate and value contributions to OpenZeppelin Stellar Soroban Contracts. Please
take 5' to review the items listed below to make sure that your contributions are merged as soon
as possible.

For ANY of the items below, if they seem too complicated or hard, you can always ask for help
from us. We love that you are helping us, and we would love to help you back!

## Opening an issue

**Do not open a pull request without a corresponding issue and prior discussion** (unless the
change is trivial — e.g., fixing a typo or a broken link).

Getting the design right is the most important step in the contribution process. Once we agree
on the approach, conventions, and scope, the implementation itself becomes straightforward.
Skipping this step often leads to PRs that are fundamentally misaligned with the library's
direction, which wastes time for both the contributor and the maintainers.

**The expected workflow is:**

1. [Open an issue](https://github.com/OpenZeppelin/stellar-contracts/issues/new/choose)
   describing what you want to add or change, and why.
2. Discuss the design with the maintainers in the issue. We will help you understand the
   relevant conventions, identify edge cases, and agree on the scope.
3. Once the design is finalized and the issue is approved, start the implementation and open a
   PR.

PRs that arrive without prior discussion may be closed and redirected to an issue first. This is
not to create bureaucracy — it's to make sure your effort results in something that can actually
be merged.

**Security vulnerabilities are the exception.** Do not describe a potential vulnerability in a
public issue or pull request. Report it privately as described in [`SECURITY.md`](SECURITY.md)
and wait for the maintainers before doing anything public.

## Creating Pull Requests (PRs)

As a contributor, you are expected to fork this repository, work on your own fork and then
submit pull requests. The pull requests will be reviewed and eventually merged into the main
repo. See ["Fork-a-Repo"](https://help.github.com/articles/fork-a-repo/) for how this works.

## Code quality standards

Coding conventions live in [`GUIDELINES.md`](GUIDELINES.md) — the single source of truth for
naming, section ordering, idioms, testing and documentation — with the design rationale and
constraints in [`ARCHITECTURE.md`](ARCHITECTURE.md). Read both before opening a PR. The items
below are the hard gates your contribution must clear:

- **Test coverage**: minimum 90% line coverage required, enforced in CI
  (see [`.github/workflows/generic.yml`](.github/workflows/generic.yml)).
- **Formatting and linting**: all code must pass the formatter and strict linting (clippy
  warnings are errors) with the commands in [the workflow below](#a-typical-workflow).
- **Conventions**: follow [`GUIDELINES.md`](GUIDELINES.md).
- **Documentation**: add inline documentation for every public API, formatted per
  [`GUIDELINES.md`](GUIDELINES.md).
- **Error codes**: a change that adds or renumbers a `#[contracterror]` code passes the
  uniqueness check in [the workflow below](#a-typical-workflow). The rule and the allocation of
  code ranges are in [`ARCHITECTURE.md`](ARCHITECTURE.md#error-codes).

## Commit and PR conventions

The single source of truth for how changes land — humans and agents follow the same rules:

- **Sign every commit.** Configure commit signing before your first contribution; unsigned
  commits will not be merged.
- Use [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/) for commit
  messages: `type(scope): summary`, e.g. `fix(vesting): reject zero-duration schedules`. Give
  the PR title the same form: when a PR with more than one commit is squash-merged, its title
  becomes the commit message on `main`.
- **Never add a `Co-Authored-By` trailer for an AI assistant.** Add one only for a human
  co-author — you are accountable for everything you submit under your own name, whatever
  tools helped produce it.
- Keep the summary short and imperative, and explain the *why* in the body when it is not
  obvious from the diff.
- Write the PR description following
  [`.github/pull_request_template.md`](.github/pull_request_template.md): the `Fixes #` line, a
  short description of the change, and the PR checklist. Do not add sections the template does
  not have, such as a "Test plan".
- Link the issue in the PR description: `Fixes #123` / `Resolves #123` closes it on merge and
  belongs only on a PR that resolves it completely; for partial work a plain `#123` reference is
  enough, and a trivial change that needs no issue drops the line. Closing keywords act only on
  PRs targeting the default branch.
- When you make a user-facing change, record it in [`CHANGELOG.md`](CHANGELOG.md) under
  `## Unreleased`, following [Keep a Changelog](https://keepachangelog.com/): group the entry
  under `### Added`, `### Changed`, `### Deprecated`, `### Removed`, `### Fixed` or
  `### Security`, and end it with the PR number, `(#123)`. Start an entry that requires action
  from users with `**Breaking:**`. How the section becomes a release is in
  [`RELEASING.md`](RELEASING.md#changelog).

## AI-assisted contributions

AI coding assistants are welcome (see [`AGENTS.md`](AGENTS.md) for the agent setup), but
review thoroughly every line you submit. What does not change is who is answerable for the
result:

- **You are responsible for the quality of everything you submit, whatever tools produced it.**
  Read, understand and test the code before opening a PR — if you cannot explain why a change
  is correct, it is not ready.
- **Respect reviewers' time.** Review bandwidth is the scarcest resource in this project, and
  an unreviewed generated diff spends it faster than anything else.
- **Do a local review pass before requesting a human one.** Run the tests, the formatter and the
  linter, then follow the `code-quality` review procedure (see [`AGENTS.md`](AGENTS.md) for how to
  use it with your agent). Act on what these checks report.

We may close low-effort AI output without further explanation. Repeated low-effort submissions
from the same contributor may result in their future PRs not being considered.

## A typical workflow

1. Once, after cloning your fork, add the main repository as `upstream`:

   ```sh
   cd stellar-contracts
   git remote add upstream https://github.com/OpenZeppelin/stellar-contracts.git
   ```

   > NOTE: The directory `stellar-contracts` represents your fork's local copy.

2. Start every change from the current `upstream/main`, with a clean working tree. Fetch it and
   branch directly from it — this works regardless of which branch you are on:

   ```sh
   git fetch upstream
   git checkout -b fix/some-bug-short-description-123 --no-track upstream/main
   ```

   The issue number in the branch name (ex: `fix/typos-in-docs-123`) is for readability only;
   the PR is linked to the issue through its description (step 5).

3. Make your changes, add your files and update documentation. Run the checks below locally and
   make sure they pass. For external PRs, the checks on GitHub run once a maintainer approves
   them.

   ```sh
   # Format (nightly is required: rustfmt.toml uses unstable features).
   # CI runs the check below; drop `-- --check` to apply the formatting.
   cargo +nightly fmt --all -- --check

   # Lint (warnings are errors), with every feature enabled, so that feature-gated
   # code such as the `testutils` feature of stellar-accounts is linted too
   cargo clippy --all-targets --all-features -- -D warnings

   # Lint as CI runs it
   cargo clippy --release --locked --all-targets -- -D warnings

   # Tests
   cargo test

   # Coverage gate (needs cargo-llvm-cov)
   cargo llvm-cov --workspace --fail-under-lines 90

   # WASM release build, per package (toolchain versions: README, "Usage")
   stellar contract build --package <name>

   # Documentation
   cargo doc --all --no-deps

   # Unique error codes
   python3 .github/scripts/check_error_codes.py
   ```

   While iterating on one package, add `--package <name>` to the clippy and test commands, and
   replace `--all` with it in the formatter and documentation commands. The coverage gate applies
   to the whole workspace. For changes under `packages/confidential/circuits/`, also run
   the `nargo` commands in
   [`packages/confidential/GUIDELINES.md`](packages/confidential/GUIDELINES.md#noir-circuits).

4. Commit (signed) and push to your fork.

   ```sh
   git add .
   git commit -S -m "fix: some bug short description #123"
   git push -u origin fix/some-bug-short-description-123
   ```

5. Go to [OpenZeppelin/stellar-contracts](https://github.com/OpenZeppelin/stellar-contracts) in
   your web browser and issue a new pull request. Link the issue in the description as set out
   in *Commit and PR conventions*, and make sure all PR checks pass before requesting a review.

6. Maintainers will review your code and possibly ask for changes before it is pulled into the
   main repository. We'll check that all tests pass, review the coding style, and check for
   general code correctness. If everything is OK, we'll merge your pull request and your code
   will be part of OpenZeppelin Stellar Soroban Contracts.

   _IMPORTANT_: please pay attention to the maintainer's feedback, since it's a necessary step
   to keep up with the standards this project attains to.

## Tests

What every change must be tested with, and how tests are laid out, lives in
[`GUIDELINES.md`](GUIDELINES.md#testing). The coverage gate above is the only testing rule this
file owns.

## All set

If you have any questions, feel free to post them as an
[issue](https://github.com/OpenZeppelin/stellar-contracts/issues).

Finally, if you're looking to collaborate and want to find easy tasks to start, look at the
issues we marked as
["Good first issue"](https://github.com/OpenZeppelin/stellar-contracts/labels/good%20first%20issue).

Thanks for your time and code!
