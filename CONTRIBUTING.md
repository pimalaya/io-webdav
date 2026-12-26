# Contributing guide

Thank you for investing your time in contributing to I/O WebDAV.

Whether you are a human or an AI agent, read these in order before touching the code:

1. the [Pimalaya README](https://github.com/pimalaya) for what the project is and how its repositories stack;
2. the [Pimalaya CONTRIBUTING](https://github.com/pimalaya/.github/blob/master/CONTRIBUTING.md) guide, which chains to the shared architecture and guidelines;
3. the inline header documentation, starting with src/lib.rs: it is the architecture document of this crate;
4. the cairn/ folder for the development history and living plans (the Cairn convention: spec/, changes/, log/).

Everything below documents only what differs from the Pimalaya standards.

## Coverage

The crate tests on two levels (GUIDELINES tests-002). Unit tests live in the closing `#[cfg(test)] mod tests` of the file they test and touch no network: the pure functions (parsers, body builders, paths, id checks, errors), and the session's own coroutines (`WebdavSession::run`, the principal and home set discoveries) driven by hand over io-net's vocabulary in src/client.rs, each connect, write and read answered in process. The io-pim binding is driven the same way in src/pim.rs, src/pim/caldav.rs and src/pim/carddav.rs, on the driver of src/pim/hand.rs. The public coroutines are driven by hand from tests/ (rfc4918, rfc4791, rfc5397, rfc6352, rfc6578, server), sharing one hand driver; tests/logs.rs, which installs a capturing logger, stays alone in its binary. Every behaviour the spec states is pinned by a test. Coverage is measured with cargo-tarpaulin (LLVM engine), locally and in CI; no line target is held.

The hand driver every HTTP crate of the family shares (`script`, `Run`, `send`, `ok`, `send_with`, `fail`, `decide`, `exchange`) lives in tests/common/script.rs: it resumes a coroutine in the test's thread and answers each HTTP request with the next canned reply, with no socket, catalogue or peer. Each test binary compiles tests/common on its own and uses a part of it, hence its `#![allow(dead_code)]`. No module stands in for a host or the network: the commands of `WebdavRun` run against real servers only, in the live suites below.

## Live provider tests

Next to the offline suites, ignored integration tests exercise the full coroutine flow against real CalDAV / CardDAV servers. All are gated behind --ignored.

Two run against a local server bootstrapped by a script:

```sh
./tests/radicale.sh
cargo test --features pim --test radicale -- --ignored
```

```sh
./tests/stalwart.sh
cargo test --features pim --test stalwart -- --ignored
```

The Radicale script runs the server in a container with a single htpasswd user over plain HTTP on port 5232. The Stalwart script provisions one domain and one user, serving DAV on port 8080. `RADICALE_URL` and `STALWART_URL` point the tests at another instance.

Three run over HTTPS against a real account, each reading its credentials from the environment:

```sh
FASTMAIL_EMAIL="user@fastmail.com" FASTMAIL_APP_PASSWORD="<app-password>" \
  cargo test --features pim --test fastmail -- --ignored
```

```sh
GOOGLE_SERVICE_ACCOUNT_KEY_FILE="<key.json>" \
  cargo test --features pim --test google -- --ignored
```

```sh
ICLOUD_EMAIL="user@icloud.com" ICLOUD_APP_PASSWORD="<app-password>" \
  ICLOUD_CALENDAR_ID="<calendar-id>" ICLOUD_ADDRESSBOOK_ID="<addressbook-id>" \
  cargo test --test icloud -- --ignored
```

Google acts as `google@pimalaya.org` through a service account with domain-wide delegation; `GOOGLE_ACCESS_TOKEN` takes a hand-minted token instead. Google and iCloud refuse collection creation, so their flows work inside an existing collection.

The `pim` feature adds to the Radicale, Stalwart, Fastmail and Google suites the cases of the io-pim bindings (tests/common/pim.rs for CardDAV, tests/common/pim/caldav.rs for CalDAV): every capability run through an endpoint, as an application runs them.

Each flow cleans up what it created, on failure too.
