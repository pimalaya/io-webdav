---
cairn: spec
capability: coroutines
status: current
---

# Coroutines

Every network exchange in io-webdav is an I/O-free `async fn` on io-free. The host answers the HTTP exchanges it asks, so the same logic runs blocking, async, or against scripted responses in tests.

### Requirement: Coroutine contract
Every coroutine SHALL be an `async fn` taking an io-free `Io` token first, bounded by the requests it asks: `Yields<HttpSend>`, plus `Yields<HttpRedirectDecide>` for the discovery coroutines. It SHALL perform no I/O itself, every request going up as an `HttpSend` with the default network profile, an owned response coming back.

### Requirement: Standard yield
A coroutine SHALL ask io-http's `HttpSend` through `webdav_send`, which refuses a request whose header value carries a control character without asking anything, fails on a redirect with `UnexpectedRedirect` naming the target, and fails on any other non-2xx status with `HttpStatus`. A redirect is what io-http's `HttpRedirect` reads as one: a 301, 302, 303, 307 or 308 whose `Location` resolves. A 300, a 304 or a 305 is none, whatever `Location` it carries, and fails with `HttpStatus`.

#### Scenario: A 300 carrying a Location
- GIVEN a `GET` the server answers 300 with a `Location`
- WHEN `webdav_send` reads the answer
- THEN it fails with `HttpStatus` of status 300, and a discovery reading the same answer asks the host nothing

### Requirement: Redirect yield
The discovery coroutines SHALL send through `webdav_follow_redirects`, which, on a redirect, asks io-http's `HttpRedirectDecide` through `http_redirect_follow`, proposing `Stop` whatever the target's origin, follows as the host decides (the credential going along only on `FollowWithAuth`), five redirects at most, and fails with `UnexpectedRedirect` naming the target on a redirect not followed. Its output SHALL carry, beside the response and its body, the URL the request ended at: the request's own, or the target of the last redirect followed. io-http asks the host for a request of a safe method (`GET`, `HEAD`, `OPTIONS`, `TRACE`, `PROPFIND`, `REPORT`), so a discovery `PROPFIND` reaches its decision; a request of another method asks nothing and fails on its redirect.

### Requirement: Coroutine chaining
A coroutine SHALL chain another by awaiting it, an error converting with `?`.

#### Scenario: An item listing
- GIVEN the item listing coroutine
- WHEN it awaits the REPORT coroutine and the exchange fails
- THEN the listing fails with the REPORT's error, nothing more asked
