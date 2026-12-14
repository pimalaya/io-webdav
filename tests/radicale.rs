//! # Radicale live suite
//!
//! End-to-end CalDAV + CardDAV tests against a local Radicale server.
//!
//! Start a local Radicale instance and run with:
//!
//! ```sh
//! ./tests/radicale.sh
//! cargo test --test radicale -- --ignored
//! ```
//!
//! `RADICALE_URL` points the tests at another instance.
//!
//! The bootstrap script runs Radicale in a container with a single htpasswd
//! user (`test` / `test`) over plain HTTP on host port 5232.

mod common;

use std::{
    env,
    sync::{Mutex, MutexGuard},
};

use crate::common::{basic_auth, live};

const BASE_URL: &str = "http://localhost:5232/";

/// The server under test: [`BASE_URL`] unless `RADICALE_URL` names another.
fn base_url() -> String {
    env::var("RADICALE_URL").unwrap_or_else(|_| BASE_URL.to_owned())
}

/// Runs one test at a time: Radicale answers 500 to a listing of the home
/// while another request deletes one of its collections.
fn alone() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Full CalDAV calendar/event CRUD against Radicale.
#[test]
#[ignore = "requires a running Radicale instance on localhost:5232 and --ignored"]
fn caldav() {
    let _alone = alone();
    live::caldav(&base_url(), Some(basic_auth("test", "test")));
}

/// An item moved between two calendars, on a client reopening its connection.
#[test]
#[ignore = "requires a running Radicale instance on localhost:5232 and --ignored"]
fn caldav_move() {
    let _alone = alone();
    live::caldav_move(&base_url(), Some(basic_auth("test", "test")));
}

/// Full CardDAV addressbook/card CRUD against Radicale.
#[test]
#[ignore = "requires a running Radicale instance on localhost:5232 and --ignored"]
fn carddav() {
    let _alone = alone();
    live::carddav(&base_url(), Some(basic_auth("test", "test")));
}
