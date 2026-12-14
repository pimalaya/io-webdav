---
cairn: log
change: two-level-tests
landed: 2026-12-14
---

# Two levels of tests

io-webdav tests on two levels, as GUIDELINES tests-002 and the owner rulings of 2026-12-14 ask (io-free cairn/changes/family-two-level-tests). The change stays active: the rows bound to the local questions 1 to 5 wait on the owner (see its tasks.md).

The fake is gone: tests/common/net.rs (`NetWire`, 142 lines), the `blocking` and `futures` catalogues of tests/common/mod.rs, `Wire` and `app` of tests/common/script.rs and the tests/client.rs helpers over them (the file with them). Production held no test code and still holds none.

The 117 coroutine tests that ran inside io-http's layer over `NetWire` (`exchange`) are driven by hand: `exchange` runs `script`, answering the one request with an `HttpResponse` value and giving back the wire bytes of the requests sent; they stay in their binaries, sharing one hand driver (ruling 10). The 11 tests of the session's own coroutines (`WebdavSession::run`, the principal and home set discoveries) moved into src/client.rs, on a hand driver resuming a `Pump` over io-net's vocabulary that answers each connect, write and read in process. The 51 pure tests of tests/rfc4918.rs, rfc4791.rs and rfc6352.rs, and the 8 server tests reading the RFC examples, moved into the closing test module of the function they test; the 16 client tests that ran a command to reach a pure function now call it (src/client.rs, src/client/error.rs). The listing commands cache the reports through two new private helpers, `WebdavSession::cache_calendar_reports` and `cache_addressbook_reports`, which the cache test calls; nothing else changes. The 31 duplicate tests of tests/client.rs went, each covering test checked (tasks.md, D covers; 14 of them live in io-http's tests/layer.rs).

Integration gaps filled, all in the existing suites and run by CI only: the full CalDAV and CardDAV flows enumerate with the `PROPFIND` fallback after the initial sync and check the same members (Radicale, Stalwart, Fastmail); tests/stalwart.rs runs `caldav_move`; tests/google.rs discovers the CardDAV home set through the session from `.well-known/carddav`, following the same-origin redirect. The container scripts pull their images, none present locally, so neither container suite ran here.

Every `io_free::app!` and `io_free::run_traits!` became a `use` and the bare macro (doc examples, README.md, the example, the live flows), and the test suites call through `use`d names.

Tests, all features: lib 55 to 141, client 58 to 0 (file deleted), rfc4791 45 to 38, rfc4918 69 to 31, rfc6352 41 to 35, server 21 to 13, logs 1, rfc5397 6 and rfc6578 14 unchanged, live 13 to 15 ignored, doctests 42; 310 run before, 279 after, the 31 gone being the D rows. Defaults: lib 44 to 122. None: lib 80. `server` alone: lib 99.

Capabilities moved: packaging (Coverage, Live suites), coroutines (opening paragraph).
