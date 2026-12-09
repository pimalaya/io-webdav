//! # COPY
//!
//! Generic `COPY` coroutine (RFC 4918 §9.8).
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "client")]
//! # fn main() {
//! use io_free::run::Run;
//! use io_webdav::{
//!     client::WebdavSession,
//!     rfc4918::copy::webdav_copy,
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
//! let (from, to) = ("/dav/a.ics", "https://dav.example.org/dav/b.ics");
//! let coroutine = app.run(|io| {
//!     session.run(io, async |http, base, auth, ua| {
//!         webdav_copy(http, base, auth, ua, from, to, false, 0).await
//!     })
//! });
//! coroutine.unwrap();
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
    send::{WebdavSendError, WebdavSendOk, check_members, webdav_send},
};

/// Runs a `COPY` of `path` to `destination`, failing on a 207 that names the
/// members the server could not copy (RFC 4918 §9.8.5). `depth` is the
/// `Depth` header (`0` for a resource or a bare collection, `1` with its
/// members).
#[allow(clippy::too_many_arguments)]
pub async fn webdav_copy<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    path: &str,
    destination: &str,
    overwrite: bool,
    depth: u8,
) -> Result<WebdavSendOk<Vec<u8>>, WebdavSendError> {
    let request = WebdavRequest::copy(base_url, http_auth, user_agent, path)
        .destination(destination)
        .overwrite(overwrite)
        .depth(depth)
        .body(Vec::new());

    let ok = webdav_send(io, request).await?;
    check_members(ok)
}
