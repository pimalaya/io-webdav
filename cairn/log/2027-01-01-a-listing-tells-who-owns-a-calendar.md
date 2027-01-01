---
cairn: log
change: a-listing-tells-who-owns-a-calendar
landed: 2027-01-01
---

# A listing tells who owns a calendar

A calendar listing reads `DAV:owner` (RFC 3744 §5.1), `DAV:current-user-privilege-set` (RFC 3744 §5.4) and the collection's types, in the one `PROPFIND` it sent already, and a `MKCALENDAR` refused in a 207 no longer passes for a creation.

**The facts.** `CaldavCalendar` gains `owner` (the href as served), `privileges` and `types` (local names). `owner` and `privileges` are `None` when the server did not say, refused the property or does not know it, and empty when it answered an empty one, an owner naming no href included. The crate decides nothing from them. The types are there because an owner alone can mislead: sabre/dav answers the principal whose home lists the calendar, so the user is the `owner` of a calendar only shared with them, and the CalendarServer `shared` type tells it.

**The defect.** `caldav_calendar_create` took any 2xx for a creation. RFC 4791 §5.3.1 wants every property set or none, and sabre/dav and Cyrus answer 207 when one is refused, having created nothing. It now fails with `WebdavSendError::PropertiesRejected`, naming each property and its status, or with `MemberFailures` when the 207 refuses the collection itself. A property a server drops without a word, answering 201, still shows in a listing alone.

**Capabilities moved.** caldav: "Calendar owner, privileges and types" and "A refused creation is a failure" added, "Calendar properties" modified.

**Verified.** `a_listed_calendar_tells_its_owner_its_privileges_and_its_types` and `a_creation_refused_in_a_multistatus_is_a_failure` (tests/rfc4791.rs) fail with the empty answers read as not said and with the 207 unread, and pass with the change. fmt, tests with all and with no default features, clippy `--all-targets -D warnings` over all, default and no default features, rustdoc with broken and private links denied, `missing_docs` denied and `cargo deny check` are clean. No live suite ran.

**Semver.** Breaking: three fields on `CaldavCalendar`, which a literal without `..Default::default()` has to name, and a variant on `WebdavSendError`. calendula, neverest, unfog and journal build every `CaldavCalendar` with `..Default::default()` and match `WebdavSendError` with a catch-all.
