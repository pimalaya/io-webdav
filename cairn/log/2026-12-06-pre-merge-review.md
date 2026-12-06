---
cairn: log
change: pre-merge-review
landed: 2026-12-06
---

# Pre-merge review fixes

The coherence review of 2026-12-06 found io-webdav deriving its errors with thiserror, the `Send` variants of `WebdavSendError` and `WebdavFollowRedirectsError` printing the `HttpSendError` they also returned as `source()`, and the hrefs a server answers printed raw where the spec wants every URL through io-http's `HttpUrlLog`. Every error is now written by hand (GUIDELINES crate-008) and says its own level only (crate-009): the two `Send` variants read "WebDAV send failed", the `Multistatus` variants, the `Send` variant of `WebdavSyncCollectionError` and the wrapping variants of `WebdavClientError` stay transparent, as `WebdavClientError::http_send_error` relies on. An href shows through `HttpUrlLog` in `WebdavMemberFailure` (so in `WebdavSendError::MemberFailures`) and `WebdavMultistatusParseError::InvalidProps`, their message and their `Debug`, under the `client` feature that brings io-http, and in the trace lines of the calendar and address book listings and of the enumeration; the whole response body traced at trace level stays as the server sent it.

io-proxy is pinned on `coroutine-v2` and allowed in deny.toml, the lock re-locked on the family's pushed heads (io-free 45a7cce, io-http 8e83850, io-oauth 12395f0, io-proxy c30ace1, pimalaya-stream f204308), fuzz/Cargo.lock re-locked without thiserror, and the MSRV rose to 1.92, the family's single one. The follow_redirects module doc states its rule without history, the CHANGELOG items open with a past-tense summary, the churn of the error messages and of the URL redaction folded, and CONTRIBUTING.md says why the scripted hosts live in tests/common/script.rs (every scripted suite is an integration test) and holds no line coverage target, as the packaging spec says.

Capabilities moved: webdav-core ("An error message says its own level once" added), client ("URLs printed redacted" reworded to name server hrefs, the `client` feature and the response body trace, with two scenarios).

Verified by tests: `no_error_message_repeats_its_source` (tests/client.rs), `server_hrefs_in_errors_show_redacted` (tests/rfc4918.rs) and `hrefs_are_logged_redacted` (tests/logs.rs, a new binary), each seen failing on the code before; every other test passes unchanged, none renamed or removed.
