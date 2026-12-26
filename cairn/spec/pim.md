---
cairn: spec
capability: pim
status: current
---

# io-pim binding

CalDAV as a backend of io-pim's calendar capabilities and CardDAV as one of its contact capabilities, behind the `pim` feature, on the `WebdavSession` their caller lends.

### Requirement: The CardDAV binding is the configuration
With the `pim` feature, `pim::carddav::CarddavPimConfig` (where the address books are, a `WebdavPimRoot`; the ALPN protocols; a `WebdavPimAuth`; a `NetProfile`; the function told the warnings of the discovery) SHALL implement io-pim's `PimBackend` with `type Session = WebdavSession`, `PimSessionOpen`, `PimCapabilities` and the nine contact capabilities CardDAV serves, in their `Send` variant. It SHALL hold no session and no secret. `card_search` SHALL keep the refusal of the contract and be left out of the declaration, the caller matching the cards it lists. The binding SHALL draw the name of a card it adds from the host's random source (io-random) and build with no std.

#### Scenario: A search
- GIVEN a session opened by the binding
- WHEN `card_search` runs
- THEN it fails coded `unsupported` and no request is sent

### Requirement: The CardDAV session opens as its root says
`session_open` SHALL build the `Authorization` header first (none, HTTP Basic or a bearer token, of the secret given in clear), then read the root. `WebdavPimRoot::Home` SHALL give a session whose home set is that URL, no request sent. `WebdavPimRoot::Server` SHALL be read as written when it names a scheme, `http` or `https`, any other refused, else as `https`; the principal then the address book home set SHALL be discovered from it. A server that is a bare `https` origin, and no other (a path named, or `http`), SHALL first be sent a GET of its `.well-known/carddav` with no credential: a redirect over `https` SHALL move the base URL, another SHALL be ignored, and a failed probe SHALL leave the origin. A failed discovery SHALL close the connections. The session SHALL carry the profile and the ALPN protocols configured, `session_keep` do nothing and `session_close` close its connections.

#### Scenario: A home
- GIVEN a configuration naming its home set
- WHEN the session opens
- THEN no connection is asked, and the first capability addresses that home set

#### Scenario: A bare origin
- GIVEN the server `x.org`, whose well-known URI redirects to `https://dav.x.org/dav/`
- WHEN the session opens
- THEN it sends `GET /.well-known/carddav` with no credential, then the principal and the home set PROPFIND to dav.x.org with it

### Requirement: The warnings of a discovery reach the caller
`CarddavPimConfig::warn` SHALL be called, as it happens, when the probe moves the root to another origin, naming both by origin alone, and when it ignores a redirect that is not `https`, naming its target. It is a function and no list on the session: a discovery failing after the probe gives no session, and a first call failing closes it.

#### Scenario: A redirect ignored, then a discovery that fails
- GIVEN a bare origin whose well-known URI redirects over `http`, and which answers 404 to the discovery
- WHEN the session opens
- THEN `warn` is told of the redirect and the opening fails

### Requirement: The failures of the binding
A failure SHALL read as the error of the client under the code of the contract, its text then its sources as `WebdavClientError` prints them, that error kept as its origin. The code SHALL be: `item-duplicate` for a duplicate `UID`; `quota-exceeded` for a body naming `quota-not-exceeded`, whatever the status, or a 507; `secret` for a 401; `rate-limited` for a 429; `permission-denied` for a 403 naming `need-privileges` or no precondition; `card-invalid` for a 400 or a 403 naming the vCard or a precondition on it; `precondition-failed` for a 412; else `backend`. Over it:

- a collection the server does not hold (404, 410, and the 409 naming no precondition of an add) SHALL be ``Addressbook `<id>` not found``, coded `addressbook-not-found`;
- a card it does not hold, read or deleted, SHALL be ``Card `<id>` not found in address book `<id>` ``, coded `card-not-found`; the PUT of an update SHALL keep the refusal;
- a creation refused with a 403 or a 405 SHALL read the home set, and be ``Cannot create address book `<id>`: it exists already``, coded `addressbook-duplicate`, when it lists the id; a listing that fails SHALL leave the refusal;
- the read an update gated on no version sends first SHALL be ``Cannot read the current version of card `<id>` ``;
- a PUT refused with a 400 or a 403 naming the vCard or a precondition on it SHALL be `The server rejected the vCard as invalid`, its code kept;
- a 401 to an account sending no credential SHALL be, outermost, ``CardDAV server answered 401: it asks for credentials, and the account configures no `auth` ``, its code kept.

`CarddavPimConfig::error` SHALL give the same for a command the caller ran itself on the session, `CarddavPimConfig::error_code` its code without taking the error, and `CarddavPimConfig::unreadable_error` the id and the error of a card a multistatus lists without its data, as `card_list` gives them.

