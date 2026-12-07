//! # MOVE
//!
//! Generic `MOVE` coroutine (RFC 4918 §9.9).
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "std")]
//! # fn main() {
//! use io_webdav::{
//!     client::{IO, WebdavClient, std::WebdavClientStd},
//!     rfc4918::r#move::webdav_move,
//! };
//! use url::Url;
//!
//! let base_url: Url = "https://dav.example.org/".parse().unwrap();
//! let opts = Default::default();
//! let mut client = WebdavClientStd::new(base_url.clone(), None, opts);
//!
//! let (from, to) = ("/dav/a.ics", "https://dav.example.org/dav/b.ics");
//! let coroutine = webdav_move(
//!     IO, &base_url, None, "io-webdav", from, to, false,
//! );
//! client.run(coroutine).unwrap();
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
    send::{WebdavSendError, WebdavSendOk, check_members, webdav_send},
};

/// Runs a `MOVE` of `path` to `destination`, failing on a 207 that names the
/// members the server could not move (RFC 4918 §9.9.4).
pub async fn webdav_move<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    path: &str,
    destination: &str,
    overwrite: bool,
) -> Result<WebdavSendOk<Vec<u8>>, WebdavSendError> {
    let request = WebdavRequest::r#move(base_url, http_auth, user_agent, path)
        .destination(destination)
        .overwrite(overwrite)
        .body(Vec::new());

    let ok = webdav_send(io, request).await?;
    check_members(ok)
}
