//! # GET
//!
//! Generic `GET` coroutine (RFC 9110 §9.3.1).
//!
//! Sends a `GET` against `path` and returns the response body as raw bytes.
//! iCalendar and vCard parsing happens upstream, in ical and vcard.
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "client")]
//! # fn main() {
//! use io_free::run::Run;
//! use io_webdav::{
//!     client::WebdavSession,
//!     rfc4918::get::webdav_get,
//! };
//! # io_free::app! {
//! #     net: io_free_hosts::net::std;
//! #     env: io_free_hosts::env::std;
//! # }
//! # struct Config(std::sync::Arc<io_free_hosts::net::view::NetView>);
//! # impl AsRef<std::sync::Arc<io_free_hosts::net::view::NetView>> for Config {
//! #     fn as_ref(&self) -> &std::sync::Arc<io_free_hosts::net::view::NetView> {
//! #         &self.0
//! #     }
//! # }
//! # let config = Config(std::sync::Arc::new(Default::default()));
//! # let mut app = App::new(&config);
//!
//! let base_url = "https://dav.example.org/".parse().unwrap();
//! let mut session = WebdavSession::new(base_url, None);
//!
//! let path = "/dav/calendars/personal/event-1.ics";
//! let coroutine = app.run(|io| {
//!     session.run(io, async |http, base, auth, ua| {
//!         webdav_get(http, base, auth, ua, path).await
//!     })
//! });
//! let ok = coroutine.unwrap();
//!
//! println!("{} bytes", ok.body.len());
//! # }
//! # #[cfg(not(feature = "client"))]
//! # fn main() {}
//! ```

use alloc::vec::Vec;

use io_free::{io::Io, vocab::Yields};
use io_http::coroutine::HttpSend;
use secrecy::SecretString;
use url::Url;

use crate::rfc4918::{
    request::WebdavRequest,
    send::{WebdavSendError, WebdavSendOk, webdav_send},
};

/// Runs a `GET` against `path`, relative to `base_url`.
pub async fn webdav_get<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    path: &str,
) -> Result<WebdavSendOk<Vec<u8>>, WebdavSendError> {
    let request = WebdavRequest::get(base_url, http_auth, user_agent, path).body(Vec::new());
    webdav_send(io, request).await
}
