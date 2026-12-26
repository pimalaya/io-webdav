---
cairn: delta
change: coroutine-v2
---

# Delta

## ADDED Requirements

### Requirement: Client trait pair
(client) The crate SHALL offer, under the `client` feature and without std, a blocking `WebdavClient` and an async `WebdavClientAsync` trait, written once by one macro: an implementor gives `run`, which pumps a coroutine over io-http's `Http` vocabulary against its transport, and the accessors to a `WebdavContext` (base URL, `User-Agent`, credential, discovery caches), and inherits every method. Every request a method sends SHALL carry the credential `http_auth()` gives, an implementor overriding the accessor included. The async twin SHALL require `Send` only and return `Send` futures. The trait docs SHALL say that the host stamps the network profile, that the coroutines read with no deadline of their own, that a host hands a 3xx back unchanged and never follows it itself, answering `HttpRedirectDecide` to decide a redirect of the discovery, that a discovery followed to another origin fails (A relocated discovery), that a write io-http's layer resends after its first attempt landed fails with a 412 or a 404 (Closed connection), and why `http_auth()` gives an `Option<&SecretString>` where the other HTTP crates of the family require a credential: a WebDAV server may serve without authentication, and an application may configure none.

#### Scenario: An application host
- GIVEN an application implementing `run` over its own HTTP stack
- WHEN it calls `calendar_list` on its client
- THEN the listing runs through its `run`, answering one `HttpSend`

#### Scenario: A credential from the accessor
- GIVEN an implementor whose `http_auth()` gives a credential its context does not hold
- WHEN it discovers its calendar home set and lists its calendars
- THEN each of the three requests carries that credential

### Requirement: A relocated discovery fails
(client) A discovery method (principal, calendar home set, address book home set) whose request the host followed to another origin than the base URL SHALL fail with the client's relocated-discovery error carrying the URL the discovery ended at, caching nothing and asking nothing more, neither at that origin nor at the base URL, whatever the host decided for the credential. A discovery followed on the base URL's origin SHALL go on, what it found resolved against the URL it ended at and addressed by its path on the base URL. A principal or a home set the server names on another origin, nothing redirected, SHALL be addressed by its path on the base URL. The error's docs SHALL say that a caller accepting the move builds a client with that URL as its base URL, which sends that origin the credential.

#### Scenario: A context root moved to another origin
- GIVEN a client whose base URL the server redirects to another origin
- WHEN the host decides to follow and the discovery runs
- THEN the call fails naming the target, no principal is cached, and no further request is sent

#### Scenario: A context root moved on its origin
- GIVEN a client whose base URL the server redirects to `/dav/`, answering there with the relative principal `principals/alice/`
- WHEN the host decides to follow and the calendar home set is discovered
- THEN the principal is `/dav/principals/alice/` on the base URL, and the home set is asked there

#### Scenario: A principal on a partition host
- GIVEN a server naming the principal as an absolute URL on another host, as iCloud does
- WHEN the calendar home set is discovered
- THEN the home set is asked at the principal's path on the base URL

### Requirement: A network failure is told apart
(client) The client error SHALL give the `HttpSendError` an exchange failed with, found through its source chain with io-http's public walk, whatever the method, and nothing for a failure of WebDAV's own or for a request refused before any byte of it was sent.

### Requirement: No request body in the logs
(webdav-core) A request body SHALL never be logged, at any level. A response body is traced whole at trace level: the multistatus a `PROPFIND`, a `PROPPATCH` or a `REPORT` answers, the calendar and address data a `REPORT` returns included. The crate docs SHALL say both.

### Requirement: URLs printed redacted
(client) Every URL an error, a `Debug` or a log line prints SHALL go through io-http's `HttpUrlLog`, and the credential SHALL never be printed.

## MODIFIED Requirements

### Requirement: Coroutine contract
(coroutines) Every coroutine SHALL be an `async fn` taking an io-free `Io` token first, bounded by the requests it asks: `Yields<HttpSend>`, plus `Yields<HttpRedirectDecide>` for the discovery coroutines. It SHALL perform no I/O itself, every request going up as an `HttpSend` with the default network profile, an owned response coming back.

