---
cairn: log
change: the-rest-of-the-family-follows
landed: 2026-12-14
---

# The rest of the family follows

io-webdav follows io-free's change the-core-knows-no-request (rulings of 2026-12-13), as io-jmap, io-msgraph and io-gmail did on 2026-12-13: io-free keeps the coroutine machinery and defines no request, the network requests moving to io-net and the std hosts out of io-free-hosts into one crate per domain. io-free's change the-rest-of-the-family-follows moves the libraries the applications still in production need. Nothing io-webdav does changes; the paths it names moved.

`WebdavRun` and `WebdavRunAsync` are bound by `io_net::NetIo` instead of `io_free::net::NetIo`, `WebdavSession::profile` is an `io_net::connect::NetProfile`, and the network errors reaching a caller through io-http's `HttpSendError` are `io_net::NetError`. The `client` feature pulls io-net beside io-free, pinned by git in `[patch.crates-io]` as io-free is. The dev-dependency on io-free-hosts (`std`, `env`, `time`, `rustls-ring`) is replaced by io-net-std (`rustls-ring`), io-env-std and io-time-std, pinned the same way with io-env and io-time, which they and io-oauth take. deny.toml allows the pimalaya organisation's git sources, as the other family crates do, in place of a list that missed io-socks.

The doctests of src/lib.rs, src/client.rs and the 39 coroutine modules, examples/list_calendars.rs and the live flows (tests/common/live.rs) name `net: io_net_std;` and `env: io_env_std;` and take `NetView` from `io_net_std::view`; the Google suite's token catalogue (tests/google.rs) names `time: io_time_std;` too. The wire net module (tests/common/net.rs) takes `Handle` from `io_free::buffer`, the network requests and `NetSlot` from `io_net`, and answers reads through `io_net::NetAnswer::filled`. The pump now forgets a stream's buffer as it hands its close out, so the module no longer removes it by hand. tests/client.rs takes `NetError`, `NetEndpoint` and `NetProfile` from io-net.

Tests: unchanged, 320 passed with the defaults and 352 with all features (13 live tests ignored in both), 35 with none, 46 with `server` alone. The fuzz target takes the `server` feature alone and pulls no io-free.

Capabilities moved: client, packaging (paths only).
