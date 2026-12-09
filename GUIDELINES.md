# Guidelines

The single source of truth for coding conventions in this repository. It serves humans and AI
agents alike: contributors follow it by hand, and every review tool reads it instead of
restating the rules.

> Scope: **how** we write Rust for Soroban in this repo — naming, layout, idioms, testing,
> documentation. For **why** the library is shaped the way it is (design decisions, module
> layout, constraints), see [`ARCHITECTURE.md`](ARCHITECTURE.md).

These conventions target Rust (edition 2021) on the Soroban SDK and the toolchain versions
pinned in [`README.md`](README.md#usage). They apply to the Rust code under `packages/` and
`examples/`. Where this file is silent, follow idiomatic Rust as described by the
[Rust Style Guide](https://doc.rust-lang.org/style-guide/) and the
[Rust API Guidelines](https://rust-lang.github.io/api-guidelines/).

## Existing code is the reference

The rules below are derived from the established modules in `packages/access`,
`packages/contract-utils`, `packages/tokens` and `packages/governance`. Those packages are the
source of truth: a deviation counts as a violation only when the existing code consistently
follows the opposite pattern.

- Before writing or reviewing a file, read its closest existing sibling in full: the file whose
  purpose is nearest (what kind of module it is, which traits it touches, what state it
  manages). Compare file type to file type — a `mod.rs` against another `mod.rs`, a `storage.rs`
  against another `storage.rs`, a `test.rs` against another `test.rs`, an example `contract.rs`
  against another example `contract.rs`. Anything the new file does differently from its
  sibling is a discrepancy: possibly a violation, possibly a deliberate choice, always worth
  surfacing.
- When no good sibling exists, `packages/tokens/src/fungible` is the reference for style
  (ordering of sections, inline documentation style).
- When unsure whether a piece of code is wrong or just different, read two or three sibling
  modules first. If a pattern appears in at least one established module, it is the convention,
  even where it differs from this file. When two established modules disagree, or the code and
  this file disagree, raise the discrepancy (in the PR or in an issue) instead of picking a
  winner or silently rewriting.

## Naming

- **Crates**: `stellar-<scope>` (`stellar-access`, `stellar-tokens`). Rust module names are
  `snake_case`.
- **Errors**: a `#[contracterror]` enum named `<Module>Error` (`FungibleTokenError`,
  `AccessControlError`, `OwnableError`, `PausableError`) with `PascalCase` variants. Attributes
  and code numbering are covered in [Declaring errors](#declaring-errors).
- **Constants**: `UPPER_SNAKE_CASE`. TTL constants are named `<NAME>_EXTEND_AMOUNT` and
  `<NAME>_TTL_THRESHOLD` (see [TTL constants](#ttl-constants)).
- **Storage keys**: an enum named `<Module>StorageKey` (`FungibleStorageKey`,
  `AccessControlStorageKey`).
- **Events**: a struct named in `PascalCase`, in past-tense or noun form (`Transfer`, `Approve`,
  `RoleGranted`, `OwnershipTransferCompleted`, `Paused`), paired with a `snake_case`
  `emit_<event>` helper (see [Events](#events)).
- **`_no_auth` suffix**: low-level write functions that bypass authorization checks
  (`grant_role_no_auth`, `set_role_admin_no_auth`, `revoke_role_no_auth`). See
  [Authorization](#authorization).
- **`__constructor`**: contract constructors are named exactly `__constructor` (double
  underscore prefix), are defined inside the contract's inherent
  `#[contractimpl] impl <Contract> { ... }` block, and take `e: &Env` as the first parameter.

## Layout and section ordering

New code follows the existing folder structure; the repository map is in
[`ARCHITECTURE.md`](ARCHITECTURE.md#repository-layout).

### Module files

A library module that owns state lives in its own directory and follows this shape:

```text
<package>/src/<module>/
├── mod.rs       # docstring, trait (#[contracttrait]), errors, constants, events, public re-exports
├── storage.rs   # #[contracttype] storage keys + free functions implementing the logic
└── test.rs      # #[cfg(test)] mod test;
```

Ordering inside `mod.rs`:

1. Module-level docstring (`//!`) explaining purpose, structure and design (see
   [Documentation](#documentation)).
2. Sub-`mod` declarations (`mod storage;`, then `#[cfg(test)] mod test;`).
3. `use` imports, in a single grouped block (see [Imports](#imports)).
4. `pub use` re-exports of the items from `storage` (and any sub-modules) that form the
   module's public surface.
5. The trait definition with `#[contracttrait]`.
6. `// ################## ERRORS ##################` — the `#[contracterror]` enum.
7. `// ################## CONSTANTS ##################` — TTL constants etc.
8. `// ################## EVENTS ##################` — `#[contractevent]` structs, each
   paired with its `pub fn emit_*` helper.

Ordering inside `storage.rs`:

1. `use` imports.
2. The storage-key type(s) (`#[contracttype]`).
3. `// ################## QUERY STATE ##################` — read functions.
4. `// ################## CHANGE STATE ##################` — write functions (high-level
   first, then the low-level `_no_auth` variants).
5. `// ################## LOW-LEVEL HELPERS ##################` — internal helpers used by
   the section above.

The `// ################## NAME ##################` delimiter is the canonical form (18 hashes
on each side). Variations such as `// === NAME ===` or `// --- NAME ---` are violations and are
rewritten to the canonical form.

### Crate roots

- A package crate's top-level `lib.rs` is `#![no_std]` and contains only `pub mod` declarations
  and the crate-level docstring. No business logic. (`stellar-macros`, a procedural-macro crate,
  is exempt.) Two crates define a module at the crate
  root, so their `lib.rs` plays the role of `mod.rs`: `stellar-fee-abstraction` (its only
  module) and `stellar-confidential` (the token, next to the `auditor`, `compliance` and
  `verifier` modules).
- An example crate's top-level `lib.rs` is `#![no_std]` and `#![allow(dead_code)]`, followed by
  `mod contract;` and `#[cfg(test)] mod test;`.

### Packages and manifests

- All library packages are `#![no_std]`: do not reach for `std`. `[dependencies]` must not pull
  in `std`-only crates; `[dev-dependencies]` may (`soroban-sdk` with `testutils`). The one
  exception is `stellar-macros`, a procedural-macro crate (`[lib] proc-macro = true`) that runs
  at compile time.
- Workspace fields use the `field.workspace = true` shorthand (`edition.workspace = true`,
  `version.workspace = true`, `license.workspace = true`, `repository.workspace = true`,
  `authors.workspace = true`).
- Library packages declare `[lib] crate-type = ["lib", "cdylib"]` and `doctest = false`, set
  `publish = true`, and have a `description = "..."`. `stellar-macros` declares
  `proc-macro = true` in place of the `crate-type`.
- Example packages declare `[lib] crate-type = ["cdylib"]` and `doctest = false`, set
  `publish = false`, and have no `description`. An example that another example's tests import
  (the governor and timelock-controller examples) adds `"rlib"`.
- Every package declares `[package.metadata.stellar] cargo_inherit = true`.
- Workspace-level dependencies are pulled in with `{ workspace = true }` — no inline versions in
  member `Cargo.toml` files. `examples/upgradeable/v1` is the exception: it pins `v0.7.2` on
  purpose, as the pre-migration contract of the upgrade example, and is never bumped.
- Do not introduce a new dependency without justification.

## Imports

- `rustfmt.toml` sets `imports_granularity = "Crate"` and `group_imports = "StdExternalCrate"`.
  Hand-written import blocks must fit that style: one grouped `use` per crate, with the
  std / external / crate groups separated by a blank line.
- Import the items a file uses directly instead of re-pathing through the crate at every call
  site. When both the module path and the trait are needed:

  ```rust
  use stellar_access::access_control::{self as access_control, AccessControl};
  ```

- Do not use wildcard imports (`use foo::bar::*;`).
- Avoid the `super` keyword, both in code and in inline documentation. Always write the full
  concrete path instead (`crate::fungible::...`).

## Functions and errors

### Signatures

- Public library functions that use the environment take `e: &Env` as the first parameter
  (after `self` on a method), then borrowed `&Address` arguments. Only a pure value helper that
  needs no environment, such as `Wad::from_raw`, omits it.
- Trait methods exposed to contracts take owned `Address` values and convert them to borrows
  when delegating: `Self::ContractType::transfer(e, &from, &to, amount)`.
- Composability over self-transfers: library functions return objects / values rather than
  calling `transfer::*` internally. The caller decides what to do with the result.

### Raising errors

- Always raise contract errors with `panic_with_error!(e, ErrorEnum::Variant)`. Bare `panic!`,
  `unreachable!` and `unwrap()` are violations in non-test code. (`clippy.toml` sets
  `allow-unwrap-in-tests = true`, so test code is fine.)
- `expect("...")` is acceptable for invariants the surrounding code has just established. The
  message must explain *why* the value is guaranteed to be present, not what it is.
- How errors are documented is covered in [Documentation](#documentation).

### Declaring errors

```rust
#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum FungibleTokenError {
    InsufficientBalance = 100,
    InsufficientAllowance = 101,
    // ...
}
```

- Error enums carry exactly these attributes: `#[contracterror]`,
  `#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]` and `#[repr(u32)]`.
- Numeric codes come from the allocation in [`ARCHITECTURE.md`](ARCHITECTURE.md#error-codes), which
  sets out the blocks, the code a new variant or a new enum takes, the retired codes, and the
  uniqueness rule. Do not invent a range outside that allocation.

## Idioms and patterns

These are the Soroban-specific patterns the library standardises on. The reasoning behind them
is in [`ARCHITECTURE.md`](ARCHITECTURE.md).

### Storage and TTL

Three storage tiers, each with a clear purpose:

- **`instance`** — contract-wide singletons that live as long as the contract: metadata,
  owner/admin, pause flag.
- **`persistent`** — long-lived per-key data: balances, role memberships, role enumeration,
  NFT ownership.
- **`temporary`** — time-bounded data with a caller-specified expiry: allowances, pending
  admin/ownership transfers.

Storage keys:

- The storage-key enum is annotated `#[contracttype]`. Parameterised variants either inline
  their data (`Balance(Address)`) or wrap a named struct (`Allowance(AllowanceKey)`, where
  `AllowanceKey` is a `#[contracttype] pub struct AllowanceKey { ... }`).
- The enum is defined once in `storage.rs` and re-exported via `pub use` from `mod.rs`.
  Duplicate definitions across files are a violation.

Missing entries:

- Reads must default sensibly when the entry is missing — `0` for balances and counts, an empty
  `Vec` for collections, `None` for optional pointers, a default struct for allowances.
- `panic_with_error!` on a missing read is only correct for required setup data (metadata,
  admin), where absence is a real error.

#### TTL on library-owned entries

**Library-owned `persistent` entries extend their TTL on read, not on write.** Every read
function that successfully fetches such an entry must call `extend_ttl` immediately after. A
write extends the TTL only where it overwrites entries that are not read first: an overwrite
keeps the previous expiry, so token removal in `packages/fee-abstraction/src/storage.rs`, the
model, re-aligns both the slot it moves a token into and that token's index entry. The canonical
pattern on read:

```rust
if let Some(value) = e.storage().persistent().get::<_, T>(&key) {
    e.storage().persistent().extend_ttl(&key, FOO_TTL_THRESHOLD, FOO_EXTEND_AMOUNT);
    value
} else {
    Default::default()
}
```

For functions that return `Option<T>`:

```rust
e.storage().persistent().get(&key).inspect(|_| {
    e.storage().persistent().extend_ttl(&key, FOO_TTL_THRESHOLD, FOO_EXTEND_AMOUNT)
})
```

When the value itself is not used:

```rust
if e.storage().persistent().has(&key) {
    e.storage().persistent().extend_ttl(&key, FOO_TTL_THRESHOLD, FOO_EXTEND_AMOUNT);
}
```

The argument order is always `(&key, TTL_THRESHOLD, EXTEND_AMOUNT)`. Reversing it is a bug.

`temporary` entries are the exception, because they carry a caller-specified expiry: the write
sets their TTL from the `live_until_ledger` it was given, and reads do not extend it. Allowances
(`Base::set_allowance` in `packages/tokens/src/fungible/storage.rs`) and pending role transfers
(`packages/access/src/role_transfer/storage.rs`) are the models.

#### TTL on `instance` storage

- **`instance` TTL is the contract developer's responsibility, not the library's.** Library
  modules expose `INSTANCE_TTL_THRESHOLD` and `INSTANCE_EXTEND_AMOUNT` as sane defaults but
  never call `e.storage().instance().extend_ttl(...)` themselves. The reasoning is in
  [`ARCHITECTURE.md`](ARCHITECTURE.md#ttl-management).
- **Utility modules with caller-managed instance state do not extend TTL on read.** The
  pausable module is the canonical example: its `paused()` reader deliberately does not call
  `extend_ttl`, because the contract using pausable already manages its instance TTL. A new
  utility that stores a single `instance` flag follows this pattern and adds an explanatory
  `// NOTE: ...` comment.

#### TTL constants

TTL constants follow this trio:

```rust
const DAY_IN_LEDGERS: u32 = 17280;
pub const FOO_EXTEND_AMOUNT: u32 = N * DAY_IN_LEDGERS;
pub const FOO_TTL_THRESHOLD: u32 = FOO_EXTEND_AMOUNT - DAY_IN_LEDGERS;
```

`DAY_IN_LEDGERS` is local (non-`pub`); `*_EXTEND_AMOUNT` and `*_TTL_THRESHOLD` are `pub`.

### Authorization

- **High-level and low-level halves.** A high-level function handles its own authorization via
  `<address>.require_auth()` and makes sure the event is emitted. A `_no_auth` function never
  requires authorization; when its event names the caller, it accepts a `caller: &Address`
  purely for that event (`grant_role_no_auth`). A low-level helper such as `Base::set_allowance`
  handles neither authorization nor events. Do not mix the two halves: calling `require_auth()`
  inside a `_no_auth` function, or omitting it from the high-level entry point, is a violation.
  The reason for the split is in [`ARCHITECTURE.md`](ARCHITECTURE.md#dual-layer-architecture).
- **Never call `require_auth()` twice on the same address in one invocation** — Soroban
  panics. This is why `#[has_role]` / `#[has_any_role]` exist alongside `#[only_role]` /
  `#[only_any_role]`:
  - `only_*` injects `require_auth()`. Use it when the function body does not already require
    auth.
  - `has_*` does **not** inject `require_auth()`. Use it when the body (or the `Base::` helper
    it delegates to) already does.

  Combining `require_auth()` with an `#[only_*]` macro on the same account is a violation.
- **Functions that skip authorization on purpose** (e.g. `Base::mint`, `pausable::pause`,
  `set_admin`, `set_owner`, `Base::set_metadata`, and every `_no_auth` function) must carry a
  `# Security Warning` block in their docs that explains the missing check and names the
  recommended caller context.
- **Constructor responsibilities.** `__constructor` is the only place where one-shot setters
  (`set_owner`, `set_admin`, ...) may be called without auth. Calling them outside the
  constructor without an auth check is a violation.
- **Two-step transfers for sensitive ownership.** A new module hands over an admin or owner role
  through `role_transfer`, never in a single call and never with a mechanism of its own. The
  protocol and the reasoning are in
  [`ARCHITECTURE.md`](ARCHITECTURE.md#two-step-transfers-of-privileged-roles).

### Macros

The macros in `stellar-macros` are the canonical way to express access control on contract
entry points:

| Macro | Effect |
| --- | --- |
| `#[only_admin]` | Admin-only; calls `enforce_admin_auth`. |
| `#[only_owner]` | Owner-only; calls `enforce_owner_auth`. |
| `#[only_role(addr, "role")]` | Role check plus `require_auth()` on `addr`. |
| `#[has_role(addr, "role")]` | Role check, **no** `require_auth()`. |
| `#[only_any_role(addr, [...])]`, `#[has_any_role(addr, [...])]` | Same idea, multiple roles. |
| `#[when_paused]`, `#[when_not_paused]` | Pausable guards. |

- Pick the version that matches the auth flow already inside the function (see
  [Authorization](#authorization)).
- Re-implementing these checks by hand when a macro fits — e.g. inlining
  `caller.require_auth(); if owner != caller { panic_with_error!(...) }` — is a violation.
- **First-argument requirement**: all of these macros require the function's first argument to
  be `Env` or `&Env`. Putting another argument first is the most common bug.
- The bar for adding a new macro is set in
  [`ARCHITECTURE.md`](ARCHITECTURE.md#principles-for-introducing-new-macros).

### Traits and contract types

- The methods of a new module that contracts are expected to implement belong in a trait. They
  are not implemented directly on the contract with the storage functions; the contract
  implements the trait instead.
- Unless there is a good reason not to, every trait method has a default implementation that
  uses the relevant storage functions.
- Library traits that contracts implement are annotated `#[contracttrait]`. Default method bodies
  delegate either to a free function in the same module (`storage::has_role(e, &account, &role)`) or
  to the associated contract type (`Self::ContractType::transfer(e, &from, &to, amount)`). A trait
  that only declares a client interface, such as `Upgradeable` or the RWA `ClaimIssuer`, is
  annotated `#[contractclient(name = "...")]` instead.
- Token-style traits use the `type ContractType: ContractOverrides;` associated-type pattern, which
  selects the extension set (`Base`, `AllowList`, `BlockList`, `Enumerable`, `Consecutive`, ...) and
  rejects conflicting combinations at compile time. The design is explained in
  [`ARCHITECTURE.md`](ARCHITECTURE.md#trait-based-design-with-associated-types).

  ```rust
  #[contracttrait]
  pub trait FungibleToken {
      type ContractType: ContractOverrides;

      fn transfer(e: &Env, from: Address, to: MuxedAddress, amount: i128) {
          Self::ContractType::transfer(e, &from, &to, amount);
      }
  }
  ```

- Adding a new contract-type variant requires:
  1. A unit struct (`pub struct MyVariant;`).
  2. An `impl ContractOverrides for MyVariant { /* overrides */ }`.
  3. Compatibility documentation in the trait docstring listing which extensions can and
     cannot co-exist with it.
- In examples and downstream contracts:
  - `#[contractimpl(contracttrait)]` goes on `impl <Trait> for Contract`, so the macro picks up
    the default method bodies of the `#[contracttrait]`. The `impl` of a `#[contractclient]`
    trait such as `Upgradeable`, which has no default bodies, takes plain `#[contractimpl]`.
  - Plain `#[contractimpl]` goes on the contract's own inherent `impl` block (the one with
    `__constructor` and any helpers that are not part of a trait).

  Reversing the two is a common mistake and a violation.

### Events

- All events are defined with `#[contractevent]` and `#[derive(Clone, Debug, Eq, PartialEq)]`.
  Topic fields are tagged `#[topic]` and appear first in the struct, before non-topic fields.
- The `topics = ["..."]` and `data_format = "single-value"` attributes are allowed for SEP-41 /
  cross-event-symbol compatibility (e.g. `MuxedTransfer` reuses the `"transfer"` topic;
  `Transfer`'s data is a bare `i128`). Use them only when matching an external standard — do
  not introduce them for new internal events.
- Every event struct is paired with a `pub fn emit_<snake_case>(e: &Env, ...)` helper in
  `mod.rs` that constructs the struct (`.clone()`-ing reference arguments) and then calls
  `.publish(e)` — even for empty events (`Paused {}.publish(e)`).
- Do not call `.publish(e)` directly from `storage.rs`. Inline `Event { ... }.publish(e)` calls
  scattered through the storage layer are funneled through the helper in `mod.rs`.

### Cost model and style

- **Reads are free; writes are expensive.** Optimise for fewer writes, not fewer reads. A
  read-then-decide-then-write pattern is preferred over always-write.
- **Computation is cheap; developer experience is expensive.** Idiomatic, declarative Rust
  beats hand-rolled loops and bit-fiddling unless there is a measured cost reason. The
  `enumerable` and `consecutive` extensions are the reference for the right balance.
- Prefer declarative code over imperative code wherever applicable, and aim for the most
  idiomatic Rust.
- Use existing types and functions when possible instead of adding new ones.

The cost reasoning behind the first two rules is in
[`ARCHITECTURE.md`](ARCHITECTURE.md#performance-considerations).

## Testing

Tests are written not only to verify the correctness of the target code but to be
comprehensively reviewed by other programmers. For code that secures value, the quality of the
tests matters as much as the code itself, and they are held to the same standards of clarity.
Every addition or change to the code comes with relevant and comprehensive tests. Unit tests
are mandatory for every new feature; whether a change also needs an integration test is
decided in review — when unsure, open the PR and ask. The coverage gate itself is set in
[`CONTRIBUTING.md`](CONTRIBUTING.md#code-quality-standards).

- Tests live in a `test.rs` file alongside the module they exercise, gated behind
  `#[cfg(test)] mod test;` in the parent `mod.rs` (or `lib.rs` for examples). A module whose
  tests outgrow one file splits them into a `test/` directory with its own `mod.rs`, as
  `packages/accounts/src/smart_account/test/` does.
- Test files start with `extern crate std;`, followed by the imports.
- Setup uses `Env::default()`, `Address::generate(&e)`, and `e.register(MockContract, ())`
  (library) or `e.register(ExampleContract, (...))` (example with constructor arguments).
- Library-internal calls go inside `e.as_contract(&address, || { ... })`. Example tests go
  through the generated client (`ExampleContractClient::new(&e, &address)`).
- Authorization in tests uses `e.mock_all_auths()`. Do not hand-build auth payloads unless the
  test is specifically about the auth machinery.
- Event assertions compare the emitted entry against the typed `#[contractevent]` struct
  serialized with `.to_xdr(&e, &address)`, and check the number of events:

  ```rust
  let events = e.events().all();
  assert_eq!(events.events().len(), 1);
  assert_eq!(
      events.events().first().unwrap(),
      &Transfer { from: from.clone(), to: to.clone(), amount }.to_xdr(&e, &address),
  );
  ```

  Use `.first()` for index 0 and `.get(i)` for later events (clippy's `get_first` rejects
  `.get(0)`). Hand-decoding topics/data out of `e.events().all()` field by field is a
  violation — build the event struct and let `to_xdr` produce the wire form.
- Panic tests use the numeric form `#[should_panic(expected = "Error(Contract, #<code>)")]`.
  The numeric code must match the `#[repr(u32)]` value of the expected enum variant.
  String-pattern panics (`#[should_panic(expected = "InsufficientBalance")]`) are a violation.
- A new public function without test coverage is a violation.
- A change does not reduce coverage: when it removes or invalidates tests, restore the coverage
  in the same change.

## Linting and formatting

- `cargo fmt` and `cargo clippy` are followed strictly and enforced in CI. The detailed rules
  are in [`rustfmt.toml`](rustfmt.toml) and [`clippy.toml`](clippy.toml).
- Formatting requires **nightly** `rustfmt`, because `rustfmt.toml` sets
  `unstable_features = true`. Everything else builds on the stable toolchain pinned in
  [`rust-toolchain.toml`](rust-toolchain.toml).
- Clippy runs on all targets, and warnings are errors.
- `#[allow(...)]` attributes that silence clippy or compiler warnings are a violation. Resolve
  every warning by fixing the underlying code. The only suppression these guidelines prescribe
  is `#![allow(dead_code)]` in an example crate's `lib.rs` (see [Crate roots](#crate-roots)).
- If a warning genuinely cannot be addressed (e.g. an upstream `soroban-sdk` macro emits
  something unavoidable), stop and raise it with the maintainers instead of suppressing it. An
  AI agent escalates to its user.

The commands are listed once, in [`CONTRIBUTING.md`](CONTRIBUTING.md#a-typical-workflow).

## Documentation

- Use triple-slash `///` for items rendered in rustdoc and double-slash `//` for inline notes.
  JavaDoc-style `/** */` is not used.
- Every public item gets at least a one-line summary. Functions that take or produce
  non-trivial values get the full block of sections.
- Each public function's doc comment uses this section order: `# Arguments` → `# Errors` →
  `# Events` → `# Notes` → `# Security Warning`. Skip any section that does not apply, but do
  not reorder them.
- `# Errors` is present on every public function that can panic. Each bullet has the form
  ``[`ModuleError::Variant`] - <one-sentence reason>``. For a function that delegates, write
  ``refer to [`other_function`] errors.``
- `# Events` is present on every function that emits an event, in this form:

  ```rust
  /// # Events
  ///
  /// * topics - `["transfer", from: Address, to: Address]`
  /// * data - `[amount: i128]`
  ```

- `# Security Warning` is mandatory on functions that skip authorization on purpose (see
  [Authorization](#authorization)).
- Trait methods in `mod.rs` and functions in `storage.rs` follow a rigid inline documentation
  style. Use `mod.rs` and `storage.rs` in `packages/tokens/src/fungible` as the examples.
- The module-level `//!` docstring at the top of each `mod.rs` explains the purpose, the
  structure and any non-obvious design choices (the dual-layer high/low-level split, mutual
  exclusivity of extensions, the contract-developer-owned `instance` TTL, etc.). A new library
  module without one is a violation.
- The documentation build (the command is in
  [`CONTRIBUTING.md`](CONTRIBUTING.md#a-typical-workflow)) must run cleanly, with no broken
  intra-doc links. When a public item is renamed, update every ``[`OldName`]`` reference in
  docstrings.

## Package-specific guidelines

A package may add conventions of its own in a `GUIDELINES.md` next to its sources. Such a file
applies **in addition to** this one, to everything under its directory.

- [`packages/confidential/GUIDELINES.md`](packages/confidential/GUIDELINES.md) — applies to any
  change under `packages/confidential/`: the confidential token crate, its Noir circuits and
  its specification in `docs/`. It covers canonical encoding of proof inputs, how code cites
  the specification, the test mocks, the `nargo` workflow and the rules for the documentation
  set.