### Requirement: Standard yield
(coroutines) A coroutine SHALL ask io-http's `HttpSend` through `webdav_send`, which refuses a request whose header value carries a control character without asking anything, fails on a redirect with `UnexpectedRedirect` naming the target, and fails on any other non-2xx status with `HttpStatus`. A redirect is what io-http's `HttpRedirect` reads as one: a 301, 302, 303, 307 or 308 whose `Location` resolves. A 300, a 304 or a 305 is none, whatever `Location` it carries, and fails with `HttpStatus`.

#### Scenario: A 300 carrying a Location
- GIVEN a `GET` the server answers 300 with a `Location`
- WHEN `webdav_send` reads the answer
- THEN it fails with `HttpStatus` of status 300, and a discovery reading the same answer asks the host nothing

### Requirement: Redirect yield
(coroutines) The discovery coroutines SHALL send through `webdav_follow_redirects`, which, on a redirect, asks io-http's `HttpRedirectDecide` through `http_redirect_follow`, proposing `Stop` whatever the target's origin, follows as the host decides (the credential going along only on `FollowWithAuth`), five redirects at most, and fails with `UnexpectedRedirect` naming the target on a redirect not followed. Its output SHALL carry, beside the response and its body, the URL the request ended at: the request's own, or the target of the last redirect followed. io-http asks the host for a request of a safe method (`GET`, `HEAD`, `OPTIONS`, `TRACE`, `PROPFIND`, `REPORT`), so a discovery `PROPFIND` reaches its decision; a request of another method asks nothing and fails on its redirect.

### Requirement: Coroutine chaining
(coroutines) A coroutine SHALL chain another by awaiting it, an error converting with `?`.

#### Scenario: An item listing
- GIVEN the item listing coroutine
- WHEN it awaits the REPORT coroutine and the exchange fails
- THEN the listing fails with the REPORT's error, nothing more asked

### Requirement: Redirects surfaced
(discovery) Discovery coroutines SHALL ask the host to decide a redirect, proposing to stop, follow it as the host decides, and fail with the redirect target when it is not followed. Providers relocate the context root, and only the caller, through its host, decides to go there. A discovery SHALL resolve the href it finds against the URL its request ended at, the target of the last redirect followed, whatever its origin, a relative href not starting with a slash included (RFC 4918 section 8.3), and SHALL give that URL beside what it found.

#### Scenario: Provider relocates the context root
- GIVEN a PROPFIND against the configured context root
- WHEN the server answers 301 with a Location on another authority
- THEN the host is asked, `Stop` proposed, and, leaving it to io-http's layer, the coroutine fails with the redirect target and asks no further exchange

#### Scenario: A host following the relocation
- GIVEN a PROPFIND carrying a credential and a body, redirected by a 301 on the same origin then by a 308 to another authority
- WHEN the host decides `FollowWithAuth`, then `FollowWithoutAuth`
- THEN the same PROPFIND, body included, goes to each target, the credential only to the first, and no more than five redirects are followed

#### Scenario: A principal found at the relocation
- GIVEN a principal discovery the server redirects to another origin, which names the principal `/principals/alice/`
- WHEN the host decides to follow
- THEN the principal is `/principals/alice/` on that other origin, and the discovery gives the target as the URL it ended at

### Requirement: Current user principal
(discovery) The crate SHALL discover the current user principal URL from the DAV context root via the current-user-principal property (RFC 5397), resolved against the URL the request ended at.

### Requirement: Home set resolution
(discovery) The per-protocol home set SHALL be discovered from the principal URL, calendar-home-set for CalDAV and addressbook-home-set for CardDAV, resolved against the URL the request ended at. Each SHALL yield nothing rather than fail when the multistatus carries no matching href. The property holds any number of hrefs (RFC 4791 section 6.2.1, RFC 6352 section 7.1.1): each SHALL be read as its own element, and the first non-empty one SHALL be the home set returned. A property holding no href element at all SHALL be read as its trimmed text, for the servers that write the path bare.

#### Scenario: A principal with two home sets
- GIVEN a principal whose home set property names two hrefs
- WHEN the home set is discovered
- THEN the first href is returned, resolved against the principal URL the request went to

#### Scenario: A home set written as bare text
- GIVEN a principal whose home set property holds a path and no href element
- WHEN the home set is discovered
- THEN that path is returned, resolved against the principal URL the request went to

