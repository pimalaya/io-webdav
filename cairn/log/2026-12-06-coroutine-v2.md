---
cairn: log
change: coroutine-v2
landed: 2026-12-06
---

# io-webdav on io-free

The crate left its own coroutine model (a `WebdavCoroutine` trait with `WantsRead` and `WantsWrite` yields over io-http 0.9's `Http11Send`, a `WantsRedirect` yield for the discovery, and a std client wrapping one stream with its own reconnect) for io-free, per the family migration (io-free cairn/changes/family-migration, the owner rulings of 2026-12-05 evening) and born aligned with the rulings of 2026-12-06 (io-free cairn/changes/family-alignment).

**The coroutines.** Every coroutine is an `async fn(io, ..)` asking io-http's `HttpSend` through `webdav_send`; `WebdavFooBar::new` became `webdav_foo_bar`, outputs, errors and options keeping their names, and a coroutine chains another by awaiting it where master used `webdav_try`. The vocabulary (namespaces, properties, ids, request body builders, the multistatus parsers and the typed multistatus) did not move, the speed-tuned scanner and the API the benchmarks call included.

**The credential.** The whole `Authorization` value, an `Option<SecretString>`, `None` sending none; `WebdavAuth` and `emit_header` went. The rulings name `http_auth() -> &SecretString`; WebDAV has unauthenticated deployments, so the accessor gives an `Option<&SecretString>`, and every request reads `self.http_auth()`.

**Redirects.** The discovery coroutines send through `webdav_follow_redirects`, which asks `HttpRedirectDecide` through io-http's `http_redirect_follow`, proposing `Stop` whatever the origin, follows as the host decides, five redirects at most, and gives the URL the request ended at. A host leaving the decision to the layer gets master's behaviour, the discovery failing with the target. io-http c496312 (its change webdav-methods) asks the host for every safe method, `PROPFIND` and `REPORT` included. A redirect is what io-http's `HttpRedirect` reads as one (301, 302, 303, 307, 308); master took any 3xx carrying a `Location`, so a 300, 304 or 305 now fails with its status.

**Resending.** io-http's layer resends a request lost on a reused connection for `GET`, `HEAD`, `PUT`, `DELETE`, `OPTIONS`, `TRACE`, `PROPFIND` and `REPORT`. Master resent any method; a `PROPPATCH`, `MKCOL`, `MKCALENDAR`, `COPY` or `MOVE` lost that way now fails with the network error, sent once. A `PUT` or a `DELETE` whose first attempt landed answers its resend with a 412 or a 404, as master's resend did.

**The client.** The `WebdavClient`/`WebdavClientAsync` trait pair under `client` (no std, no pimalaya-stream, no rand), its state in a `WebdavContext`, methods named target then verb (`calendar_list`, `item_create`), `WebdavClientError::http_send_error`; `WebdavClientStd` under `std` wraps io-http's `HttpClientStd` with `WebdavClientStdOptions { tls, proxy, read_timeout }` (60 s), `http/1.1` offered by default, a redacting `Debug`. Master's stream, `connect`, `set_reconnect` and `set_stream` went: connections are the host's, one per origin. The TLS features and anyhow went: the application picks its provider on pimalaya-stream. io-free, io-http, io-oauth (dev) and pimalaya-stream come by git pins on their `coroutine-v2` branches, which deny.toml allows.

**Logs.** Request bodies are no longer logged (`WebdavRequest::body`); the URLs of errors print through io-http's `HttpUrlLog`.

**Untouched.** The server side (`server` feature) depends on the vocabulary only; its suite keeps the client coroutines as its oracle, run through the scripted host. The fuzz crate needs only `server`. The active change the-multistatus-second-pass is parked until after this port.

**The fresh review's findings, fixed.**
- A followed discovery redirect resolved the href against the old origin: `webdav_follow_redirects` now gives `WebdavFollowRedirectsOk { url, response, body }`, the three discovery coroutines resolve their href against `url` (a relative one not starting with `/` included), and the client fails a discovery followed to another origin than its base URL with the new `WebdavClientError::DiscoveryRelocated(url)`, printed through `HttpUrlLog`, going on neither there nor back to the base URL. A principal named on another host without a redirect (iCloud's partition host) is still asked by its path on the base URL.
- io-http's resend of a landed write documented (the trait pair, `WebdavClientStd`, the item and card create, update and delete methods, the calendar and address book delete methods, the delta, the CHANGELOG) and pinned.
- `http_auth()` overrides were ignored: every request now reads `self.http_auth()` (`request_parts` takes it).
- Response bodies traced: src/rfc4918/request.rs and the lib.rs conventions say what is true, request bodies never logged and the multistatus of a `PROPFIND`, `PROPPATCH` or `REPORT` traced whole; the traces are unchanged.
- Spec requirements false once folded rewritten in the delta: webdav-core Unexpected redirect and Authentication, packaging Coverage, Source layout and Live suites, discovery Current user principal and Home set resolution.
- A 300, 304 or 305 with a `Location` is `HttpStatus`: delta Standard yield, the CHANGELOG and the src/rfc4918/send.rs module docs say so.
- Docs without std: every module example running `WebdavClientStd` is gated on `std`, and the links to `WebdavClientStd` outside std-gated items and to the `server` module in lib.rs are plain text.
- Test hygiene: a duplicated doc line and three `//` section markers gone from tests/client.rs, the stale NOTE comments of tests/common/live.rs rewritten as `///` on the flows, `connect_surfaces_tls_failures` documented as testing a refused connection, src/rfc4791/item/enumerate.rs rewrapped.

**Capabilities moved.**
- coroutines: MODIFIED "Coroutine contract", "Standard yield" (a new scenario), "Redirect yield", "Coroutine chaining" (its scenario replaced: no coroutine re-yields an inner read).
- discovery: MODIFIED "Current user principal", "Home set resolution" (scenarios resolved against the principal URL the request went to, one added), "Redirects surfaced" (two scenarios added).
- client: MODIFIED "Light client", "Full client", "TLS providers", "No redirect following", "A refused id sends nothing", "Closed connection" (four scenarios added); ADDED "Client trait pair", "A relocated discovery fails", "A network failure is told apart", "URLs printed redacted"; REMOVED "Light client stream", whose stream, `connect`, `set_reconnect` and `set_stream` the replaced "Light client" and "Closed connection" no longer state.
- packaging: MODIFIED "Feature layering", "Source layout", "Coverage" (no line target held), "Live suites" (`WebdavClientStd::new`).
- webdav-core: MODIFIED "Unexpected redirect", "Authentication"; ADDED "No request body in the logs".

**Verified.** Master's 339 tests listed with doctests. Tests of master not kept under their name: `basic_encodes_credentials` and `bearer_prepends_scheme` (gone with `WebdavAuth`, the encoding being io-http's), `none_emits_nothing` (moved to `rfc4918::request::tests`), `set_stream_swaps_the_transport` and `a_client_without_a_way_to_reconnect_surfaces_the_closed_stream` (no stream, no way to reconnect); the `connect_*`, resend, `io_failures_surface_as_io_errors`, `follow_redirects_surfaces_the_redirect` and `discovery_surfaces_redirects` tests kept their names with other bodies. The scripted host (tests/common/script.rs) runs coroutines inside io-http's layer over canned response bytes, so the suites kept their HTTP fixtures. `follow_redirects_asks_a_decision_for_a_propfind` (renamed from `follow_redirects_asks_no_decision_for_a_propfind` and inverted), `follow_redirects_on_a_propfind_follows_as_the_host_decides` and `follow_redirects_stops_after_five_redirects` on a `PROPFIND` fail on io-http 910c308; `a_discovery_request_is_resent_too` and `a_coroutine_the_caller_runs_is_resent_too` were un-ignored and pass, failing on io-http 910c308; `a_write_lost_on_a_reused_connection_is_sent_once` pins the writes left out of the resend. The review's `review_followed_redirect_resolves_href_against_the_old_origin` and `review_http_auth_override_is_ignored` failed on the port before their fixes, ported as `a_followed_redirect_resolves_the_principal_against_its_target` and `every_request_carries_what_http_auth_gives`, with the relocation tests of tests/client.rs beside them; `a_create_resent_after_it_landed_reads_412` and `a_delete_resent_after_it_landed_reads_404` pin the port's behaviour, passing before and after; `a_300_304_or_305_with_a_location_fails_with_its_status` replaced the review's test of master's behaviour. `cargo test --no-default-features --features client` (doctests included) and `RUSTDOCFLAGS="-D warnings" cargo doc --no-default-features --features client` pass. The live suites compile and were not run. Coverage was not measured in this round.

**Left open.**
- Owner (io-http): whether the layer resends writes at all, `PUT` and `DELETE` included; a decision to resend the WebDAV writes moves `a_write_lost_on_a_reused_connection_is_sent_once`.
- Owner (family-wide): personal data at trace level, the multistatus of a `PROPFIND`, `PROPPATCH` or `REPORT` traced whole, calendar and address data included.
- Owner: accept `http_auth() -> Option<&SecretString>` against the ruling's `&SecretString`.
- Coverage not measured: the `Debug` arms of `WebdavSendError`, `WebdavFollowRedirectsError` and `WebdavClientError` without a URL and the `Transport` arm of `WebdavClientStd::run` are not run, and master's own gaps in rfc4791/item.rs and rfc6578/sync_collection.rs remain.
- The consumers: neverest, cardamum, calendula, unfog, carillon and the Android app, each moving its pins to the `coroutine-v2` branches together.
