---
cairn: change
id: a-listing-tells-who-owns-a-calendar
status: landed
created: 2027-01-01
---

# A listing tells who owns a calendar

## Why

An application that renames, recolors or deletes calendars has to know first which ones its user may touch: a calendar listed in the home set may be somebody else's, shared with them. WebDAV says so in `DAV:owner` (RFC 3744 §5.1) and `DAV:current-user-privilege-set` (RFC 3744 §5.4), which the calendar listing did not ask for, so a caller had to send a second `PROPFIND`, or guess.

The same application creates calendars. RFC 4791 §5.3.1 wants every property of a `MKCALENDAR` set or none, and a server refusing one may answer 207 (sabre/dav and Cyrus do), having created nothing. `caldav_calendar_create` took any 2xx for a creation, so a refused calendar passed for a created one.

## What

- `CaldavCalendar` carries three more facts, read by the one `PROPFIND` a listing sends: `owner`, `privileges` and `types`.
- `caldav_calendar_create` reads a 207 and fails on a refused property with the new `WebdavSendError::PropertiesRejected`, on a refused collection with `MemberFailures`.

## Decisions

- **Facts, no right.** The crate decides nothing from them: what a privilege or an owner allows an application to offer is the application's.
- **Nothing said is not nothing granted.** `owner` and `privileges` are `None` when the server did not answer the property, refused it or does not know it, and empty when it answered an empty one. A property refused with a 403 or a 404 never fails the listing: the typed multistatus reads 2xx properties alone.
- **The types too.** sabre/dav answers as `owner` the principal whose home lists the calendar, so a calendar shared with the user names the user, and only the `{http://calendarserver.org/ns/}shared` type tells it apart. The listing requests `DAV:resourcetype` already, so reading it costs nothing.
- **A property dropped without a word stays unseen.** A 201 says the collection exists and no more; a caller that needs to know what was kept lists the home set.
- **The `PROPPATCH` is unchanged.** `webdav_proppatch` and `caldav_calendar_update` return the multistatus with the properties asked for, and the command of the same name already fails on a property refused or never mentioned.

## Scope / non-goals

- Address books: nothing asks for their owner yet.
- The extended `MKCOL` (RFC 5689), which refuses with a status other than 2xx.
- No version bump: the release is the owner's.