#### Scenario: A home set found at the relocation
- GIVEN a home set discovery the server redirects to another origin, which names the relative home set `calendars/`
- WHEN the host decides to follow
- THEN the home set is `calendars/` under the redirect target

### Requirement: Light client
(client) The client trait pair SHALL let an application run the methods over its own host, and SHALL run a coroutine the caller builds through `run`, the exchange its own methods use, Closed connection included.

#### Scenario: A raw REPORT
- GIVEN a client with its calendar home set cached
- WHEN the caller runs a REPORT coroutine of its own through `run`
- THEN the REPORT goes through the client's host and its parsed multistatus is returned

#### Scenario: A raw REPORT after the server closed
- GIVEN a client whose server closed the connection it kept alive after the previous response
- WHEN the caller runs a REPORT coroutine of its own through `run`
- THEN the REPORT reaches the server on a fresh connection and its parsed multistatus is returned

### Requirement: Full client
(client) Under the `std` feature, `WebdavClientStd` SHALL implement the trait pair over io-http's `HttpClientStd` on pimalaya-stream's `NetHost`, opening `http` and `https` connections as the requests need them, one per origin, through the TLS and the proxy of its options (the default resolving the proxy from the environment), offering `http/1.1` through ALPN unless the options name protocols, and waiting 60 s for a read by default. Its layer resends a request lost on a reused connection as Closed connection says, so a `PUT` or a `DELETE` whose first attempt landed answers its resend misleadingly: a create (sent with `If-None-Match: *`) or an update gated on `If-Match` fails with a 412, a delete with a 404 (a 412 when gated on `If-Match`), as the client's send error of an HTTP status, for which the network failure accessor gives nothing and the duplicate-UID check says no. The docs of the trait pair, of `WebdavClientStd` and of the write methods (item and card create, update and delete, calendar and address book delete) SHALL say so, and that the caller reads the resource again before taking such a failure for a concurrent change.

### Requirement: TLS providers
(client) The crate SHALL pick no TLS provider: the application enables one on pimalaya-stream (`rustls-ring`, `rustls-aws` or `native-tls`).

### Requirement: No redirect following
(client) The client SHALL never follow a redirect but where the discovery's host decides to (Redirect yield), and SHALL go no further when that redirect leads to another origin (A relocated discovery). A discovery call SHALL fail on a redirect not followed with the discovery send's unexpected-redirect error, any other call with the send error of that name, both carrying the target.

### Requirement: A refused id sends nothing
(client) Every client method taking a collection, item or card id, the own id of a calendar or address book to create or update, a move target and each id of a multiget included, SHALL check it once the home set is known and, refused, SHALL fail with the client's invalid-id error carrying the check's error, asking no request.

#### Scenario: Deleting an address book named ..
- GIVEN a client with its address book home set cached
- WHEN the caller deletes the address book `..`
- THEN the call fails with an invalid-id error naming `..` and no DELETE is written

### Requirement: Closed connection
(client) A request lost on a reused connection the server closed before any byte of its response arrived SHALL be sent again once on a fresh connection, by io-http's layer, for the methods it resends: `GET`, `HEAD`, `PUT`, `DELETE`, `OPTIONS`, `TRACE`, and the safe WebDAV methods `PROPFIND` and `REPORT`. A WebDAV write (`PROPPATCH`, `MKCOL`, `MKCALENDAR`, `COPY`, `MOVE`) lost that way SHALL fail with the network error, sent once. A connection the server closes after a response SHALL be reopened for the next request. A resent `PUT` or `DELETE` whose first attempt landed SHALL reach the caller as the server answers the second: a 412 for a create sent with `If-None-Match: *` or a write gated on `If-Match`, a 404 for an ungated `DELETE`, each a send error of an HTTP status, no network failure and no duplicate UID.

#### Scenario: The server closed after a write
- GIVEN a server answering a PUT with Connection: close and closing
- WHEN the client sends its next request
- THEN the request reaches the server on a fresh connection and its answer is returned

#### Scenario: A discovery lost
- GIVEN a server closing a kept-alive connection as the discovery PROPFIND arrives
- WHEN the layer finds the end of the stream before any byte of the response
- THEN the PROPFIND is sent again on a new connection and the principal is returned

