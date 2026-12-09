---
name: version-bump
description: Bump the stellar-contracts version across the READMEs, the Cargo.toml files and the Cargo.lock files, and update the package lists when packages were added or removed, following RELEASING.md. Use for steps 1–2 of the release skill, or on its own when asked to bump the version or prepare the version change of a release PR.
---

# Version bump

Steps 1–2 of the `release` skill; also runnable on its own. What to change is defined in
[The release PR](../../../RELEASING.md#the-release-pr) of `RELEASING.md` (**Version bump** and
**Packages added or removed**); read it before starting and follow it exactly.

1. Ask for the new version, and confirm the old one (`[workspace.package] version` in the root
   `Cargo.toml`). The working tree must be clean. If the new version is a release candidate,
   stop: per [Versions and release candidates](../../../RELEASING.md#versions-and-release-candidates)
   it gets no version bump.
2. List every file those two parts of `RELEASING.md` name for this release line, and what will
   change in each. If a package is new or about to be published for the first time, ask which
   packages should be published. Wait for confirmation before editing.
3. Make the changes exactly as `RELEASING.md` describes them.
4. Run its verification commands and show their output together with `git diff --stat`; explain
   any remaining hit.

When run from `release`, return to its step 3; the changelog and the audit report are not part of
this skill.
