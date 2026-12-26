---
cairn: delta
change: caldav-on-io-pim
---

# Delta

Into cairn/spec/pim.md.

## ADDED Requirements

### Requirement: The CalDAV binding is the configuration
With the `pim` feature, `pim::caldav::CaldavPimConfig` SHALL hold the fields of `CarddavPimConfig`, its root that of the calendars, and implement io-pim's `PimBackend` with `type Session = WebdavSession`, `PimSessionOpen`, `PimCapabilities` and the nine calendar capabilities CalDAV serves, in their `Send` variant. It SHALL hold no session and no secret. `event_search` SHALL keep the refusal of the contract and be left out of the declaration, as SHALL the online meeting and the choice of who is told: the server mails whom it wants (RFC 6638), and the `send_updates` of a write is not read. The session SHALL open, warn and close as that of CardDAV does, over `.well-known/caldav` and the calendar home set; a user name HTTP Basic cannot send SHALL fail as `Cannot authenticate to CalDAV with Basic`, the reason its source.

#### Scenario: A home
- GIVEN a CalDAV configuration naming its home set
- WHEN the session opens
- THEN no connection is asked, and the first capability addresses that home set

### Requirement: The failures of the CalDAV binding
A failure SHALL be coded and worded as that of the CardDAV binding, `event-invalid` standing for a 400 or a 403 naming the iCalendar or a precondition on it. A precondition on the scheduling, on the size or on the default calendar SHALL stay the refusal of the server, coded `backend`. Over it:

- the calendar of an update the home set does not list SHALL be ``Calendar `<id>` not found``, coded `calendar-not-found`; a calendar the server does not hold SHALL else keep the refusal, coded `backend`;
- a creation refused naming `resource-must-be-null`, or with a 405 or a 412 when the home set then lists the calendar, SHALL be ``Cannot create calendar `<id>`: it exists already``, coded `calendar-duplicate`;
- a colour refused or ignored by an update SHALL be ``Write the colour of calendar `<id>`, nothing else written``, its code kept;
- an item the server does not hold (404 or 410, and 400 for a read) SHALL keep its refusal, coded `event-not-found`; another failed read SHALL be ``Read item `<id>` from calendar `<id>` ``, its code kept;
- a name the calendar holds already (412 to an add) SHALL be ``Calendar `<id>` already holds `<name>`; update that item instead``, coded `item-duplicate`;
- a PUT refused with a 400 or a 403 naming the iCalendar or a precondition on it SHALL be `The server rejected the iCalendar as invalid`, its code kept;
- a 401 to an account sending no credential SHALL be, outermost, ``CalDAV server answered 401: it asks for credentials, and the account configures no `auth` ``, its code kept.

`CaldavPimConfig::error` SHALL give the same for a command the caller ran itself on the session, `CaldavPimConfig::error_code` its code without taking the error, and `CaldavPimConfig::unreadable_error` the id and the error of an item a multistatus lists without its data, as `event_list` gives them. An id that `check_collection_id` or `check_resource_id` refuses SHALL be refused before any request: ``Calendar `<id>` not found``, ``Item `<id>` not found`` and, for a calendar to create, ``Calendar id `<id>` names no CalDAV collection`` (`backend`). The checks SHALL be public: `caldav_calendar_id_check`, `caldav_event_id_check` and `caldav_calendar_new_id_check`.

#### Scenario: A server making no calendar
- GIVEN a server answering 405 to every MKCALENDAR, whose home set does not list `w`
- WHEN `calendar_create` runs with the id `w`
- THEN it fails coded `backend`, with the answer of the server

### Requirement: Calendars
`calendar_list` SHALL give the calendars by id, the id standing for a missing name, none the default one. `calendar_create` SHALL name the collection by the id given, else by a random UUID. When a colour is asked, it SHALL then list the home set once: no colour kept is the note `ColorDropped`, a listing that fails the note `ColorUnread`, the creation holding in both cases. `calendar_update` SHALL list the home set first, comparing ids by the path they address, then write the colour in a PROPPATCH of its own, then the name and the description in another, so that a colour refused leaves the calendar as it was.

#### Scenario: A colour dropped
- GIVEN a server creating a calendar without the colour asked
- WHEN `calendar_create` runs
- THEN it answers the id with the note `ColorDropped`

### Requirement: Calendar items by kind and by window
`event_list` SHALL ask the server for the items of the kind asked, with a `calendar-query` REPORT filtering on `VEVENT`, `VTODO` or `VJOURNAL`, and for every item without a kind. `Other` names no component to filter on: every item SHALL be read and those that may hold it kept, before the page is cut. A window SHALL be the `time-range` of the kind, its bounds in UTC and a missing one left out, so that an unreadable item outside it is never listed; without a kind it SHALL be dropped, a `time-range` belonging to a component. The items of a `UID` SHALL be every item of the kind, for the caller to match.

#### Scenario: A window without a kind
- GIVEN a window and no kind
- WHEN `event_list` runs
- THEN the filter sent names `VCALENDAR` alone, and every item is listed

### Requirement: A page of calendar items counts places
With a `take`, `event_list` SHALL enumerate the items by id with their ETag alone, then read with one `calendar-multiget` the bodies of the page and of the one place past it. An item that could not be read SHALL hold its place and come with its page, one the server answered nothing for as `event-unreadable`; the item and the error of the place past the page SHALL be left out, `more` saying that it exists. The error of a listing the server truncated SHALL come with the first page. Without a `take`, one `calendar-query` SHALL read every body, and the errors come with the page skipping nothing.

#### Scenario: An unreadable item
- GIVEN a calendar of the items 1, 2 and 3, the server refusing the second
- WHEN `event_list` runs with a `take` of two
- THEN it gives the item 1, the error of 2, and `more`

### Requirement: Writes of calendar items
`event_add` SHALL create the resource under the name given, its extension included, else under a random UUID followed by `.ics`, gated on `If-None-Match: *`, and answer the id the server gives it. `event_update` SHALL be gated on the version given, else on `If-Match: *`; a 412 to `*` SHALL read the item and write it once more over the version read: an item that read does not find is ``Item `<id>` not found in `<id>` ``, coded `event-not-found`, and one with no version keeps the 412. `event_delete` SHALL be gated on the version given, if any.

#### Scenario: A server refusing any version
- GIVEN a server answering 412 to `If-Match: *`, holding the item at the version `e2`
- WHEN `event_update` runs with no `if_match`
- THEN it sends a PUT, a GET, then a PUT with `If-Match: "e2"`

#### Scenario: An update of a missing item
- GIVEN a server that does not hold the item
- WHEN `event_update` runs with no `if_match`
- THEN it fails coded `event-not-found` and nothing is created

## MODIFIED Requirements

### Requirement: What bindings share
What both bindings need SHALL live in `pim`, told apart by a `WebdavPimService` (its names, its codes, how its servers refuse the contents of an item): the header, the reading of a server, the probe, the codes, the 401 of an account with no credential, the page cut over the items read, the unreadable items and the random UUID. The status 401 of an item in a listing SHALL give it no code, the credential having listed it: the item is unreadable.

In cairn/spec/packaging.md:

- **Coverage**: src/pim/caldav.rs is driven by hand as src/pim/carddav.rs is.
- **Live suites**: the Radicale, Stalwart, Fastmail and Google suites run the CalDAV binding through an endpoint.
