//! # MKCOL
//!
//! Generic extended `MKCOL` coroutine (RFC 4918 §9.3, RFC 5689 §3).
//!
//! Creates a collection at `path` whose `<resourcetype>` is `<collection/>`
//! plus `resource_types`, setting each `(property, value)` pair. The request
//! body is generated; the response is not surfaced.
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "client")]
//! # fn main() {
//! use io_free::run::Run;
//! use io_webdav::{
//!     client::WebdavSession,
//!     rfc4918::{DISPLAYNAME, WebdavPropValue, mkcol::webdav_mkcol},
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
//! let set = [(DISPLAYNAME, WebdavPropValue::Text("Notes"))];
//! let mkcol = app.run(|io| {
//!     session.run(io, async |http, base, auth, ua| {
//!         webdav_mkcol(http, base, auth, ua, "/dav/notes/", &[], &set).await
//!     })
//! });
//! mkcol.unwrap();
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
    WebdavPropValue, WebdavProperty, mkcol_body,
    request::WebdavRequest,
    send::{WebdavSendError, webdav_send},
};

/// Runs an extended `MKCOL` creating a collection at `path` with the given
/// extra `resource_types` and property values.
pub async fn webdav_mkcol<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    path: &str,
    resource_types: &[WebdavProperty],
    set: &[(WebdavProperty, WebdavPropValue<'_>)],
) -> Result<(), WebdavSendError> {
    let body: Vec<u8> = mkcol_body(resource_types, set);
    let request = WebdavRequest::mkcol(base_url, http_auth, user_agent, path)
        .content_type_xml()
        .body(body);

    webdav_send(io, request).await?;
    Ok(())
}
