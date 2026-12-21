//! # Stalwart live suite
//!
//! End-to-end CalDAV + CardDAV tests against a local Stalwart server.
//!
//! Start a local Stalwart instance and run with:
//!
//! ```sh
//! ./tests/stalwart.sh
//! cargo test --features pim --test stalwart -- --ignored
//! ```
//!
//! `STALWART_URL` points the tests at another instance, by its origin.
//!
//! The bootstrap script provisions one domain (`pimalaya.org`) and one user
//! (`test@pimalaya.org`) with a strong password (Stalwart enforces a
//! zxcvbn-style strength check). Stalwart serves CalDAV / CardDAV on the same
//! HTTP listener as JMAP, bound to host port 8080. It routes DAV by resource
//! type under `/dav/` (`/dav/cal/`, `/dav/card/`), so the bare `/dav/` root is
//! not a resource: discovery targets the per-type root, which resolves the
//! shared principal.

mod common;

use std::env;

#[cfg(feature = "pim")]
use io_webdav::pim::WebdavPimAuth;

#[cfg(feature = "pim")]
use crate::common::pim::{self, PIM_CHECKS, PimChecks};
use crate::common::{basic_auth, live};

const ORIGIN: &str = "http://localhost:8080";

/// The server under test: [`ORIGIN`] unless `STALWART_URL` names another.
fn origin() -> String {
    env::var("STALWART_URL").unwrap_or_else(|_| ORIGIN.to_owned())
}

/// The root of CalDAV.
fn caldav_url() -> String {
    format!("{}/dav/cal/", origin())
}

/// The root of CardDAV.
fn carddav_url() -> String {
    format!("{}/dav/card/", origin())
}

/// Full CalDAV calendar/event CRUD against Stalwart.
#[test]
#[ignore = "requires a running Stalwart instance on localhost:8080 and --ignored"]
fn caldav() {
    live::caldav(
        &caldav_url(),
        Some(basic_auth("test@pimalaya.org", "P!malaya-test-2026")),
    );
}

/// An item moved between two calendars of the same account.
#[test]
#[ignore = "requires a running Stalwart instance on localhost:8080 and --ignored"]
fn caldav_move() {
    live::caldav_move(
        &caldav_url(),
        Some(basic_auth("test@pimalaya.org", "P!malaya-test-2026")),
    );
}

/// Full CardDAV addressbook/card CRUD against Stalwart.
#[test]
#[ignore = "requires a running Stalwart instance on localhost:8080 and --ignored"]
fn carddav() {
    live::carddav(
        &carddav_url(),
        Some(basic_auth("test@pimalaya.org", "P!malaya-test-2026")),
    );
}

/// Every capability of the CardDAV binding of io-pim.
///
/// Stalwart answers the cards of an address book it does not hold with a 207
/// whose one entry is the collection itself, 404, which reads as no card.
#[cfg(feature = "pim")]
#[test]
#[ignore = "requires a running Stalwart instance on localhost:8080 and --ignored"]
fn pim_carddav() {
    let server = carddav_url();
    let username = "test@pimalaya.org";
    let auth = WebdavPimAuth::Basic {
        username: username.into(),
    };
    let checks = PimChecks {
        missing: false,
        ..PIM_CHECKS
    };
    pim::carddav(&server, auth, "P!malaya-test-2026", None, checks);
    pim::carddav_refused(&server, username);
}

/// Every capability of the CalDAV binding of io-pim.
#[cfg(feature = "pim")]
#[test]
#[ignore = "requires a running Stalwart instance on localhost:8080 and --ignored"]
fn pim_caldav() {
    let server = caldav_url();
    let username = "test@pimalaya.org";
    let auth = WebdavPimAuth::Basic {
        username: username.into(),
    };
    pim::caldav::caldav(&server, auth, "P!malaya-test-2026", None, PIM_CHECKS);
    pim::caldav::caldav_refused(&server, username);
}
