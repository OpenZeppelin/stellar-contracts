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
  messages: `type(scope): summary`, e.g. `fix(vesting): reject zero-duration schedules`.
- **Never add a `Co-Authored-By` trailer for an AI assistant.** Add one only for a human
  co-author — you are accountable for everything you submit under your own name, whatever
  tools helped produce it.
- Keep the summary short and imperative, and explain the *why* in the body when it is not
  obvious from the diff.
- Write the PR description following
  [`.github/pull_request_template.md`](.github/pull_request_template.md): the `Fixes #` line, a
  short description of the change, and the PR checklist. Do not invent a "Test plan" section —
  it is not part of the template.
- Link the issue in the PR description: `Fixes #123` / `Resolves #123` closes it on merge and
  belongs only on a PR that resolves it completely; for partial work a plain `#123` reference is
  enough. Closing keywords act only on PRs targeting the default branch.
- When you make a user-facing change, record it in [`CHANGELOG.md`](CHANGELOG.md) under
  `## Unreleased`, grouped by change type (`### Added` / `Changed` / `Fixed` / ...), following
  [Keep a Changelog](https://keepachangelog.com/), and reference the PR number.

## AI-assisted contributions

We welcome contributions regardless of how they are written — including with the help of AI coding assistants. That said, AI-generated code requires the same level of scrutiny as any other code, and in practice it often requires *more*.

Even capable AI models frequently produce subtle mistakes: incorrect assumptions about library conventions, unnecessary abstractions, hallucinated APIs, or code that compiles but doesn't align with the project's design. These issues are not always obvious at first glance, but they add up quickly during review.

**What we expect from AI-assisted contributions:**

- **You are responsible for the code you submit.** Treat AI output as a first draft, not a finished product. Review it thoroughly, understand every line, and verify that it follows the conventions of this library.
- **Run the full CI pipeline locally before opening a PR.** At a minimum, ensure that `cargo test`, `cargo clippy`, and `cargo fmt` all pass. The [workflow section below](#a-typical-workflow) has the exact commands.
- **Match the library's patterns and style.** All code submitted to this repository, whether written by hand or with the help of an AI assistant, is expected to follow the conventions documented in [`GUIDELINES.md`](GUIDELINES.md). The rules cover module and file layout, naming, storage TTL patterns, the `#[contracttrait]` / `ContractType` pattern, error / event / section ordering, the high-level vs `_no_auth` authorization split, macro selection (`only_*` vs `has_*`), testing, and more. PRs that violate these conventions may be rejected. This file is not only designed for AI, it is also human-readable, so we strongly advise you to read it if it is your first contribution to our repository.

**What happens with low-effort, unreviewed submissions:**

Our team has limited time and a tight development schedule. When a PR is clearly unreviewed AI output — full of basic mistakes, inconsistent style, or misaligned design — we cannot justify the time it takes to review it. In such cases:

- The PR will be closed without a detailed review.
- Repeated low-effort submissions from the same contributor may result in future PRs not being considered (blacklisting the author).

This is not about discouraging AI usage — it's about respecting everyone's time. A good contribution, whether written by hand or with AI assistance, should feel like it has already been reviewed by someone who understands the library.

We genuinely want to encourage external contributions, and we are always happy to help you get your PR across the finish line. If something is unclear or you are unsure about a design choice, open an issue or ask in the PR — we'd much rather help early than close a PR late.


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
   git checkout -b fix/some-bug-short-description-123 upstream/main
   ```

   The issue number in the branch name (ex: `fix/typos-in-docs-123`) is for readability only;
   the PR is linked to the issue through its description (step 5).

3. Make your changes, add your files and update documentation. Run the tests, the formatter
   and the linter locally and make sure they pass. For external PRs, the checks on GitHub run
   once a maintainer approves them.

   ```sh
   # Format (NIGHTLY required — rustfmt.toml uses unstable_features)
   cargo +nightly fmt --all -- --check

   # Lint
   cargo clippy --all-targets --all-features -- -D warnings

   # Lint (warnings are errors in CI)
   cargo clippy --release --locked --all-targets -- -D warnings

   # Test the workspace
   cargo test

   # Coverage (CI threshold: 90% line coverage)
   cargo llvm-cov --workspace --fail-under-lines 90

   # WASM release build (per-package; plain `cargo build --target wasm32v1-none`
   # fails since soroban-sdk 28 — spec shaking needs stellar-cli >= 25.2.0)
   stellar contract build --package <name>

   # Documentation checks
   cargo doc --all --no-deps

   # Error codes (CI fails on a code shared by two #[contracterror] enums)
   python3 .github/scripts/check_error_codes.py
   ```

   When iterating, prefer `--package <name>` to avoid rebuilding the whole workspace. The
   `nargo` commands for the Noir circuits are in
   [`packages/confidential/GUIDELINES.md`](packages/confidential/GUIDELINES.md#noir-circuits).

4. Commit (signed) and push to your fork.

   ```sh
   git add .
   git commit -S -m "fix: some bug short description #123"
   git push origin fix/some-bug-short-description-123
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
