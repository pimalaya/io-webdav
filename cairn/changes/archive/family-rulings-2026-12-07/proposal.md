---
cairn: change
id: family-rulings-2026-12-07
status: landed
created: 2026-12-07
---

# Family rulings of 2026-12-07

## Why

The owner's review of io-smtp on 2026-12-07 ruled for the whole family (io-free cairn/changes/family-migration, section "Owner rulings, 2026-12-07"): Std names only what needs the blocking runtime, client.rs is split by concern, and every crate passes the shared layout guard (.github/scripts/check-rust-layout.sh) as it is touched. io-webdav takes rulings 2, 3 and 6 of that section; its scripted hosts already live in tests/common/script.rs (ruling 1) and it has no hand-rolled byte search (ruling 5).

## What

- Ruling 2: `WebdavClientStdOptions` is `WebdavClientOptions`. It stays behind `std` beside `WebdavClientStd`: its default reads io-http's `HTTP_READ_TIMEOUT`, gated on io-http's `std`, and no async client exists to share it yet.
- Ruling 3: src/client.rs mixed the trait pair, its error and the std client. client.rs keeps the trait macro, `IO`, `WebdavContext` and the helpers the methods share; client/error.rs holds `WebdavClientError`; client/std.rs holds `WebdavClientStd` and `WebdavClientOptions`. No client/connect.rs: io-webdav has no runtime-free connect preparation (no SASL, no URL to endpoint, the base URL handed to io-http's layer as it is), so no `connect` feature either. No re-export.
- Ruling 6: titled module headers in tests/ and examples/, the `common` helpers of the tests imported through `crate::`, consts hoisted under the imports, errors first, every impl under its type, inherent before trait impls. The two serde helper macros of src/rfc4918/typed.rs move above their first use, the impls having moved under their types.

Breaking for the paths above; the libraries go to 1.0.0 at the merge, so no version bump.
