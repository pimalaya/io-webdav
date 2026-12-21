---
cairn: log
change: caldav-on-io-pim
landed: 2026-12-21
---

# CalDAV on io-pim

`pim::caldav::CaldavPimConfig` joins the CardDAV binding under the feature `pim`: the calendar capabilities of io-pim over CalDAV, the search left out, taken from Calendula's adapter with the same requests, texts and codes. The calendar twins of the session methods CardDAV uses became `pub(crate)`; no public item of the client changed. The shared part no longer codes `secret` an item a listing answers with 401: neither application did.

A review against Calendula's adapter added the tests it had and the binding lacked; `quota-not-exceeded` over a 401, `error_code` and `unreadable_error` are as for CardDAV.

- Spec: pim.md, the CalDAV requirements and what bindings share; packaging.md, the coverage and the live suites.
- Live: the flow passes on Radicale and Stalwart, colours, duplicates, kinds, windows and pages included, with every check on. Google and Fastmail wait for CI.
- Checks: all features, none, `pim` alone, `server` alone and the default set; the library compiles for thumbv7em-none-eabi and wasm32v1-none.
