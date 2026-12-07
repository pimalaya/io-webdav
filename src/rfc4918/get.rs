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
//! # #[cfg(feature = "std")]
//! # fn main() {
//! use io_webdav::{
//!     client::{IO, WebdavClient, std::WebdavClientStd},
//!     rfc4918::get::webdav_get,
//! };
//! use url::Url;
//!
//! let base_url: Url = "https://dav.example.org/".parse().unwrap();
//! let opts = Default::default();
//! let mut client = WebdavClientStd::new(base_url.clone(), None, opts);
//!
//! let path = "/dav/calendars/personal/event-1.ics";
//! let coroutine = webdav_get(
//!     IO, &base_url, None, "io-webdav", path,
//! );
//! let ok = client.run(coroutine).unwrap();
//!
//! println!("{} bytes", ok.body.len());
//! # }
//! # #[cfg(not(feature = "std"))]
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
