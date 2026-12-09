//! # DELETE
//!
//! Generic `DELETE` coroutine (RFC 4918 §9.6).
//!
//! Sends a `DELETE` against `path`. Servers may return 204 No Content (empty
//! body) or a multistatus when the deletion partially failed; a multistatus
//! naming a member the server failed on fails the coroutine.
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "client")]
//! # fn main() {
//! use io_free::run::Run;
//! use io_webdav::{
//!     client::WebdavSession,
//!     rfc4918::delete::webdav_delete,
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
//! let delete = app.run(|io| {
//!     session.run(io, async |http, base, auth, ua| {
//!         webdav_delete(http, base, auth, ua, path, Some("etag-1")).await
//!     })
//! });
//! delete.unwrap();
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

/// Runs a `DELETE` against `path`, failing on a 207 that names the members
/// the server could not delete (RFC 4918 §9.6.1). `if_match` carries the
/// optional `If-Match` ETag (RFC 9110 §13.1.1).
pub async fn webdav_delete<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    path: &str,
    if_match: Option<&str>,
) -> Result<WebdavSendOk<Vec<u8>>, WebdavSendError> {
    let mut builder = WebdavRequest::delete(base_url, http_auth, user_agent, path);

    if let Some(etag) = if_match {
        builder = builder.if_match(etag);
    }

    let ok = webdav_send(io, builder.body(Vec::new())).await?;
    check_members(ok)
}
