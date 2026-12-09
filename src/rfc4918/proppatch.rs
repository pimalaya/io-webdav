//! # PROPPATCH
//!
//! Generic `PROPPATCH` coroutine (RFC 4918 §9.2).
//!
//! Sets each `(property, value)` pair against `path` and removes each property
//! listed for removal; the request body is generated from the two lists. The
//! multistatus body comes back parsed, beside the names of the properties the
//! request carried.
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "client")]
//! # fn main() {
//! use io_free::run::Run;
//! use io_webdav::{
//!     client::WebdavSession,
//!     rfc4918::{DISPLAYNAME, WebdavPropValue, proppatch::webdav_proppatch},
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
//! let set = [(DISPLAYNAME, WebdavPropValue::Text("Work"))];
//! let path = "/dav/calendars/work/";
//! let coroutine = app.run(|io| {
//!     session.run(io, async |http, base, auth, ua| {
//!         webdav_proppatch(http, base, auth, ua, path, &set, &[]).await
//!     })
//! });
//! let ok = coroutine.unwrap();
//!
//! println!("{:?}", ok.multistatus);
//! # }
//! # #[cfg(not(feature = "client"))]
//! # fn main() {}
//! ```

use alloc::vec::Vec;

use io_free::{io::Io, vocab::Yields};
use io_http::coroutine::HttpSend;
use log::trace;
use secrecy::SecretString;
use url::Url;

use crate::rfc4918::{
    WebdavMultistatus, WebdavPropValue, WebdavProperty, body_text, parse_multistatus,
    proppatch_body,
    request::WebdavRequest,
    send::{WebdavSendError, webdav_send},
};

/// Outcome of a successful [`webdav_proppatch`].
#[derive(Clone, Debug, Default)]
pub struct WebdavProppatchOk {
    /// The parsed multistatus.
    pub multistatus: WebdavMultistatus,
    /// Local names of the properties the request asked to set or remove.
    ///
    /// RFC 4918 §9.2.1 wants a propstat for each of them, so a name missing
    /// from the response is a property the server said nothing about, having
    /// changed nothing.
    pub requested: Vec<&'static str>,
}

/// Runs a `PROPPATCH` setting each `(property, value)` pair against `path`
/// and removing each property in `remove`.
pub async fn webdav_proppatch<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    path: &str,
    set: &[(WebdavProperty, WebdavPropValue<'_>)],
    remove: &[WebdavProperty],
) -> Result<WebdavProppatchOk, WebdavSendError> {
    let requested = set
        .iter()
        .map(|(prop, _)| prop.local)
        .chain(remove.iter().map(|prop| prop.local))
        .collect();

    let request = WebdavRequest::proppatch(base_url, http_auth, user_agent, path)
        .content_type_xml()
        .body(proppatch_body(set, remove));

    let ok = webdav_send(io, request).await?;
    let xml = body_text(&ok.body);
    trace!("response body: {xml}");
    let multistatus = parse_multistatus(&xml)?;

    Ok(WebdavProppatchOk {
        multistatus,
        requested,
    })
}
