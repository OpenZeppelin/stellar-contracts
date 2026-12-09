---
name: code-quality
description: Review or improve changed code, documentation and configuration against this repository's written conventions and design constraints. Use when asked for a code-quality, style, conventions or consistency review of a module, package or pull request.
---

# Code quality

Review the requested files against the repository's own sources of truth. Run repository commands
from the repository root, unless the document that lists a command names another directory.

1. Identify the files in scope from the user's path or request. A workspace package name (for
   example `stellar-tokens`) means that package's directory. With no path, compare the current
   branch with the base branch of its pull request, if there is one, and include staged, unstaged
   and untracked changes. For a stacked pull request, use its immediate parent branch rather than
   the stack's trunk. If there is no pull request, identify the intended base from the local
   branch context and state your choice; do not assume it is `main`. Review the changed source,
   documentation and configuration files, excluding generated files only when the repository
   documents them. If there are no files in scope, say so.
2. Read the files in scope in full, and the applicable parts of
   [`GUIDELINES.md`](../../../GUIDELINES.md), [`ARCHITECTURE.md`](../../../ARCHITECTURE.md) and
   [`CONTRIBUTING.md`](../../../CONTRIBUTING.md). When a file belongs to a package listed under
   [Package-specific guidelines](../../../GUIDELINES.md#package-specific-guidelines), read that
   package's guidelines too. Where the guidelines name an existing module as the model for a kind
   of file, read that module as well. Use the toolchain in
   [`README.md`](../../../README.md#usage) and the commands in
   [`CONTRIBUTING.md`](../../../CONTRIBUTING.md#a-typical-workflow).
3. Report concrete findings with a file and line and a proposed correction. For a convention
   finding, name the document section it rests on. For a functional defect — a wrong condition,
   a broken link, a failing test — give the evidence instead: the code path, the failing test or
   a reproduction; it counts even when no document covers it. Report a departure from a
   comparable existing module that no document covers as a discrepancy to confirm, separately
   from the convention findings. Do not present an unwritten preference as a repository rule. If
   the documents are silent on a point, or the established code contradicts them, identify that
   gap rather than guessing.
4. If the user asked only for a review, report findings without changing files. If the user
   asked to improve or fix the code, check `git status` first and ask before mixing fixes into
   unrelated uncommitted changes. When the request does not say which findings to fix, list them
   and ask whether to apply all of them, go through them one by one, or stop at the report. Make
   the supported corrections, then run the formatter, linter, test, coverage, build and
   documentation checks from `CONTRIBUTING.md` that apply to the change, limited to the affected
   packages where the commands allow it. When a check still reports a problem the fix cannot
   resolve, follow what `GUIDELINES.md` says about it rather than working around the check.
   State any checks that could not run and why.
