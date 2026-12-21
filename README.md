# I/O WebDAV [![Documentation](https://img.shields.io/docsrs/io-webdav?style=flat&logo=docs.rs&logoColor=white)](https://docs.rs/io-webdav/latest/io_webdav) [![Coverage](https://img.shields.io/codecov/c/github/pimalaya/io-webdav/master?style=flat&logo=codecov&logoColor=white)](https://codecov.io/gh/pimalaya/io-webdav) [![Matrix](https://img.shields.io/badge/chat-%23pimalaya-blue?style=flat&logo=matrix&logoColor=white)](https://matrix.to/#/#pimalaya:matrix.org) [![Mastodon](https://img.shields.io/badge/news-%40pimalaya-blue?style=flat&logo=mastodon&logoColor=white)](https://fosstodon.org/@pimalaya) [![Sponsor](https://img.shields.io/badge/sponsor-pink?style=flat&logo=github-sponsors&logoColor=white)](https://pimalaya.org/sponsor/)

WebDAV client and server library for Rust

This library is composed of 2 layers, all no_std, behind the `client` feature (enabled by default):

- Low-level **I/O-free** coroutines on [io-free](https://github.com/pimalaya/io-free): `async fn`s containing the whole WebDAV, CalDAV and CardDAV logic, each request one io-http `HttpSend` that the host answers, usable anywhere
- High-level **commands**: `WebdavRun` and `WebdavRunAsync`, io-free's runners extended with one command per operation, called on the application's `app!` catalogue with a `WebdavSession` lent from command to command; the sockets, TLS and proxy belong to its net module ([io-net-std](https://github.com/pimalaya/io-net-std) ships one)

## Table of contents

- [Features](#features)
- [RFC coverage](#rfc-coverage)
- [Usage](#usage)
- [Examples](#examples)
- [AI policy](https://github.com/pimalaya/.github/blob/master/AI_POLICY.md)
- [License](#license)
- [Social](#social)
- [Contributing](./CONTRIBUTING.md)
- [Sponsoring](#sponsoring)

## Features

- **I/O-free coroutines**: no_std `async fn`s, usable from any blocking or async runtime, over io-http's layer or an HTTP stack of the application's own.
- **CalDAV**: calendar collections and calendar object resources, items moved between calendars, with discovery of the calendar home set.
- **CardDAV**: address book collections and contact cards, with discovery of the address book home set.
- **Discovery**: current-user-principal lookup and home-set resolution, a redirect decided by the session (stopping by default) instead of followed.
- **Incremental sync**: collection synchronization with sync tokens, batch multiget and ETag-only enumeration for change detection, on both calendars and address books.
- **Authentication**: any `Authorization` header value (HTTP Basic, Bearer), held as a secret.
- **io-pim backend** (requires `pim` feature): `pim::caldav::CaldavPimConfig` serves the calendars and their items, and `pim::carddav::CarddavPimConfig` the address books and cards of an account, through the capabilities of [io-pim](https://github.com/pimalaya/io-pim), on the `WebdavSession` its caller lends.
- **Commands** (requires `client` feature): `WebdavRun` and `WebdavRunAsync`, every operation as a command of the application's catalogue, the connections of a session kept alive and reopened once the server closed them. The crate ships no client and picks no TLS provider: the catalogue's net module connects.
- **Server side** (`server` feature): session-free parsers for request bodies and WebDAV headers, plus multistatus and `DAV:error` writers, for a server that owns its HTTP stack.

> [!TIP]
> I/O WebDAV is written in [Rust](https://www.rust-lang.org/) and uses [cargo features](https://doc.rust-lang.org/cargo/reference/features.html) to gate the client layers. The default feature set is declared in [Cargo.toml](./Cargo.toml) or on [docs.rs](https://docs.rs/crate/io-webdav/latest/features).

## RFC coverage

| RFC    | What is covered                                                                                                        |
|--------|-----------------------------------------------------------------------------------------------------------------------|
| [4918] | WebDAV core: property discovery and patching, collection creation, copy, move, delete, get, put, options, report and multistatus parsing |
| [4791] | CalDAV: calendar collections and calendar object resources, with calendar home-set discovery, batch multiget and ETag-only enumeration |
| [5397] | WebDAV current principal: current-user-principal discovery                                                             |
| [6352] | CardDAV: address book collections and contact cards, with address book home-set discovery, batch multiget and ETag-only enumeration |
| [6578] | Collection synchronization: sync-collection report and sync tokens                                                    |
| [6638] | CalDAV scheduling: a write refused because another calendar of the user already holds the UID                          |

[4918]: https://www.rfc-editor.org/rfc/rfc4918
[4791]: https://www.rfc-editor.org/rfc/rfc4791
[5397]: https://www.rfc-editor.org/rfc/rfc5397
[6352]: https://www.rfc-editor.org/rfc/rfc6352
[6578]: https://www.rfc-editor.org/rfc/rfc6578
[6638]: https://www.rfc-editor.org/rfc/rfc6638

## Usage

An application declares its catalogue once with io-free's `app!`, then calls the commands of `WebdavRun` on it, lending each a `WebdavSession` that holds the base URL, the credential, what discovery cached and the connections kept from command to command:

```rust,ignore
use std::sync::Arc;

use io_free::app;
use io_net_std::view::NetView;
use io_webdav::client::{WebdavRun, WebdavSession};

app! {
    net: io_net_std;
    env: io_env_std;
}

/// The application's configuration, sharing its net view.
struct Config(Arc<NetView>);

impl AsRef<Arc<NetView>> for Config {
    fn as_ref(&self) -> &Arc<NetView> {
        &self.0
    }
}

let config = Config(Arc::new(NetView::default()));
let mut app = App::new(&config);
let mut session = WebdavSession::new(base_url, Some(http_auth));

app.caldav_calendar_home_set(&mut session)?;
let calendars = app.caldav_calendar_list(&mut session)?;
let items = app.caldav_item_list(&mut session, "personal", "VEVENT")?;
```

An async catalogue (`app_async!`) runs the same commands through `WebdavRunAsync`, each a `Send` future. Any other coroutine of the crate runs through `WebdavSession::run` inside `app.run`.

See documentation at [docs.rs](https://docs.rs/io-webdav/latest/io_webdav).

## Examples

See complete examples at [./examples](./examples).

## License

This project is licensed under either of:

- [MIT license](LICENSE-MIT)
- [Apache License, Version 2.0](LICENSE-APACHE)

## Social

- Chat on [Matrix](https://matrix.to/#/#pimalaya:matrix.org)
- News on [Mastodon](https://fosstodon.org/@pimalaya) or [RSS](https://fosstodon.org/@pimalaya.rss)
- Mail at [pimalaya.org@posteo.net](mailto:pimalaya.org@posteo.net)

## Sponsoring

[![nlnet](https://nlnet.nl/logo/banner-160x60.png)](https://nlnet.nl/)

Special thanks to the [NLnet foundation](https://nlnet.nl/) and the [European Commission](https://www.ngi.eu/) that have been financially supporting the project for years:

- 2022 → 2023: [NGI Assure](https://nlnet.nl/project/Himalaya/)
- 2023 → 2024: [NGI Zero Entrust](https://nlnet.nl/project/Pimalaya/)
- 2024 → 2026: [NGI Zero Core](https://nlnet.nl/project/Pimalaya-PIM/)
- 2026 → 2027: [NGI Zero Commons Fund](https://nlnet.nl/project/Pimalaya-pimdir/)

This program is part of Pimalaya, free software funded entirely by grants and donations. If you find it useful, consider [sponsoring](https://pimalaya.org/sponsor/) its development:

[![GitHub](https://img.shields.io/badge/-GitHub%20Sponsors-fafbfc?logo=GitHub%20Sponsors)](https://github.com/sponsors/soywod)
[![Ko-fi](https://img.shields.io/badge/-Ko--fi-ff5e5a?logo=Ko-fi&logoColor=ffffff)](https://ko-fi.com/pimalaya)
[![Buy Me a Coffee](https://img.shields.io/badge/-Buy%20Me%20a%20Coffee-ffdd00?logo=Buy%20Me%20A%20Coffee&logoColor=000000)](https://www.buymeacoffee.com/pimalaya)
[![Liberapay](https://img.shields.io/badge/-Liberapay-f6c915?logo=Liberapay&logoColor=222222)](https://liberapay.com/pimalaya)
[![thanks.dev](https://img.shields.io/badge/-thanks.dev-000000?logo=data:image/svg+xml;base64,PHN2ZyB3aWR0aD0iMjQuMDk3IiBoZWlnaHQ9IjE3LjU5NyIgY2xhc3M9InctMzYgbWwtMiBsZzpteC0wIHByaW50Om14LTAgcHJpbnQ6aW52ZXJ0IiB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciPjxwYXRoIGQ9Ik05Ljc4MyAxNy41OTdINy4zOThjLTEuMTY4IDAtMi4wOTItLjI5Ny0yLjc3My0uODktLjY4LS41OTMtMS4wMi0xLjQ2Mi0xLjAyLTIuNjA2di0xLjM0NmMwLTEuMDE4LS4yMjctMS43NS0uNjc4LTIuMTk1LS40NTItLjQ0Ni0xLjIzMi0uNjY5LTIuMzQtLjY2OUgwVjcuNzA1aC41ODdjMS4xMDggMCAxLjg4OC0uMjIyIDIuMzQtLjY2OC40NTEtLjQ0Ni42NzctMS4xNzcuNjc3LTIuMTk1VjMuNDk2YzAtMS4xNDQuMzQtMi4wMTMgMS4wMjEtMi42MDZDNS4zMDUuMjk3IDYuMjMgMCA3LjM5OCAwaDIuMzg1djEuOTg3aC0uOTg1Yy0uMzYxIDAtLjY4OC4wMjctLjk4LjA4MmExLjcxOSAxLjcxOSAwIDAgMC0uNzM2LjMwN2MtLjIwNS4xNTYtLjM1OC4zODQtLjQ2LjY4Mi0uMTAzLjI5OC0uMTU0LjY4Mi0uMTU0IDEuMTUxVjUuMjNjMCAuODY3LS4yNDkgMS41ODYtLjc0NSAyLjE1NS0uNDk3LjU2OS0xLjE1OCAxLjAwNC0xLjk4MyAxLjMwNXYuMjE3Yy44MjUuMyAxLjQ4Ni43MzYgMS45ODMgMS4zMDUuNDk2LjU3Ljc0NSAxLjI4Ny43NDUgMi4xNTR2MS4wMjFjMCAuNDcuMDUxLjg1NC4xNTMgMS4xNTIuMTAzLjI5OC4yNTYuNTI1LjQ2MS42ODIuMTkzLjE1Ny40MzcuMjYuNzMyLjMxMi4yOTUuMDUuNjIzLjA3Ni45ODQuMDc2aC45ODVabTE0LjMxNC03LjcwNmgtLjU4OGMtMS4xMDggMC0xLjg4OC4yMjMtMi4zNC42NjktLjQ1LjQ0NS0uNjc3IDEuMTc3LS42NzcgMi4xOTVWMTQuMWMwIDEuMTQ0LS4zNCAyLjAxMy0xLjAyIDIuNjA2LS42OC41OTMtMS42MDUuODktMi43NzQuODloLTIuMzg0di0xLjk4OGguOTg0Yy4zNjIgMCAuNjg4LS4wMjcuOTgtLjA4LjI5Mi0uMDU1LjUzOC0uMTU3LjczNy0uMzA4LjIwNC0uMTU3LjM1OC0uMzg0LjQ2LS42ODIuMTAzLS4yOTguMTU0LS42ODIuMTU0LTEuMTUydi0xLjAyYzAtLjg2OC4yNDgtMS41ODYuNzQ1LTIuMTU1LjQ5Ny0uNTcgMS4xNTgtMS4wMDQgMS45ODMtMS4zMDV2LS4yMTdjLS44MjUtLjMwMS0xLjQ4Ni0uNzM2LTEuOTgzLTEuMzA1LS40OTctLjU3LS43NDUtMS4yODgtLjc0NS0yLjE1NXYtMS4wMmMwLS40Ny0uMDUxLS44NTQtLjE1NC0xLjE1Mi0uMTAyLS4yOTgtLjI1Ni0uNTI2LS40Ni0uNjgyYTEuNzE5IDEuNzE5IDAgMCAwLS43MzctLjMwNyA1LjM5NSA1LjM5NSAwIDAgMC0uOTgtLjA4MmgtLjk4NFYwaDIuMzg0YzEuMTY5IDAgMi4wOTMuMjk3IDIuNzc0Ljg5LjY4LjU5MyAxLjAyIDEuNDYyIDEuMDIgMi42MDZ2MS4zNDZjMCAxLjAxOC4yMjYgMS43NS42NzggMi4xOTUuNDUxLjQ0NiAxLjIzMS42NjggMi4zNC42NjhoLjU4N3oiIGZpbGw9IiNmZmYiLz48L3N2Zz4=)](https://thanks.dev/u/gh/soywod)
[![PayPal](https://img.shields.io/badge/-PayPal-0079c1?logo=PayPal&logoColor=ffffff)](https://www.paypal.com/paypalme/soywod)
