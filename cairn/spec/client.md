---
cairn: spec
capability: client
status: current
---

# Client

The client trait pair, gated behind the client feature, runs one method per WebDAV operation over a host the application implements; the std feature adds `WebdavClientStd`, a ready-made host for callers who want a working client rather than a coroutine to drive.

### Requirement: Light client
The client trait pair SHALL let an application run the methods over its own host, and SHALL run a coroutine the caller builds through `run`, the exchange its own methods use, Closed connection included.

#### Scenario: A raw REPORT
- GIVEN a client with its calendar home set cached
- WHEN the caller runs a REPORT coroutine of its own through `run`
- THEN the REPORT goes through the client's host and its parsed multistatus is returned

#### Scenario: A raw REPORT after the server closed
- GIVEN a client whose server closed the connection it kept alive after the previous response
- WHEN the caller runs a REPORT coroutine of its own through `run`
- THEN the REPORT reaches the server on a fresh connection and its parsed multistatus is returned

### Requirement: Full client
Under the `std` feature, `WebdavClientStd` (module `client::std`) SHALL implement the trait pair over io-http's `HttpClientStd` on pimalaya-stream's `NetHost`, opening `http` and `https` connections as the requests need them, one per origin, through the TLS and the proxy of its options, `WebdavClientOptions` beside it (the default resolving the proxy from the environment), offering `http/1.1` through ALPN unless the options name protocols, and waiting 60 s for a read by default. Its layer resends only a request of a safe method lost on a reused connection, as Closed connection says, so a `PUT` or a `DELETE` lost that way fails with the network error that lost it, written once, which the network failure accessor finds. The docs of the trait pair, of `WebdavClientStd` and of the write methods (item and card create, update and delete, calendar and address book delete) SHALL say so, and that the caller reads the resource again before sending it again, since its first attempt may have landed: a second create sent with `If-None-Match: *` or update gated on `If-Match` would fail with a 412, a second delete with a 404.

### Requirement: TLS providers
The crate SHALL pick no TLS provider: the application enables one on pimalaya-stream (`rustls-ring`, `rustls-aws` or `native-tls`).

### Requirement: Discovery cache
The client SHALL cache the principal URL and both home sets, plus the reports each listed collection advertises. Each discovery step SHALL resolve the previous one when it is not cached. A method needing a home set that was never resolved SHALL fail with a dedicated missing-cache error rather than guess a path.

### Requirement: No redirect following
The client SHALL never follow a redirect but where the discovery's host decides to (Redirect yield), and SHALL go no further when that redirect leads to another origin (A relocated discovery). A discovery call SHALL fail on a redirect not followed with the discovery send's unexpected-redirect error, any other call with the send error of that name, both carrying the target.

#### Scenario: Context root moved
- GIVEN a client configured with a context root the provider redirects away from
- WHEN discovery runs and the host does not follow
- THEN the call fails with the redirect target, and the caller retries with a client whose base URL is that target

### Requirement: Collection paths
A request on a calendar or an address book itself, a listing, an enumeration, a multiget or a sync, SHALL address the collection path with its trailing slash (RFC 4918 section 5.2), the form a server would otherwise redirect to.

#### Scenario: A report on a calendar
- GIVEN a calendar id under the cached home set
- WHEN the client enumerates its items
- THEN the REPORT addresses the calendar path ending in a slash

### Requirement: A refused id sends nothing
Every client method taking a collection, item or card id, the own id of a calendar or address book to create or update, a move target and each id of a multiget included, SHALL check it once the home set is known and, refused, SHALL fail with the client's invalid-id error carrying the check's error, asking no request.

#### Scenario: Deleting an address book named ..
- GIVEN a client with its address book home set cached
- WHEN the caller deletes the address book `..`
- THEN the call fails with an invalid-id error naming `..` and no DELETE is written

