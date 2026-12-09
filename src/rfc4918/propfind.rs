//! # PROPFIND
//!
//! Generic `PROPFIND` coroutine (RFC 4918 §9.1).
//!
//! Requests `props` against `path` at the given `Depth`; the request body is
//! generated from the selector and the response is parsed into `M`: a
//! [`WebdavMultistatus`], or a [`WebdavMultistatusOf`] reading the properties
//! into a serde type.
//!
//! [`WebdavMultistatus`]: crate::rfc4918::WebdavMultistatus
//! [`WebdavMultistatusOf`]: crate::rfc4918::typed::WebdavMultistatusOf
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "client")]
//! # fn main() {
//! use io_free::run::Run;
//! use io_webdav::{
//!     client::WebdavSession,
//!     rfc4918::{
//!         DISPLAYNAME, RESOURCETYPE, propfind::webdav_propfind,
//!         typed::WebdavMultistatusOf,
//!     },
//! };
//! use serde::Deserialize;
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
//! #[derive(Debug, Default, Deserialize)]
//! struct Props {
//!     displayname: Option<String>,
//! }
//!
//! let base_url = "https://dav.example.org/".parse().unwrap();
//! let mut session = WebdavSession::new(base_url, None);
//!
//! let props = [RESOURCETYPE, DISPLAYNAME];
//! let propfind = app.run(|io| {
//!     session.run(io, async |http, base, auth, ua| {
//!         webdav_propfind::<WebdavMultistatusOf<Props>, _>(
//!             http, base, auth, ua,
//!             "/dav/", 1, &props,
//!         )
//!         .await
//!     })
//! });
//! let multistatus = propfind.unwrap();
//!
//! for response in &multistatus.responses {
//!     println!("{}: {:?}", response.href, response.props.displayname);
//! }
//! # }
//! # #[cfg(not(feature = "client"))]
//! # fn main() {}
//! ```

use io_free::{io::Io, vocab::Yields};
use io_http::coroutine::HttpSend;
use log::trace;
use secrecy::SecretString;
use url::Url;

use crate::rfc4918::{
    WebdavMultistatusParse, WebdavProperty, body_text, propfind_body,
    request::WebdavRequest,
    send::{WebdavSendError, webdav_send},
};

/// Runs a `PROPFIND` requesting `props` against `path` (relative to
/// `base_url`) with the given `depth`, and parses the multistatus body into
/// `M`: a [`WebdavMultistatus`](crate::rfc4918::WebdavMultistatus) or a typed
/// multistatus.
pub async fn webdav_propfind<M: WebdavMultistatusParse, V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    path: &str,
    depth: u8,
    props: &[WebdavProperty],
) -> Result<M, WebdavSendError> {
    let request = WebdavRequest::propfind(base_url, http_auth, user_agent, path)
        .depth(depth)
        .content_type_xml()
        .body(propfind_body(props));

    let ok = webdav_send(io, request).await?;
    let xml = body_text(&ok.body);
    trace!("received multistatus body {xml}");
    Ok(M::parse(&xml)?)
}
