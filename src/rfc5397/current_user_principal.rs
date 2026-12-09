//! # Current user principal
//!
//! `current-user-principal` discovery (RFC 5397).
//!
//! Runs a `PROPFIND` for `<DAV:current-user-principal>` against the base URL
//! and returns the discovered principal URL, resolved against the URL the
//! request ended at.
//!
//! That URL must point at a DAV resource, the server root or the DAV context
//! path such as `/dav/`. A server redirecting to its actual DAV root fails the
//! coroutine with [`UnexpectedRedirect`], naming the target, unless its host
//! decides to follow ([`webdav_follow_redirects`]): the principal then
//! resolves against the target, whatever its origin, and
//! [`WebdavFollowRedirectsOk::url`] tells where the discovery ended.
//!
//! [`UnexpectedRedirect`]: crate::rfc4918::follow_redirects::WebdavFollowRedirectsError::UnexpectedRedirect
//! [`webdav_follow_redirects`]: crate::rfc4918::follow_redirects::webdav_follow_redirects
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "client")]
//! # fn main() {
//! use io_free::run::Run;
//! use io_webdav::{
//!     client::WebdavSession,
//!     rfc5397::current_user_principal::webdav_current_user_principal,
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
//! let discovery = app.run(|io| {
//!     session.run(io, async |http, base, auth, ua| {
//!         webdav_current_user_principal(http, base, auth, ua).await
//!     })
//! });
//! let principal = discovery.unwrap().body;
//!
//! println!("{principal:?}");
//! # }
//! # #[cfg(not(feature = "client"))]
//! # fn main() {}
//! ```

use alloc::string::String;

use io_free::{io::Io, vocab::Yields};
use io_http::coroutine::{HttpRedirectDecide, HttpSend};
use secrecy::SecretString;
use url::Url;

use crate::rfc4918::{
    DAV, WebdavProperty,
    follow_redirects::{
        WebdavFollowRedirectsError, WebdavFollowRedirectsOk, webdav_follow_redirects,
    },
    parse_multistatus, propfind_body,
    request::WebdavRequest,
    resolve_href,
};

/// `DAV:current-user-principal` property (RFC 5397 §3).
pub const CURRENT_USER_PRINCIPAL: WebdavProperty = WebdavProperty {
    ns: DAV,
    local: "current-user-principal",
};

/// Discovers the current user principal URL from `base_url`'s own path.
///
/// The body of the output is the principal, resolved against the URL the
/// request ended at, or [`None`] when the server returned an empty
/// multistatus.
pub async fn webdav_current_user_principal<V>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
) -> Result<WebdavFollowRedirectsOk<Option<Url>>, WebdavFollowRedirectsError>
where
    V: Yields<HttpSend> + Yields<HttpRedirectDecide>,
{
    let request = WebdavRequest::propfind(base_url, http_auth, user_agent, "")
        .depth(0)
        .content_type_xml()
        .body(propfind_body(&[CURRENT_USER_PRINCIPAL]));

    let ok = webdav_follow_redirects(io, request).await?;
    let xml = String::from_utf8_lossy(&ok.body);
    let multistatus = parse_multistatus(&xml)?;

    let body = multistatus
        .responses
        .iter()
        .find_map(|entry| entry.text(CURRENT_USER_PRINCIPAL))
        .and_then(|href| resolve_href(&ok.url, href));

    Ok(WebdavFollowRedirectsOk {
        url: ok.url,
        response: ok.response,
        body,
    })
}
