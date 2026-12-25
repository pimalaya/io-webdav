//! # Fastmail live suite
//!
//! End-to-end CalDAV + CardDAV tests against Fastmail.
//!
//! Fastmail exposes both protocols over HTTPS behind HTTP Basic auth; generate
//! an app password (with the calendars + contacts scopes) and run with:
//!
//! ```sh
//! FASTMAIL_EMAIL=test@fastmail.com \
//! FASTMAIL_APP_PASSWORD=xxx \
//! cargo test --features pim --test fastmail -- --ignored
//! ```

mod common;

use std::env;

#[cfg(feature = "pim")]
use io_webdav::pim::WebdavPimAuth;

#[cfg(feature = "pim")]
use crate::common::pim::{self, PIM_CHECKS, PimChecks};
use crate::common::{basic_auth, live};

/// Full CalDAV calendar/event CRUD against Fastmail.
#[test]
#[ignore = "requires FASTMAIL_{EMAIL,APP_PASSWORD} env vars and --ignored"]
fn caldav() {
    let email = env::var("FASTMAIL_EMAIL").expect("FASTMAIL_EMAIL not set");
    let password = env::var("FASTMAIL_APP_PASSWORD").expect("FASTMAIL_APP_PASSWORD not set");

    live::caldav(
        "https://caldav.fastmail.com/dav/",
        Some(basic_auth(&email, &password)),
    );
}

/// An item moved between two calendars: Fastmail keeps one UID per account,
/// so only a `MOVE` gets it there.
#[test]
#[ignore = "requires FASTMAIL_{EMAIL,APP_PASSWORD} env vars and --ignored"]
fn caldav_move() {
    let email = env::var("FASTMAIL_EMAIL").expect("FASTMAIL_EMAIL not set");
    let password = env::var("FASTMAIL_APP_PASSWORD").expect("FASTMAIL_APP_PASSWORD not set");
    live::caldav_move(
        "https://caldav.fastmail.com/dav/",
        Some(basic_auth(&email, &password)),
    );
}

/// Full CardDAV addressbook/card CRUD against Fastmail.
#[test]
#[ignore = "requires FASTMAIL_{EMAIL,APP_PASSWORD} env vars and --ignored"]
fn carddav() {
    let email = env::var("FASTMAIL_EMAIL").expect("FASTMAIL_EMAIL not set");
    let password = env::var("FASTMAIL_APP_PASSWORD").expect("FASTMAIL_APP_PASSWORD not set");

    live::carddav(
        "https://carddav.fastmail.com/dav/",
        Some(basic_auth(&email, &password)),
    );
}

/// Every capability of the CardDAV binding of io-pim.
#[cfg(feature = "pim")]
#[test]
#[ignore = "requires FASTMAIL_{EMAIL,APP_PASSWORD} env vars and --ignored"]
fn pim_carddav() {
    let email = env::var("FASTMAIL_EMAIL").expect("FASTMAIL_EMAIL not set");
    let password = env::var("FASTMAIL_APP_PASSWORD").expect("FASTMAIL_APP_PASSWORD not set");
    let auth = WebdavPimAuth::Basic { username: email };
    let server = "https://carddav.fastmail.com/dav/";
    pim::carddav(server, auth, &password, None, PIM_CHECKS);
}

/// Every capability of the CalDAV binding of io-pim, a calendar of Fastmail
/// holding `VEVENT` alone.
#[cfg(feature = "pim")]
#[test]
#[ignore = "requires FASTMAIL_{EMAIL,APP_PASSWORD} env vars and --ignored"]
fn pim_caldav() {
    let email = env::var("FASTMAIL_EMAIL").expect("FASTMAIL_EMAIL not set");
    let password = env::var("FASTMAIL_APP_PASSWORD").expect("FASTMAIL_APP_PASSWORD not set");
    let auth = WebdavPimAuth::Basic { username: email };
    let server = "https://caldav.fastmail.com/dav/";
    let checks = PimChecks {
        todo: false,
        ..PIM_CHECKS
    };
    pim::caldav::caldav(server, auth, &password, None, checks);
}