#### Scenario: A stale version
- GIVEN a card changed since it was read
- WHEN `card_update` or `card_delete` runs with the version read
- THEN the request carries it as `If-Match`, and the 412 is coded `precondition-failed`

### Requirement: An id refused before any request
An address book id or a card id that `check_collection_id` or `check_resource_id` refuses SHALL be refused by every capability before any request, not found, and the name of an address book to create uncoded (`backend`). An endpoint opening its session before a capability runs, the checks SHALL also be public functions a caller runs before connecting: `carddav_addressbook_id_check`, `carddav_addressbook_name_check` and `carddav_card_id_check`.

#### Scenario: A climbing id
- GIVEN a card id `..`
- WHEN `card_get` runs
- THEN it fails coded `card-not-found` and no request is sent

### Requirement: Address books and cards
`addressbook_list` SHALL give the address books by id, the id standing for a missing name, none the default one. `addressbook_create` SHALL name the collection by the id given, else by the name. `addressbook_update` SHALL set and remove in one PROPPATCH the properties the params name and leave the others. `card_add` SHALL create the card under a random UUID followed by `.vcf` and answer the id the server gives it. `card_update` SHALL be gated on the version given, else on the one a GET reads first, and go out ungated when the server gives none.

#### Scenario: An update naming no version
- GIVEN a card the server holds at the version `e1`
- WHEN `card_update` runs with no `if_match`
- THEN it sends a GET, then a PUT with `If-Match: "e1"`

### Requirement: A page over the cards read
`card_list` SHALL read the whole address book, by id, and cut the page over the cards read, `more` saying whether others follow. A card the server gave no data for SHALL hold no place: its error, coded by the first of its statuses naming a code, else `card-unreadable`, SHALL come with the first page, as that of a listing the server truncated, which names no id. This is what Cardamum 1.0.0 does, and it departs from io-pim's "A page counts places", which gives such a card a place on its page.

#### Scenario: An unreadable card
- GIVEN an address book of the cards 1, 2 and 3, the server refusing the second
- WHEN `card_list` runs with a `take` of two
- THEN it gives the cards 1 and 3, the error of 2, and no `more`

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

### Requirement: What bindings share
What both bindings need SHALL live in `pim`, told apart by a `WebdavPimService` (its names, its codes, how its servers refuse the contents of an item): the header, the reading of a server, the probe, the codes, the 401 of an account with no credential, the page cut over the items read, the unreadable items and the random UUID. The status 401 of an item in a listing SHALL give it no code, the credential having listed it: the item is unreadable.

### Requirement: A context root and a whole header
`WebdavPimRoot::Base` SHALL be the URL the principal then the home set are discovered from when the session opens, as written, no well-known URI probed. `WebdavPimAuth::Header` SHALL send the secret as the whole value of the `Authorization` header, its scheme included.

#### Scenario: A context root
- GIVEN the root `Base` of `https://x.org/`
- WHEN the session opens
- THEN its first request is the principal PROPFIND of that URL

### Requirement: The bindings list a collection for a sync
Both bindings SHALL implement io-pim's `PimSync`, with no head. A checkpoint SHALL be the sync token of the server, empty when it gives none, an empty one reading as no checkpoint. A page SHALL be one `sync-collection` report: the members with their ETag as revision, the ones answered 404 or 410 gone, any other status told in `errored`, and what is no member of the collection left out, an href of an opaque path included: neither listed, gone nor in error, a warning naming it. A report the server truncated (RFC 6578 section 3.6) SHALL give its token as the `cursor` of the page, not as its checkpoint. A page naming an item in error SHALL give no checkpoint. A token the server rejects SHALL be answered `CursorRejected`.

A collection whose `supported-report-set`, read while listing, lacks the report, or a server naming the `supported-report` precondition or answering 405 or 501, SHALL be listed with one `PROPFIND` of the ETags, as a round with no checkpoint, whatever was asked. A refusal of any other kind SHALL fail the page.

`fetch` SHALL read a batch with one multiget, each body handed over whole through io-pim's `PimSyncBody` requests with its ETag, and answer gone the members the server says it does not hold; one it answers without data SHALL be left unanswered.

#### Scenario: A truncated first listing
- GIVEN a server answering the first report with 507 for the collection and the token `t1`
- WHEN the next page is asked with that cursor
- THEN the report carries `t1`, and only its last page gives a checkpoint

#### Scenario: No sync-collection
- GIVEN an address book advertising `addressbook-multiget` and `addressbook-query` alone
- WHEN a delta is asked
- THEN no REPORT is sent, and a PROPFIND lists it as a round
