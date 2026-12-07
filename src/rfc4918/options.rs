//! # OPTIONS
//!
//! Generic `OPTIONS` coroutine (RFC 4918 §9.1, §15).
//!
//! Sends an `OPTIONS` against `path` and returns the raw response so the caller
//! can inspect the `DAV` and `Allow` headers.
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "std")]
//! # fn main() {
//! use io_webdav::{
//!     client::{IO, WebdavClient, std::WebdavClientStd},
//!     rfc4918::options::webdav_options,
//! };
//! use url::Url;
//!
//! let base_url: Url = "https://dav.example.org/".parse().unwrap();
//! let opts = Default::default();
//! let mut client = WebdavClientStd::new(base_url.clone(), None, opts);
//!
//! let coroutine = webdav_options(
//!     IO, &base_url, None, "io-webdav", "/dav/",
//! );
//! let ok = client.run(coroutine).unwrap();
//!
//! println!("DAV: {:?}", ok.response.header("dav"));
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

/// Runs an `OPTIONS` against `path`, relative to `base_url`.
pub async fn webdav_options<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    path: &str,
) -> Result<WebdavSendOk<Vec<u8>>, WebdavSendError> {
    let request = WebdavRequest::options(base_url, http_auth, user_agent, path).body(Vec::new());
    webdav_send(io, request).await
}
