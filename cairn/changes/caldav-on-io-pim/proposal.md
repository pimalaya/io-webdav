---
cairn: change
id: caldav-on-io-pim
status: landed
created: 2026-12-21
---

# CalDAV on io-pim

## Why

Calendula moves onto io-pim's endpoints (its cairn, changes/on-endpoints), CalDAV being one of its backends. io-pim holds the calendar capabilities, and carddav-on-io-pim left the parts both bindings share.

## What

`pim::caldav::CaldavPimConfig`, which does what Calendula 1.0.0 does over CalDAV: the same requests in the same order, the same texts and codes. The words naming a command or an option of Calendula stay its own.

## Decisions

- **A page reads one place past its end.** Calendula asks one more item to know whether others follow, so its multiget holds one body too many. The enumeration already tells; the request is kept as it was.
- **A window without a kind lists everything.** A `time-range` belongs to a component (RFC 4791 section 9.9), and Calendula sends none then. The caller compares what it can read; an unreadable item cannot be left out.
- **`Other` is told here.** No filter names it, and Calendula never asks it of a server.
- **A missing calendar stays uncoded** on a listing, an add and a deletion, as in Calendula.
- **A quota wins over a 401.** Both applications read `quota-not-exceeded` in a body before the status.
- **A 401 in a row of a listing gives no code,** in both applications: the shared part coded it `secret`, which the CardDAV binding now no longer does either.