#### Scenario: A property update lost
- GIVEN the same race for a PROPPATCH
- WHEN the layer finds the end of the stream
- THEN the update fails with a network error, the PROPPATCH written once

#### Scenario: A create resent after it landed
- GIVEN a server that stored an item created with `If-None-Match: *` and closed the connection before answering
- WHEN the layer resends the `PUT` on a new connection and the server refuses it
- THEN the create fails with a 412 status error, no network failure and no duplicate UID, the `PUT` written twice

#### Scenario: A delete resent after it landed
- GIVEN the same race for an ungated `DELETE`
- WHEN the layer resends it and the server finds nothing to delete
- THEN the delete fails with a 404 status error, no network failure, the `DELETE` written twice

### Requirement: Feature layering
(packaging) The vocabulary (namespaces, property constants, hrefs and ids, the multistatus parsers and the request body builders) SHALL compile under no feature. The crate SHALL expose a `client` feature gating the coroutines, the client trait pair and the io-free, io-http and secrecy dependencies, on by default, which pulls neither std nor pimalaya-stream; a `server` feature gating the server module; and a `std` feature gating the blocking client and implying `client`, on by default. Every combination SHALL build, none included.

### Requirement: Live suites
(packaging) Ignored integration suites SHALL exercise the full flow against real servers: Radicale and Stalwart from a local script, Fastmail and iCloud from environment credentials, Google from tokens minted out of a service account key, so it runs unattended. The Google suite SHALL mint one token per protocol, asking only the scopes that protocol needs: CardDAV as a user of the domain through domain-wide delegation (`contacts` and `carddav`), CalDAV as the service account itself, inside its own primary calendar (`calendar`). Every flow SHALL open its client through `WebdavClientStd::new`. Providers refusing collection creation (Google, iCloud) SHALL get the same item round trip inside an existing collection, sync-collection from a Depth 0 checkpoint included. Beyond the happy path, the flows SHALL assert the standard refusals: a stale If-Match update refused with 412, an unknown sync token refused as invalid or answered with a full resync (never an empty delta), and, where the run owns the collection, a duplicate UID refused with no-uid-conflict, or with unique-scheduling-object-resource where the server applies RFC 6638 (Fastmail). The full flows SHALL also rename their collection with PROPPATCH, and the card flows SHALL query a card by the UID the server holds. Google CardDAV alone skips the sync and the stale If-Match checks, its deltas reporting no change made over CardDAV and its PUT ignoring If-Match. Each flow SHALL clean up what it created, adopting the id the server answered a create with.

### Requirement: Source layout
(packaging) The source tree SHALL be organised one module per RFC (rfc4918, rfc4791, rfc5397, rfc6352, rfc6578), mirroring how the WebDAV specifications are split. Code spanning the RFC modules SHALL live at the crate root: the optional client and the optional server. Every public type SHALL carry its domain prefix, Webdav for the core and the protocol-neutral pieces, Caldav and Carddav for their layers, and SHALL read domain then target then verb.

### Requirement: Coverage
(packaging) The offline suites SHALL resume every coroutine and every client method against scripted HTTP responses, through io-http's layer when a test scripts the bytes a server sends, every behaviour the spec states pinned by a test; coverage is measured with cargo-tarpaulin on the LLVM engine, and no line target is held. Coverage SHALL NOT be reached by twisting the code to suit the metric; unreachable code is deleted instead.

### Requirement: Unexpected redirect
(webdav-core) A send that follows no redirect SHALL fail on a redirect (a 301, 302, 303, 307 or 308 whose `Location` resolves) with an error carrying the resolved target URL, so the caller can retry there; any other 3xx SHALL fail with the status error.

### Requirement: Authentication
(webdav-core) The crate SHALL take the credential as the whole `Authorization` header value, a `SecretString`, or none to send no `Authorization`: io-http's `HttpAuthBasic` (RFC 7617) and `HttpAuthBearer` (RFC 6750) build it. Coroutines SHALL never observe the credential otherwise than as that header value.

## REMOVED Requirements

### Requirement: Light client stream
(client) The client wrapping a stream the caller opened, the stream exposed, and the way to reconnect given by `connect` or `set_reconnect` and dropped by `set_stream`: connections are the host's, one per origin in io-http's layer.
