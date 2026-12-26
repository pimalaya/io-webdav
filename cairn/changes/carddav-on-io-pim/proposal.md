---
cairn: change
id: carddav-on-io-pim
status: landed
created: 2026-12-21
---

# CardDAV on io-pim

## Why

Cardamum moves onto io-pim's endpoints (its cairn, changes/on-endpoints), CardDAV first. io-pim holds the contact capabilities since its change contacts-and-calendars; no binding implements them yet.

## What

A feature `pim` and `pim::carddav::CarddavPimConfig`, which does what Cardamum 1.0.0 does over CardDAV: the same requests in the same order, the same texts and codes. The words naming a command or an option of Cardamum stay its own.

## Decisions

- **Warnings are a function of the configuration.** The contract has no output for what a session opening meets. A list on the session loses them when the discovery fails next, or when the first call fails and the endpoint closes the session.
- **The checks are public.** An endpoint opens its session before it calls a capability, where Cardamum refuses an id before it connects.
- **Pages as Cardamum cuts them.** An unreadable card holds no place and is named with the first page, against io-pim's "A page counts places". Following it would change which cards each page prints. To settle with io-pim's spec.
- **The code and the unreadable card are public.** The raw commands of an application print the same codes and the same errors of a listing as the capabilities; they read them here (`error_code`, `unreadable_error`) and hold no table of their own.
- **Shared parts in `pim`,** for the CalDAV binding that follows.
