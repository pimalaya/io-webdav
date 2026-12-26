---
cairn: tasks
change: two-level-tests
---

# Tasks

- [ ] Owner rulings on the local questions 1 to 5 of the proposal (family Q6 is ruled: ruling 10, the hand-driven tests of the public API stay in tests/ on one shared driver)
- [x] Record the counts per binary before the change (2026-12-14, all features): lib 55, client 58, logs 1, rfc4791 45, rfc4918 69, rfc5397 6, rfc6352 41, rfc6578 14, server 21, 13 live ignored, 42 doctests; defaults: lib 44, the same binaries without server
- [x] delta.md: cairn/spec/packaging.md Coverage and Live suites, cairn/spec/coroutines.md opening paragraph
- [x] U, pure already: 51 rows moved into the closing test module of the function they name (src/rfc4918.rs 34, src/rfc4918/request.rs 4, src/rfc4791/calendar.rs 5, src/rfc4791/item.rs 2, src/rfc6352/addressbook.rs 4, src/rfc6352/card.rs 2), plus the 8 server rows reading the RFC examples (src/server/precondition.rs, propfind.rs, proppatch.rs, mkcol.rs, lock.rs, report.rs 3); parse_multistatus_is_linear_in_wide_bodies and its siblings run on a small stack through `extern crate std;` inside the test module
- [ ] U, server oracles (9 rows of tests/server.rs: a client body builder read by a server parser): left in tests/server.rs until question 4 is ruled
- [x] U, through a helper today: client rows rewritten against the function itself, in src/client.rs (`new_applies_the_defaults` now checks the default decision proposes what the coroutine proposed, the debug redaction, the home set refusals of the path helpers, `discovered`, `check_properties_accepted` twice, the report cache, `calendar_path`/`addressbook_path` and `check_resource_ids` on climbing ids, `async_commands_are_send` as a bare type check over any `WebdavRunAsync` runner) and src/client/error.rs (`http_send_error` on a refused request, the relocated URL redacted, the network failures, the `Display` chain, `is_unsupported_report`, `is_duplicate_uid`)
- [x] Extract `WebdavSession::cache_calendar_reports` and `cache_addressbook_reports` out of the two list commands (behaviour preserving), then write listing_caches_the_reports_each_collection_advertises against them
- [ ] If question 3 is ruled so, add `WebdavSession::item_path` and `card_path`, route every item and card command through them, and pin every refusal on them
- [x] F, coroutines (117 rows through `exchange`): `exchange` now drives the coroutine by hand with `script`, the reply an `HttpResponse` value (`http_response`, `multistatus_response`), the request read back as the wire bytes of `Run::requests`; the two transport-failure rows answer with `fail(HttpSendError::Send(Http11SendError::Eof))`; the rows stay in their binaries (ruling 10), the 4 server round trips in tests/server.rs (question 4)
- [x] F, session (11 rows): a hand driver resuming `Pump::<Net, _, _>` over `WebdavSession::run`, `principal`, `calendar_home_discover` and `addressbook_home_discover`, answering each connect, write and read in process, in src/client.rs tests; a_coroutine_the_caller_runs_goes_through_the_session records what `run` lends its closure and asks nothing
- [x] H (11 rows): kept in tests/ on `script` (ruling 10)
- [x] G: tests/logs.rs stays alone in its binary, already driven by hand
- [x] D (31 rows of tests/client.rs): every covering test checked, then deleted with tests/client.rs and its `[[test]]` entry (see D covers)
- [ ] D (2 rows of tests/icloud.rs): left until question 1 is ruled; tests/google.rs caldav_secondary_calendars left until question 2 is ruled
- [x] Delete the fakes: tests/common/net.rs (142 lines), `Wire`, `app` and the catalogue `exchange` of tests/common/script.rs, the `blocking` and `futures` catalogues of tests/common/mod.rs, the tests/client.rs helpers (with the file)
- [x] Gap 1: tests/google.rs carddav_discovery_follows_the_well_known_redirect (written, run by the `google-tests` job only)
- [x] Gap 2: the full flows (tests/common/live.rs `caldav_body`, `carddav_body`) enumerate with `fallback: true` after the initial sync and check the same members (written, run by the container and Fastmail jobs; not run locally: no image is present and the scripts pull one)
- [x] Gap 3: tests/stalwart.rs caldav_move (written, run by `stalwart-tests`; not run locally, as gap 2)
- [ ] Gap 4: async commands as question 5 rules (no async net host in the family)
- [x] Inline-qualified macro and item paths replaced by a `use` (crate-004): `io_free::app!` in the 42 doc examples (40 hidden, 2 shown), README.md, examples/list_calendars.rs, tests/common/live.rs and tests/google.rs, `io_free::run_traits!` in src/client.rs, `std::...` and `common::...` calls in the test suites
- [x] CONTRIBUTING.md: the Coverage section rewritten for the two levels
- [x] Gates: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` with all features, the defaults, none and `server` alone, `cargo test` with the same four, `cargo deny check`, the family layout guard
- [x] Counts per binary after, every test that went named with its reason (log entry)
- [x] Fold the delta into cairn/spec/packaging.md and cairn/spec/coroutines.md, write cairn/log/2026-12-14-two-level-tests.md
- [ ] Set the change landed and archive it once the owner rows above are ruled

## D covers

Covering tests checked in the working trees on 2026-12-14, for the final sweep.

| Row (tests/client.rs) | Covering repository and test |
|---|---|
| every_request_carries_the_credential | io-webdav src/rfc4918/request.rs request_carries_host_port_auth_and_conditional_headers; tests/radicale.rs caldav, tests/fastmail.rs caldav |
| connect_rejects_unsupported_schemes | io-http src/layer.rs origin_refuses_a_scheme_other_than_http_and_https |
| connect_opens_plain_tcp_for_http | io-http src/layer.rs endpoint_is_tcp_for_http_and_tls_offering_the_alpn_for_https; tests/radicale.rs caldav, tests/stalwart.rs caldav |
| a_refused_connection_surfaces_as_a_connect_failure | io-http tests/layer.rs refused_connection_fails_with_connect |
| http_failures_surface_as_send_errors | io-webdav tests/rfc4918.rs send_raw_maps_failure_statuses_to_http_status |
| discovery_http_failures_surface_as_follow_redirects_errors | io-webdav tests/rfc5397.rs discovery_maps_failure_statuses |
| discovery_redirects_surface_as_unexpected_with_the_target | io-webdav tests/rfc5397.rs discovery_surfaces_redirects; src/client.rs new_applies_the_defaults |
| home_set_discovery_redirects_surface_as_unexpected | io-webdav tests/rfc4918.rs follow_redirects_surfaces_the_redirect |
| calendar_methods_run_their_coroutines, item_methods_run_their_coroutines | io-webdav tests/common/live.rs caldav through tests/radicale.rs, tests/stalwart.rs, tests/fastmail.rs caldav; tests/rfc4791.rs |
| addressbook_methods_run_their_coroutines, card_methods_run_their_coroutines | io-webdav tests/common/live.rs carddav through the same suites; tests/rfc6352.rs |
| sync_cards_enumerates_with_the_fallback_when_asked | io-webdav tests/rfc6578.rs the_fallback_enumerates_with_a_propfind_and_no_token; tests/common/live.rs carddav_body (gap 2) |
| a_request_after_the_server_closed_goes_on_a_fresh_connection | io-http src/layer.rs keep_keeps_one_connection_per_origin_while_the_server_allows_it |
| a_client_given_a_way_to_reconnect_resends_once | io-http tests/layer.rs reused_connection_lost_before_the_response_is_retried |
| a_write_meeting_a_reset_socket_is_resent | io-http src/layer.rs after_error_resends_a_safe_request_lost_with_a_reused_connection |
| a_read_meeting_a_reset_socket_is_resent | io-http src/layer.rs after_error_resends_a_safe_request_lost_with_a_reused_connection; io-http tests/layer.rs reused_connection_lost_before_the_response_is_retried |
| a_request_is_resent_once_at_most | io-http src/layer.rs after_error_fails_on_a_new_connection |
| a_failed_reconnect_surfaces | io-http tests/layer.rs refused_connection_fails_with_connect (the HttpLayer::connect the resend goes through) |
| a_write_lost_on_a_reused_connection_is_sent_once | io-http src/layer.rs after_error_fails_a_write_lost_with_a_reused_connection |
| a_create_lost_on_a_reused_connection_fails_with_the_network_error, a_delete_lost_on_a_reused_connection_fails_with_the_network_error | io-http src/layer.rs after_error_fails_a_write_lost_with_a_reused_connection; io-http src/coroutine.rs http_send_error_finds_a_failure_never_a_refusal |
| a_discovery_request_is_resent_too | io-http src/layer.rs after_error_resends_a_safe_request_lost_with_a_reused_connection |
| a_coroutine_the_caller_runs_is_resent_too | io-http src/layer.rs after_error_resends_a_safe_request_lost_with_a_reused_connection |
| collection_requests_keep_the_trailing_slash, a_clean_id_addresses_the_path_it_did_before | io-webdav src/rfc4918.rs a_clean_collection_id_keeps_its_path, a_collection_path_takes_an_id_starting_with_a_slash_as_is |
| move_item_addresses_both_calendars | io-webdav tests/rfc4791.rs move_item_moves_the_resource_without_overwriting; tests/radicale.rs and tests/fastmail.rs caldav_move |
| an_id_holding_reserved_bytes_is_sent_percent_encoded | io-webdav src/rfc4918.rs a_relative_collection_id_is_percent_encoded, src/rfc4791/item.rs item_join_path_percent_encodes_what_a_segment_cannot_hold, src/rfc6352/addressbook.rs addressbook_multiget_body_lists_escaped_hrefs |
| an_id_round_trips_through_create_list_and_address | io-webdav tests/rfc6352.rs a_listed_card_id_round_trips_through_read, create_and_update_card_return_the_id_a_listing_gives; tests/common/live.rs carddav |
| async_commands_refuse_what_the_blocking_ones_refuse | io-webdav src/client.rs a_collection_id_climbing_out_of_the_home_set_is_refused, a_resource_id_climbing_out_of_its_collection_is_refused |
| async_discovery_runs_then_caches | io-webdav src/client.rs current_user_principal_discovers_then_caches, calendar_home_set_runs_the_full_discovery_then_caches, addressbook_home_set_runs_the_full_discovery_then_caches |

The 14 io-http rows hold while io-http's own two-level change keeps that coverage (its tests/layer.rs runs on a scripted net module today, so its change may move them).
