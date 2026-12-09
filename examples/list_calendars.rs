//! # List calendars
//!
//! List the calendars of a CalDAV account with the commands of `WebdavRun`,
//! on an `app!` catalogue over io-free-hosts' std modules.
//!
//! The crate picks no TLS provider: this example takes io-free-hosts'
//! `rustls-ring` through the dev-dependencies, so the session opens
//! `https://` URLs end-to-end.
//!
//! # Usage
//!
//! ```sh
//! WEBDAV_URL=https://dav.example.org/ \
//!   WEBDAV_USERNAME=alice \
//!   WEBDAV_PASSWORD=secret \
//!   cargo run --example list_calendars
//! ```

use std::{env, sync::Arc};

use io_free_hosts::net::view::NetView;
use io_http::rfc7617::basic::HttpAuthBasic;
use io_webdav::client::{WebdavRun, WebdavSession};
use secrecy::SecretString;
use url::Url;

io_free::app! {
    net: io_free_hosts::net::std;
    env: io_free_hosts::env::std;
}

/// The application's configuration: the net view alone, shared with the
/// net module.
struct Config(Arc<NetView>);

impl AsRef<Arc<NetView>> for Config {
    fn as_ref(&self) -> &Arc<NetView> {
        &self.0
    }
}

fn main() {
    env_logger::init();

    let url: Url = env::var("WEBDAV_URL")
        .expect("WEBDAV_URL env var")
        .parse()
        .expect("valid WEBDAV_URL");

    let username = env::var("WEBDAV_USERNAME").expect("WEBDAV_USERNAME env var");
    let password = env::var("WEBDAV_PASSWORD").expect("WEBDAV_PASSWORD env var");
    let password = SecretString::from(password);
    let basic = HttpAuthBasic::new(username, password).expect("no colon in WEBDAV_USERNAME");
    let auth = SecretString::from(basic.to_authorization());

    let config = Config(Arc::new(NetView::default()));
    let mut app = App::new(&config);
    let mut session = WebdavSession::new(url, Some(auth));

    app.caldav_calendar_home_set(&mut session).unwrap();

    for calendar in app.caldav_calendar_list(&mut session).unwrap() {
        println!("{}: {:?}", calendar.id, calendar.display_name);
    }
}
