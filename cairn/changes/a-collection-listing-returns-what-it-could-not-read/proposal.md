---
cairn: change
id: a-collection-listing-returns-what-it-could-not-read
status: draft
created: 2026-12-26
---

# A collection listing returns what it could not read

## Why

The audit before the merge (2026-12-25, finding C3) had a server answer one address book of its home set with a 503 row. `carddav_addressbook_list` and `caldav_calendar_list` map each row to a collection and drop the ones carrying none, so the listing came back shorter and nothing said so. A consumer reads the missing collection as deleted: Neverest retires it from its store, or, on a pair with `collection.delete = true`, deletes it on the other server.

Neverest now keeps whatever a server never had (its log nothing-goes-that-its-server-never-had, 2026-12-26), so no item is lost any more. What remains is a collection whose every item is shared: it is deleted on the other server, then created again at the next run without its colour and its shares.

The card and item listings (a-listing-returns-what-it-could-not-read) and the enumerations (an-enumeration-returns-what-it-could-not-read) closed the same class. This one is the last, and it changes two return types, so it has to land before 1.0.0.

## What

- `carddav_addressbook_list` returns `CarddavAddressbookListOk { addressbooks: BTreeSet<CarddavAddressbook>, unreadable: Vec<WebdavUnreadableEntry> }`. **Breaking.**
- `caldav_calendar_list` returns `CaldavCalendarListOk { calendars: BTreeSet<CaldavCalendar>, unreadable: Vec<WebdavUnreadableEntry> }`. **Breaking.**
- A row is unreadable when its status is neither 2xx nor 404. The row of the home set itself is left out, and so is a collection of another kind.
- The commands of the session and the io-pim bindings follow. `addressbook_list` and `calendar_list` keep listing what they read, with a warning naming each row left out.

## Consumers

Nine callers outside this crate read the two listings, to adapt in the same round: cardamum (carddav/propfind.rs), calendula (caldav/propfind.rs), unfog (caldav/backend.rs twice, caldav/propfind.rs), neverest (dav/client.rs twice), and the Android bridge (calendar/caldav.rs, contact/carddav.rs).

A listing holding an unreadable row says nothing of the collections it does not name: Neverest and the phone go on with the ones listed and conclude no deletion from that round.

## Order

With the rest of the Android migration, before the publication of 1.0.0.
