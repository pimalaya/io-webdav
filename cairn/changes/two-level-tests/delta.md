---
cairn: delta
change: two-level-tests
---

# Delta

## ADDED Requirements

## MODIFIED Requirements

### Requirement: Coverage
The crate SHALL test on two levels (GUIDELINES tests-002). Unit tests SHALL live in the closing `#[cfg(test)] mod tests` of the file they test and touch no network: the pure functions in their own file, and the session's own coroutines (`WebdavSession::run`, the principal and home set discoveries) in src/client.rs, driven by hand over io-net's vocabulary, each connect, write and read answered in process. The public coroutines SHALL be driven by hand from tests/, sharing one hand driver (tests/common/script.rs) that answers each HTTP request in process with no socket, catalogue or peer; a test installing a process-global instrument (tests/logs.rs) SHALL stay alone in its binary. No module written for the tests SHALL stand in for a host or the network, and production files SHALL hold no test code. Every behaviour the spec states SHALL be pinned by a test; coverage is measured with cargo-tarpaulin on the LLVM engine, and no line target is held. Coverage SHALL NOT be reached by twisting the code to suit the metric; unreachable code is deleted instead.

### Requirement: Live suites
Unchanged, plus: the full CalDAV and CardDAV flows SHALL enumerate their collection once more with the `PROPFIND` fallback (`WebdavSyncCollectionOptions { fallback: true }`) after the initial sync, reading the same members and no token; the Stalwart suite SHALL run the MOVE flow (`caldav_move`) as the Radicale and Fastmail suites do; the Google suite SHALL discover the CardDAV home set through the session itself from `.well-known/carddav`, following the same-origin redirect with the credential.

### Coroutines opening paragraph
"or against scripted responses in tests" becomes "or driven by hand in its tests".

## REMOVED Requirements
