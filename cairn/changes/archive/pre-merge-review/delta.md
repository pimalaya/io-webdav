---
cairn: delta
change: pre-merge-review
---

# Delta

## ADDED Requirements

### Requirement: An error message says its own level once
(webdav-core) Every error SHALL be written by hand, with its own `Display` and `Error`, and no derive crate. A `Display` SHALL never print the error it wraps, which `source()` alone returns, so that a chain walked through `source()` says each level once; a variant holding only a cause opaque to the caller (a status and its summarised body) MAY print it. A transparent variant (the `Multistatus` variants of `WebdavSendError` and `WebdavFollowRedirectsError`, the `Send` variant of `WebdavSyncCollectionError`, and the variants of `WebdavClientError` wrapping another error) SHALL show its inner error's message and hand on its inner error's source.

#### Scenario: A connection that could not open
- GIVEN a host failing a request with io-http's `HttpSendError::Connect`
- WHEN the client error of that request is walked through `source()`
- THEN it reads "WebDAV send failed", then "HTTP send failed: cannot connect", then the network error, no level repeating another

## MODIFIED Requirements

### Requirement: URLs printed redacted
(client) Every URL an error prints, in its message or its `Debug`, every URL the `Debug` of `WebdavContext` or `WebdavClientStd` prints, and every URL a log line prints, an href a server answered included, SHALL go through io-http's `HttpUrlLog`, and the credential SHALL never be printed. The errors of the vocabulary built without the `client` feature, which brings io-http, show an href as it came. A response body traced whole (No request body in the logs, webdav-core) shows as the server sent it.

#### Scenario: A member failure on an absolute href
- GIVEN a `DELETE` answered 207 naming a failed member by an absolute href carrying a userinfo and a query value
- WHEN the error is printed or debugged
- THEN the href shows as `HttpUrlLog` does, the userinfo marked and the query value redacted

#### Scenario: A listing skipping a collection
- GIVEN a calendar listing whose answer names a collection that is no calendar by an absolute href carrying a userinfo and a query value
- WHEN the listing traces the skipped response
- THEN the trace line shows the href as `HttpUrlLog` does

## REMOVED Requirements
