---
cairn: delta
change: carddav-on-io-pim
---

# Delta

Into cairn/spec/pim.md, a new file.

## ADDED Requirements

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

### Requirement: What bindings share
What a CalDAV binding needs too SHALL live in `pim`, told apart by a `WebdavPimService` (its names, its codes, how its servers refuse the contents of an item): the header, the reading of a server, the probe, the codes, the 401 of an account with no credential, the page, the unreadable items and the random UUID.

## MODIFIED Requirements

In cairn/spec/packaging.md:

- **Feature layering**: a `pim` feature, off by default and implying `client`, gates the io-pim binding with its io-pim and io-random dependencies.
- **Source layout**: the io-pim binding is the third module at the crate root.
- **Coverage**: the binding is driven by hand over io-net's and io-random's vocabularies.
- **Live suites**: the Radicale, Stalwart, Fastmail and Google suites run the binding through an endpoint.
