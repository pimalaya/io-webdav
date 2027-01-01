---
cairn: delta
change: a-listing-tells-who-owns-a-calendar
---

# Delta

## ADDED Requirements

### Requirement: Calendar owner, privileges and types
(caldav) A calendar listing SHALL request `DAV:owner` (RFC 3744 section 5.1) and `DAV:current-user-privilege-set` (RFC 3744 section 5.4) beside the other properties, in the same `PROPFIND`, and a listed calendar SHALL carry the owner's href as served, the local names of the privileges and the local names of the collection's types. An owner or a privilege set the server did not answer, refused or does not know SHALL read as not said, and one it answered empty as empty; neither SHALL fail the listing. An owner naming no href (`DAV:unauthenticated`) SHALL read as empty. The three SHALL be reported as facts, from which the crate decides nothing.

#### Scenario: A server that refuses to name the owner
- GIVEN a server answering `owner` with a 403 and `current-user-privilege-set` with a 404
- WHEN the calendars are listed
- THEN the calendar is listed, its owner and its privileges not said

#### Scenario: A calendar owned by nobody
- GIVEN a server answering an empty `owner`
- WHEN the calendars are listed
- THEN the calendar's owner is empty, which is not the same as not said

### Requirement: A refused creation is a failure
(caldav) A `MKCALENDAR` answered 207 SHALL fail when the multistatus refuses a property, naming each property and its status, and when it refuses the collection: RFC 4791 section 5.3.1 wants every property set or none, so nothing was created. A 207 accepting every property SHALL be a creation, and so SHALL any other 2xx, whose body is not read.

#### Scenario: A component set the server does not take
- GIVEN a server answering a MKCALENDAR with a 207, the component set refused with a 403 and the display name with a 424
- WHEN the caller creates the calendar
- THEN the creation fails, naming both properties

## MODIFIED Requirements

### Requirement: Calendar properties
(caldav) A listed calendar SHALL carry its id, its href as served (A served href beside the id, webdav-core), display name, description, color, component set, ctag, sync token, default time zone and the reports the server advertises for it. Every property the listing reads SHALL also be writable on create, except the advertised report set, which RFC 3253 section 3.1.5 protects, and the owner, privileges and types (Calendar owner, privileges and types), so a calendar round-trips through create; an update SHALL write all of them but the component set (Calendar update).

## REMOVED Requirements

None.
