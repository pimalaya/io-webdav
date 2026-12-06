---
cairn: tasks
change: pre-merge-review
---

# Tasks

- [x] Errors written by hand in src/client.rs (`WebdavClientError`), src/rfc4918.rs (`WebdavIdError`, `WebdavMultistatusParseError`), src/rfc4918/send.rs (`WebdavSendError`), src/rfc4918/follow_redirects.rs (`WebdavFollowRedirectsError`), src/rfc6578/sync_collection.rs (`WebdavSyncCollectionError`) and src/server/body.rs (`WebdavBodyParseError`); thiserror removed from Cargo.toml, fuzz/Cargo.lock re-locked without it
- [x] Test `no_error_message_repeats_its_source` (tests/client.rs), driving the script host's `fail` and `Run::wire`, both unused before, seen failing on the code before ("WebDAV send failed: HTTP send failed: cannot connect" repeats "HTTP send failed: cannot connect")
- [x] Hrefs through `HttpUrlLog`: `WebdavMemberFailure` (`Display`, `Debug`), `WebdavMultistatusParseError::InvalidProps` (`Display`, `Debug`), the trace lines of src/rfc4791/calendar/list.rs, src/rfc6352/addressbook/list.rs and src/rfc6578/sync_collection.rs
- [x] Test `server_hrefs_in_errors_show_redacted` (tests/rfc4918.rs), seen failing on the code before ("WebDAV server failed on https://alice:hunter2@dav.example.org/dav/x.ics?token=s3cr3t (423)")
- [x] Test `hrefs_are_logged_redacted` (tests/logs.rs, its own binary for the global logger), seen failing on the code before ("skip non-calendar response https://alice:hunter2@dav.example.org/dav/plain/?token=s3cr3t"); it leaves the whole response body trace aside
- [x] io-proxy pinned on `coroutine-v2` in `[patch.crates-io]`, `https://github.com/pimalaya/io-proxy` in deny.toml's `allow-git`; Cargo.lock re-locked on io-free 45a7cce, io-http 8e83850, io-oauth 12395f0, io-proxy c30ace1 (from git, no longer crates.io) and pimalaya-stream f204308
- [x] `rust-version` raised to 1.92 in Cargo.toml (no other current file names the MSRV)
- [x] The history sentence of the src/rfc4918/follow_redirects.rs module doc reworded as the rule
- [x] CHANGELOG `[Unreleased]`: every item opening with a past-tense summary; the error and URL redaction entries folded into their final state; entries for the errors, the hrefs and the MSRV
- [x] CONTRIBUTING.md: the offline suites listed with logs, no line coverage target, where the scripted hosts live and why
- [x] Checked, nothing to change: the resend paragraph of the trait pair, the std client's read timeout (io-http's `HTTP_READ_TIMEOUT`), no "worth sending again" helper in the crate, the script host's family shape
- [x] Spec folded, log written, change archived
