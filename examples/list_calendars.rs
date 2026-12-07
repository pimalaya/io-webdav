//! # List calendars
//!
//! List the calendars of a CalDAV account via the std-blocking
//! [`WebdavClientStd`].
//!
//! The crate picks no TLS provider: this example takes pimalaya-stream's
//! `rustls-ring` through the dev-dependencies, so the client opens `https://`
//! URLs end-to-end.
//!
//! # Usage
//!
//! ```sh
//! WEBDAV_URL=https://dav.example.org/ \
//!   WEBDAV_USERNAME=alice \
//!   WEBDAV_PASSWORD=secret \
//!   cargo run --example list_calendars
//! ```

use std::env;

use io_http::rfc7617::basic::HttpAuthBasic;
use io_webdav::client::{WebdavClient, std::WebdavClientStd};
use secrecy::SecretString;
use url::Url;

fn main() {
    env_logger::init();

    let url: Url = env::var("WEBDAV_URL")
        .expect("WEBDAV_URL env var")
        .parse()
        .expect("valid WEBDAV_URL");

    let username = env::var("WEBDAV_USERNAME").expect("WEBDAV_USERNAME env var");
    let password = env::var("WEBDAV_PASSWORD").expect("WEBDAV_PASSWORD env var");
    let auth = HttpAuthBasic::new(username, password).to_authorization();

    let mut client = WebdavClientStd::new(url, Some(SecretString::from(auth)), Default::default());
    client.calendar_home_set().unwrap();

    for calendar in client.calendar_list().unwrap() {
        println!("{}: {:?}", calendar.id, calendar.display_name);
    }
}