### Requirement: Closed connection
A request lost on a reused connection the server closed before any byte of its response arrived SHALL be sent again once on a fresh connection, by io-http's layer, when its method is safe: `GET`, `HEAD`, `OPTIONS`, `TRACE`, and the safe WebDAV methods `PROPFIND` and `REPORT`. A write (`PUT`, `DELETE`, `PROPPATCH`, `MKCOL`, `MKCALENDAR`, `COPY`, `MOVE`) lost that way SHALL fail with the network error that lost it, which `http_send_error` finds, written once and no new connection opened for it: its first attempt may have landed, and the caller reads the resource again before sending it again. A connection the server closes after a response SHALL be reopened for the next request.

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

#### Scenario: A create lost
- GIVEN the same race for a `PUT` creating an item with `If-None-Match: *`
- WHEN the layer finds the end of the stream
- THEN the create fails with the network error, no duplicate UID, the `PUT` written once and no new connection opened

#### Scenario: A delete lost
- GIVEN the same race for an ungated `DELETE`
- WHEN the layer finds the end of the stream
- THEN the delete fails with the network error, the `DELETE` written once and no new connection opened

### Requirement: Client trait pair
The crate SHALL offer, under the `client` feature and without std, a blocking `WebdavClient` and an async `WebdavClientAsync` trait, written once by one macro: an implementor gives `run`, which pumps a coroutine over io-http's `Http` vocabulary against its transport, and the accessors to a `WebdavContext` (base URL, `User-Agent`, credential, discovery caches), and inherits every method. Every request a method sends SHALL carry the credential `http_auth()` gives, an implementor overriding the accessor included. The async twin SHALL require `Send` only and return `Send` futures. The trait docs SHALL say that the host stamps the network profile, that the coroutines read with no deadline of their own, that a host hands a 3xx back unchanged and never follows it itself, answering `HttpRedirectDecide` to decide a redirect of the discovery, that a discovery followed to another origin fails (A relocated discovery), that a write lost with a reused connection fails with its network error, written once, for the caller to read the resource again before sending it again (Closed connection), and why `http_auth()` gives an `Option<&SecretString>` where the other HTTP crates of the family require a credential: a WebDAV server may serve without authentication, and an application may configure none.

#### Scenario: An application host
- GIVEN an application implementing `run` over its own HTTP stack
- WHEN it calls `calendar_list` on its client
- THEN the listing runs through its `run`, answering one `HttpSend`

#### Scenario: A credential from the accessor
- GIVEN an implementor whose `http_auth()` gives a credential its context does not hold
- WHEN it discovers its calendar home set and lists its calendars
- THEN each of the three requests carries that credential

### Requirement: A relocated discovery fails
A discovery method (principal, calendar home set, address book home set) whose request the host followed to another origin than the base URL SHALL fail with the client's relocated-discovery error carrying the URL the discovery ended at, caching nothing and asking nothing more, neither at that origin nor at the base URL, whatever the host decided for the credential. A discovery followed on the base URL's origin SHALL go on, what it found resolved against the URL it ended at and addressed by its path on the base URL. A principal or a home set the server names on another origin, nothing redirected, SHALL be addressed by its path on the base URL. The error's docs SHALL say that a caller accepting the move builds a client with that URL as its base URL, which sends that origin the credential.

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
The client error SHALL give the `HttpSendError` an exchange failed with, found through its source chain with io-http's public walk, whatever the method, and nothing for a failure of WebDAV's own or for a request refused before any byte of it was sent.

### Requirement: URLs printed redacted
Every URL an error prints, in its message or its `Debug`, every URL the `Debug` of `WebdavContext` or `WebdavClientStd` prints, and every URL a log line prints, an href a server answered included, SHALL go through io-http's `HttpUrlLog`, and the credential SHALL never be printed. The errors of the vocabulary built without the `client` feature, which brings io-http, show an href as it came. A response body traced whole (No request body in the logs, webdav-core) shows as the server sent it.

#### Scenario: A member failure on an absolute href
- GIVEN a `DELETE` answered 207 naming a failed member by an absolute href carrying a userinfo and a query value
- WHEN the error is printed or debugged
- THEN the href shows as `HttpUrlLog` does, the userinfo marked and the query value redacted

#### Scenario: A listing skipping a collection
- GIVEN a calendar listing whose answer names a collection that is no calendar by an absolute href carrying a userinfo and a query value
- WHEN the listing traces the skipped response
- THEN the trace line shows the href as `HttpUrlLog` does
