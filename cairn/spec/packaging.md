---
cairn: spec
capability: packaging
status: current
---

# Packaging

io-webdav is an I/O-free library following the Pimalaya crate conventions: a no_std core with optional client coroutines and their commands, and an optional server side, dual-licensed MIT OR Apache-2.0.

### Requirement: no_std core
The crate SHALL be no_std unconditionally, pulling in alloc for its owned buffers, under every feature: std SHALL enter its tests and examples only, and no dependency SHALL pull it in: the core SHALL build for a bare-metal target.

### Requirement: Feature layering
The vocabulary (namespaces, property constants, hrefs and ids, the multistatus parsers and the request body builders) SHALL compile under no feature. The crate SHALL expose a `client` feature gating the coroutines, the commands with their session and the io-free, io-net, io-http and secrecy dependencies, on by default, and a `server` feature gating the server module. Every combination SHALL build, none included.

### Requirement: Source layout
The source tree SHALL be organised one module per RFC (rfc4918, rfc4791, rfc5397, rfc6352, rfc6578), mirroring how the WebDAV specifications are split. Code spanning the RFC modules SHALL live at the crate root: the optional client and the optional server. The client module SHALL hold the commands and `WebdavSession`, its submodule `client::error` the command error, none re-exported. Every .rs file under src/, tests/ and examples/ SHALL pass the family layout guard (.github/scripts/check-rust-layout.sh): a `//! # Title` header, imports in core, alloc, std, third-party then crate blocks, consts first, errors next, each type followed by its inherent then its trait impls, tests last. Every public type SHALL carry its domain prefix, Webdav for the core and the protocol-neutral pieces, Caldav and Carddav for their layers, and SHALL read domain then target then verb.

### Requirement: Byte orientation
The crate SHALL stay byte-oriented. iCalendar and vCard payloads SHALL be returned as raw bytes and accepted as raw bytes, the parse belonging to ical and vcard upstream. The crate SHALL NOT depend on either.

### Requirement: Coverage
The offline suites SHALL resume every coroutine and every command against scripted HTTP responses, through io-http's layer when a test scripts the bytes a server sends, the commands on `app!` and `app_async!` catalogues over a net module written in the tests, every behaviour the spec states pinned by a test; coverage is measured with cargo-tarpaulin on the LLVM engine, and no line target is held. Coverage SHALL NOT be reached by twisting the code to suit the metric; unreachable code is deleted instead.

### Requirement: Live suites
Ignored integration suites SHALL exercise the full flow against real servers: Radicale and Stalwart from a local script, Fastmail and iCloud from environment credentials, Google from tokens minted out of a service account key through io-oauth's `Oauth20Run`, so it runs unattended. The Google suite SHALL mint one token per protocol, asking only the scopes that protocol needs: CardDAV as a user of the domain through domain-wide delegation (`contacts` and `carddav`), CalDAV as the service account itself, inside its own primary calendar (`calendar`). Every flow SHALL run the commands on an `app!` catalogue over io-net-std's net module and io-env-std's env module, bounding each connect, read and write with 60 s, lending them one `WebdavSession` built with `WebdavSession::new`. Providers refusing collection creation (Google, iCloud) SHALL get the same item round trip inside an existing collection, sync-collection from a Depth 0 checkpoint included. Beyond the happy path, the flows SHALL assert the standard refusals: a stale If-Match update refused with 412, an unknown sync token refused as invalid or answered with a full resync (never an empty delta), and, where the run owns the collection, a duplicate UID refused with no-uid-conflict, or with unique-scheduling-object-resource where the server applies RFC 6638 (Fastmail). The full flows SHALL also rename their collection with PROPPATCH, and the card flows SHALL query a card by the UID the server holds. Google CardDAV alone skips the sync and the stale If-Match checks, its deltas reporting no change made over CardDAV and its PUT ignoring If-Match. Each flow SHALL clean up what it created, adopting the id the server answered a create with.

### Requirement: Live-suite teardown
A live suite SHALL remove everything it creates on every exit path, the failing one included, since it writes to real production accounts. Teardown SHALL be registered as soon as the resource exists rather than written as the last steps of the flow, which a panic skips. Teardown SHALL be best-effort: it reports what it could not remove and never replaces the failure the run was reporting.
