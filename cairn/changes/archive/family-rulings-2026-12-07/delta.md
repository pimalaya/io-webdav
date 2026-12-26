---
cairn: delta
change: family-rulings-2026-12-07
---

## ADDED Requirements

- packaging.md, Source layout: the client module holds the trait pair and `WebdavContext`, `client::error` the client error, `client::std` the blocking client and its options, none re-exported; every .rs file under src/, tests/ and examples/ passes the family layout guard.

## MODIFIED Requirements

- client.md, Full client: `WebdavClientStd` lives in `client::std`, its options are `WebdavClientOptions`.

## REMOVED Requirements

None.
