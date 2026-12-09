# Contributing guide

Thank you for investing your time in contributing to I/O WebDAV.

Whether you are a human or an AI agent, read these in order before touching the code:

1. the [Pimalaya README](https://github.com/pimalaya) for what the project is and how its repositories stack;
2. the [Pimalaya CONTRIBUTING](https://github.com/pimalaya/.github/blob/master/CONTRIBUTING.md) guide, which chains to the shared architecture and guidelines;
3. the inline header documentation, starting with src/lib.rs: it is the architecture document of this crate;
4. the cairn/ folder for the development history and living plans (the Cairn convention: spec/, changes/, log/).

Everything below documents only what differs from the Pimalaya standards.

## Coverage

The offline test suites (tests/rfc4918, rfc4791, rfc5397, rfc6352, rfc6578, client, logs) resume every coroutine and command against scripted HTTP responses, every behaviour the spec states pinned by a test. Coverage is measured with cargo-tarpaulin (LLVM engine), locally and in CI; no line target is held.

The scripted hosts every HTTP crate of the family shares (`script`, `Run`, `send`, `ok`, `send_with`, `fail`, `decide`) live in tests/common/script.rs rather than src/script.rs: the suites driving them are integration tests, which cannot reach a `#[cfg(test)]` module of the library. Each test binary compiles tests/common on its own and uses a part of it, hence its `#![allow(dead_code)]`. The commands run on test catalogues (`app!` and `app_async!`) over the wire net module of tests/common/net.rs, which hands canned response bytes and keeps what was written.

## Live provider tests

Next to the offline suites, ignored integration tests exercise the full coroutine flow against real CalDAV / CardDAV servers. All are gated behind --ignored.

Two run against a local server bootstrapped by a script:

```sh
./tests/radicale.sh
cargo test --test radicale -- --ignored
```

```sh
./tests/stalwart.sh
cargo test --test stalwart -- --ignored
```

The Radicale script runs the server in a container with a single htpasswd user over plain HTTP on port 5232. The Stalwart script provisions one domain and one user, serving DAV on port 8080.

Three run over HTTPS against a real account, each reading its credentials from the environment:

```sh
FASTMAIL_EMAIL="user@fastmail.com" FASTMAIL_APP_PASSWORD="<app-password>" \
  cargo test --test fastmail -- --ignored
```

```sh
GOOGLE_SERVICE_ACCOUNT_KEY_FILE="<key.json>" \
  cargo test --test google -- --ignored
```

```sh
ICLOUD_EMAIL="user@icloud.com" ICLOUD_APP_PASSWORD="<app-password>" \
  ICLOUD_CALENDAR_ID="<calendar-id>" ICLOUD_ADDRESSBOOK_ID="<addressbook-id>" \
  cargo test --test icloud -- --ignored
```

Google acts as `google@pimalaya.org` through a service account with domain-wide delegation; `GOOGLE_ACCESS_TOKEN` takes a hand-minted token instead. Google and iCloud refuse collection creation, so their flows work inside an existing collection.

Each flow cleans up what it created, on failure too.
