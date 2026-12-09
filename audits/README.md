# Audits

The security audit reports archived in this directory, each tied to the exact code it covered.
The report files live alongside this index; how they are named is in
[`RELEASING.md`](../RELEASING.md#audit-reports).

Each report has one row, and covers only the code named in it. Later releases and changes on
`main` need their own review.

A row takes one of two shapes: a full audit pinned to one commit, or a diff audit between a base
and a head commit, labelled `<base> → <head>` and linked as the two-dot compare `<base>..<head>`.
A report that audits two ranges lists both. Every report after `v0.1.0-rc` is a diff audit: it
reviews changes made since the base commit it names, not the whole codebase. The compare link
identifies the two snapshots; the scope section of the PDF says what was reviewed, which is not
always every change between them and can include unchanged components, and the Scope column only
summarizes the main areas.

How to read the columns:

- **Date** is the month printed on the cover of the report.
- **Target** is the release the report was prepared for, as its title names it. The covers of
  the `v0.6.0`, `v0.7.0` and `v0.8.0` reports call that release a release candidate ("RC").
- **Commit** is the audited commit or range exactly as the report states it. The audited head is
  usually a release-candidate tag, not the final release tag: `01dbcb5` is `v0.1.0-rc`, `fc03869`
  `v0.2.0-rc`, `cf05a5d` `v0.3.0-rc.2`, `028c429` `v0.5.0-rc.2`, `7b14668` `v0.5.0-rc.3`,
  `0a89f54` `v0.6.0-rc.2` and `239a2a7` `v0.7.0-rc.1`. The two `v0.8.0` heads carry no tag; both
  are ancestors of `v0.8.0`.
- **Auditor** is the firm named on the report.

| Date | Target | Commit | Auditor | Scope | Links |
| ---- | ------ | ------ | ------- | ----- | ----- |
| February 2025 | v0.1.0-rc | [`01dbcb5`](https://github.com/OpenZeppelin/stellar-contracts/tree/01dbcb53d3992570dba5faf517a3d0502ebf1254) | OpenZeppelin | Release audit: fungible token with the `burnable`, `metadata` and `mintable` extensions; `pausable` utility and its macros | [🔗](./2025-02-v0.1.0-rc.pdf) |
| July 2025 | v0.2.0 | [`ca8da91 → fc03869`](https://github.com/OpenZeppelin/stellar-contracts/compare/ca8da91731574fdcf9bfd31b4f9360e5ef1c878c..fc038699a1e58e93d428b9e2b6e48a954b663c73) | OpenZeppelin | Release audit (diff): upgradeability framework, fungible `capped` extension, non-fungible token, default-impl macros | [🔗](./2025-07-v0.2.0.pdf) |
| July 2025 | v0.3.0-rc.2 | [`d3741c3 → cf05a5d`](https://github.com/OpenZeppelin/stellar-contracts/compare/d3741c3844febe3da099384d6394dc0f5286394f..cf05a5d522f323274939a8bfbcea706fe21eeb52) | OpenZeppelin | Release audit (diff): token architecture refactor, SAC admin modules, access control, NFT royalties, Merkle distributor and crypto utilities, macros | [🔗](./2025-07-v0.3.0-rc.2.pdf) |
| October 2025 | v0.5.0 | [`857bd36 → 028c429`](https://github.com/OpenZeppelin/stellar-contracts/compare/857bd364a88c4e50faae8b2c160d91b108f1c53d..028c429147cf1646b271505010cd88deea25f3e5) | OpenZeppelin | Release audit (diff): smart accounts framework, fungible vault extension, RWA token, fixed-point math, Merkle distributor, default-impl macro | [🔗](./2025-10-v0.5.0.pdf) |
| October 2025 | v0.5.0 | [`028c429 → 7b14668`](https://github.com/OpenZeppelin/stellar-contracts/compare/028c429147cf1646b271505010cd88deea25f3e5..7b14668c00bb04b39565a9b77be1f5ba5c805855) | OpenZeppelin | Re-audit (diff) of the smart account, vault and RWA changes made after the v0.5.0 audit | [🔗](./2025-10-v0.5.0-diff.pdf) |
| January 2026 | v0.6.0 | [`a5fada3 → 0a89f54`](https://github.com/OpenZeppelin/stellar-contracts/compare/a5fada3912bc4744eea81db97ad3a0f8adda6099..0a89f5410d468cd52051f9b161a65d7edc1e0b60) | OpenZeppelin | Release audit (diff): access control, smart accounts and policies, fixed-point math, fee abstraction, governance timelock, token updates | [🔗](./2026-01-v0.6.0.pdf) |
| April 2026 | v0.7.0 | [`82f9711 → 239a2a7`](https://github.com/OpenZeppelin/stellar-contracts/compare/82f97111f9568d32653dd5b3563baf5b73509c89..239a2a707a6deeeb53ce0f5388e059c9ce44db58) | OpenZeppelin | Release audit (diff): smart accounts, governance, fixed-point math, pausable, upgradeable, access control and role transfer, macros, token modules (fungible, non-fungible, RWA, vault), zk-email DKIM registry | [🔗](./2026-04-v0.7.0.pdf) |
| October 2026 | v0.8.0 | [`fbfde38 → a5bd8cb`](https://github.com/OpenZeppelin/stellar-contracts/compare/fbfde388e1b72afa93d6b1c922067879b20e81db..a5bd8cbd3d0bb8efbd5cf5e2edf9734f87e47640)<br>[`9c5e279 → 2128f11`](https://github.com/OpenZeppelin/stellar-contracts/compare/9c5e279aa7efabf94ef84fdef29497ff13656e9d..2128f1184f94d1fc70d4ba5550c17b92dbd6e0bf) | OpenZeppelin | Release audit (two diffs). First range: behavioral corrections and documentation across access control, smart accounts, fixed-point math, upgradeable, fee abstraction, governor and tokens. Second range: contract-type composition model for the token modules, confidential token seizure and clawback circuit, RWA batch operations, opt-in total supply, vault | [🔗](./2026-10-v0.8.0.pdf) |

## Fix reviews

Some reports record the commit at which the fixes for their findings were merged. Findings fixed
after the audited commit are not part of the audited range. The reports for `v0.1.0-rc`, `v0.5.0`
(both reports) and `v0.8.0` name no single fix commit: they give the outcome of each finding
separately, a pull request or commit for a resolved one, and some findings were acknowledged
without a fix.

| Target | Fixes merged at |
| ------ | --------------- |
| v0.2.0 | [`d3741c3`](https://github.com/OpenZeppelin/stellar-contracts/commit/d3741c3844febe3da099384d6394dc0f5286394f) (pull request #217) |
| v0.3.0-rc.2 | [`857bd36`](https://github.com/OpenZeppelin/stellar-contracts/commit/857bd364a88c4e50faae8b2c160d91b108f1c53d) (pull request #330) |
| v0.6.0 | [`b75a2e5`](https://github.com/OpenZeppelin/stellar-contracts/commit/b75a2e59c88d430e42f1e0e4fdb8bb727ee4ab45) |
| v0.7.0 | [`d55dd37`](https://github.com/OpenZeppelin/stellar-contracts/commit/d55dd379714c7b928dc9d9a3c70ddfdc78ff9abd) |
