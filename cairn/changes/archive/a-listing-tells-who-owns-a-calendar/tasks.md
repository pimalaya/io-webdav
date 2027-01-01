---
cairn: tasks
change: a-listing-tells-who-owns-a-calendar
---

# Tasks

- [x] src/rfc4918.rs: `OWNER` and `CURRENT_USER_PRIVILEGE_SET`, and the reader of a privilege set.
- [x] src/rfc4791/calendar.rs: both in `LIST_PROPS`; `CaldavCalendar::owner`, `privileges` and `types`; src/rfc4791/calendar/list.rs fills them.
- [x] src/rfc4918/send.rs: `WebdavSendError::PropertiesRejected` and the check of a creation answered 207; src/rfc4791/calendar/create.rs runs it.
- [x] Tests: tests/rfc4791.rs `a_listed_calendar_tells_its_owner_its_privileges_and_its_types` and `a_creation_refused_in_a_multistatus_is_a_failure`, each seen failing with its rule removed.
- [x] fmt, `cargo test --all-features`, `cargo test --no-default-features`, clippy `--all-targets -D warnings` over all, default and no default features, rustdoc with broken and private links denied, `cargo deny check`.
- [x] CHANGELOG; spec (caldav.md, see delta.md) folded; log cairn/log/2027-01-01-a-listing-tells-who-owns-a-calendar.md; status landed.
