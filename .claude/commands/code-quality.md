---
name: code-quality
description: >
  Review and (optionally) fix Rust source files against the OpenZeppelin
  Stellar Contracts Code Quality Checklist. Use this skill whenever the user
  wants to audit, review, or improve code quality of a Stellar/Soroban
  contract or library module, or mentions "/code-quality". Triggers on
  phrases like "check code quality", "review stellar style", "review soroban
  contract", "fix stellar style".
user_invocable: true
---

# OpenZeppelin Stellar Contracts — Code Quality Checklist

Reviews `.rs` files in this workspace for convention violations and either
reports them or fixes them in place — the user picks.

This is a local maintainer tool. It is not wired into CI.

## Usage

- `/code-quality` — review the file(s) changed on the current branch
  (`git diff main...HEAD --name-only`, plus any uncommitted edits).
- `/code-quality <path>` — review a specific file or directory.
- `/code-quality <package-name>` — review a workspace member by package name
  (e.g. `stellar-tokens`).

## Workflow

### 1. Check working tree

```bash
git rev-parse --abbrev-ref HEAD
git status --short
```

If the working tree is dirty, warn the user and ask whether to:

- Continue (the quality-fix commit will mix with their unrelated changes).
- Stash first, run the skill, then unstash.
- Abort.

Do not silently mix unrelated changes. If the current branch is `main`, do
not commit there — require a new branch (handled in step 6).

### 2. Discover the file set

If a path or package name was provided, expand it:

- Path → glob `**/*.rs` under it, excluding `target/`.
- Package name → look up the package in the workspace `Cargo.toml`, then
  glob `**/*.rs` under its `src/`.

If no argument was given, derive the file set from git:

```bash
git merge-base main HEAD                                          # base
git diff $(git merge-base main HEAD) HEAD --name-only             # committed
git diff --name-only ; git ls-files --others --exclude-standard   # uncommitted
```

Filter to `*.rs` under `packages/` and `examples/`. If empty, report "no
Rust files in scope" and stop.

Read every file in scope before checking rules — partial reads produce
partial reviews.

### 3. Identify violations & discrepancies

Walk the file set against **two** reference points:

1. **The rules in [`GUIDELINES.md`](../../GUIDELINES.md#rules).** These are the codified
   conventions — explicit, named, and stable.
2. **The closest existing sibling in the repo.** For each file under
   review, pick the most relevant established counterpart and read it
   in full as the working "ground truth". Anything the new file does
   differently from its sibling is a *discrepancy* — possibly a
   violation, possibly a deliberate choice, but always worth surfacing.

How to pick the sibling: judge by context and relevancy.
Read the file under review, understand what it is doing (what kind of
module, which traits it touches, what state it manages), then scan the
repo for the existing file whose purpose is closest. For example, if it
is a token, a good example may be `packages/tokens/src/fungible`.
Always compare file type to file type — a `mod.rs` against another
`mod.rs`, a `storage.rs` against another `storage.rs`, a `test.rs`
against another `test.rs`, an example `contract.rs` against another example
`contract.rs`.

If no good sibling exists take `packages/tokens/src/fungible` for the base
example for styling (ordering of sections, inline documentation style, etc.).

Build a numbered list of findings. Each entry has:

- **file path** (repo-relative)
- **line number** (or line range)
- **kind** — either `rule:<short-rule-name>` or
  `discrepancy:<reference-file-path>`
- **finding** — what differs and why it matters
- **fix** — one or two sentences describing what should change

### 4. Choose an action

Tell the user how many findings were collected and ask which mode to
run in:

1. **Apply all** — apply every fix in one pass without further prompts.
   Stop only on a tool error or a finding the skill cannot fix on its
   own.
2. **One-by-one** — walk the findings in order. For each, describe it
   (file, line, what's wrong, what the proposed edit would do), then
   ask the user to approve before editing. Findings the user skips are
   recorded in the final report so they can be revisited.
3. **Report only** — print the full list of findings and stop. Do not
   edit anything. Skip directly to step 7.

The user may also cancel entirely; in that case stop without further
action.

If the list is empty, say so plainly and stop:

> ✅ No violations or discrepancies found in <N> file(s).

### 5. Apply fixes

Use the `Edit` tool. After all edits, run from the repo root:

```bash
# Format (NIGHTLY required — rustfmt.toml uses unstable_features)
cargo +nightly fmt --all

# Clippy with all-targets, warnings as errors
cargo clippy --release --locked --all-targets --package <name> -- -D warnings
```

Both must succeed. If clippy reports a warning the skill cannot reasonably
fix on its own, stop and escalate to the user. Do not paper it over with
`#[allow(...)]` — that is itself a violation (see the "Lint suppression"
rule in [`GUIDELINES.md`](../../GUIDELINES.md#lint-suppression)).

### 6. Build, test, doc

```bash
# WASM release build — catches no_std and target-specific issues
stellar contract build --package <name>

# Unit + integration tests
cargo test --package <name>

# Doc check (no_deps so we don't pull in the world)
cargo doc --no-deps --package <name>
```

CI runs `cargo llvm-cov --workspace --fail-under-lines 90`. If a fix
removes test coverage, restore it before finishing.

### 7. Report

Summarise what changed, grouped by file. If nothing was edited (report-only
or no violations), there is nothing to summarise — say so and stop.

## Important notes

- Never add a `Co-Authored-By` trailer to commits.
- The PR body must follow the repo's `pull_request_template.md` shape:
  `Fixes #???` line, a short description, and the `#### PR Checklist`
  block. Do not invent a "Test plan" section — it is not part of the
  template.
- When unsure whether a piece of code is "wrong" or just "different", read
  two or three sibling modules first. The library is consistent enough
  that real violations stand out; if a pattern appears in at least one
  established module, it is the convention, even if it differs from what
  the rule list in `GUIDELINES.md` suggests — surface the discrepancy to the user
  instead of silently rewriting.
