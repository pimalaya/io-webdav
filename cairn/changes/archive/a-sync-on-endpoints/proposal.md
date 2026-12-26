---
cairn: change
id: a-sync-on-endpoints
status: landed
created: 2026-12-25
landed: 2026-12-25
---

# The bindings list a collection for a sync

## Why

io-pim's change a-sync-on-endpoints: Neverest held the code reading what changed in an address book or a calendar.

## What

`PimSync` on `CarddavPimConfig` and `CaldavPimConfig`, taken from Neverest: one `sync-collection` report a page, a `PROPFIND` where the server runs none, bodies by multiget. A root that is a context root, no well-known URI probed, and a secret that is the whole header, both as Neverest configures them.
