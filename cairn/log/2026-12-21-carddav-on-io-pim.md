---
cairn: log
change: carddav-on-io-pim
landed: 2026-12-21
---

# CardDAV on io-pim

The feature `pim` adds `pim::carddav::CarddavPimConfig`, the contact capabilities of io-pim over CardDAV, the search left out, taken from Cardamum's adapter: same requests, same texts and codes. `pim` holds what a CalDAV binding will share. A few methods of `WebdavSession` and the reading of a PROPPATCH became `pub(crate)`; no public item of the client changed.

A review against Cardamum's adapter added the tests it had and the binding lacked, and changed three things: a 401 whose body names `quota-not-exceeded` is `quota-exceeded`, a refused vCard is said so whatever its code, and `error_code` and `unreadable_error` are public for the raw commands of an application.

- Spec: pim.md added; packaging.md, the feature, the layout, the coverage and the live suites.
- Live: the binding's flow passes on Radicale and Stalwart. Stalwart answers the cards of an address book it does not hold with a 207 whose one entry is the collection, 404, which reads as an empty address book; the flow skips that check there. Google and Fastmail wait for CI.
- Checks: all features, none, `pim` alone and `server` alone; the library compiles for thumbv7em-none-eabi and wasm32v1-none.
