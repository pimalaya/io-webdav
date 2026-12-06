---
cairn: change
id: pre-merge-review
status: landed
created: 2026-12-06
---

# Pre-merge review fixes

## Why

The coherence review of 2026-12-06, run before `coroutine-v2` is squashed into master, named io-webdav several times. Its errors derived thiserror (GUIDELINES crate-008), and the `Send` variants of `WebdavSendError` and `WebdavFollowRedirectsError` printed the `HttpSendError` they also returned as `source()` (crate-009), so a chain read "WebDAV send failed: HTTP send failed: cannot connect" above "HTTP send failed: cannot connect". The spec says every URL an error, a `Debug` or a log line prints goes through io-http's `HttpUrlLog`, yet the hrefs a server answers were printed raw: in `WebdavMemberFailure` (so in `WebdavSendError::MemberFailures`), in `WebdavMultistatusParseError::InvalidProps`, and in the trace lines of the calendar and address book listings and of the enumeration; an href may be an absolute URL (iCloud) carrying a userinfo or a token. The crate did not pin io-proxy, which pimalaya-stream's `net` needs from its branch, and cargo-deny's `allow-git` list would refuse it. A module doc of src/rfc4918/follow_redirects.rs told history ("kept from before io-free"), and the CHANGELOG `[Unreleased]` items opened with noun phrases.

## What

- Every error written by hand, thiserror removed; no `Display` prints the error it wraps, transparent variants forwarding as thiserror's `transparent` did. The `Send` variants of `WebdavSendError` and `WebdavFollowRedirectsError` read "WebDAV send failed" alone.
- A server's href shown through io-http's `HttpUrlLog` in the `Display` and the `Debug` of `WebdavMemberFailure` and of `WebdavMultistatusParseError::InvalidProps` (under `client`, which brings io-http), and in the trace lines of `caldav_calendar_list`, `carddav_addressbook_list` and `webdav_sync_collection`. The whole response body traced at trace level stays as the server sent it, as webdav-core's "No request body in the logs" says.
- io-proxy pinned on `coroutine-v2` and allowed in deny.toml; the lock re-locked on the family's pushed heads, fuzz/Cargo.lock re-locked without thiserror.
- The minimum supported Rust version rises from 1.89 to 1.92, one MSRV for the whole family (owner ruling of 2026-12-06).
- The history sentence of src/rfc4918/follow_redirects.rs reworded as the rule; CHANGELOG items opening with a past-tense summary, the churn of the error messages and of the URL redaction folded; CONTRIBUTING.md says where the scripted hosts live and why, and no longer claims a line coverage target the spec does not hold.

Checked and left as they are: the trait pair already carries the resend paragraph, `WebdavClientAsync` referring to it; the std client already defaults to io-http's `HTTP_READ_TIMEOUT`; io-webdav has no "worth sending again" helper; the scripted hosts keep the family shape in tests/common/script.rs, every scripted suite being an integration test.

Capabilities: webdav-core, client.
