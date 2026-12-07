//! # Addressbook home-set
//!
//! `addressbook-home-set` discovery (RFC 6352 §7.1.1).
//!
//! Runs a PROPFIND against the principal URL and returns the discovered
//! addressbook-home-set URL, resolved against the URL the request ended at
//! ([`WebdavFollowRedirectsOk::url`]). A redirect fails the coroutine with
//! [`UnexpectedRedirect`], naming the target, unless its host decides to
//! follow ([`webdav_follow_redirects`]).
//!
//! [`webdav_follow_redirects`]: crate::rfc4918::follow_redirects::webdav_follow_redirects
//! [`UnexpectedRedirect`]: crate::rfc4918::follow_redirects::WebdavFollowRedirectsError::UnexpectedRedirect
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "std")]
//! # fn main() {
//! use io_webdav::{
//!     client::{IO, WebdavClient, std::WebdavClientStd},
//!     rfc6352::addressbook::home_set::carddav_addressbook_home_set,
//! };
//! use url::Url;
//!
//! let base_url: Url = "https://dav.example.org/".parse().unwrap();
//! let opts = Default::default();
//! let mut client = WebdavClientStd::new(base_url.clone(), None, opts);
//!
//! let principal = "/dav/principals/alice/";
//! let home = carddav_addressbook_home_set(
//!     IO, &base_url, None, "io-webdav", principal,
//! );
//!
//! println!("{:?}", client.run(home).unwrap().body);
//! # }
//! # #[cfg(not(feature = "std"))]
//! # fn main() {}
//! ```

use io_free::{io::Io, vocab::Yields};
use io_http::coroutine::{HttpRedirectDecide, HttpSend};
use secrecy::SecretString;
use serde::Deserialize;
use url::Url;

use crate::{
    rfc4918::{
        WebdavHrefs, body_text,
        follow_redirects::{
            WebdavFollowRedirectsError, WebdavFollowRedirectsOk, webdav_follow_redirects,
        },
        propfind_body,
        request::WebdavRequest,
        resolve_href,
        typed::parse_multistatus_as,
    },
    rfc6352::addressbook::ADDRESSBOOK_HOME_SET,
};

/// Discovers the addressbook-home-set URL from `principal_path` (relative to
/// `base_url`). The body of the output is the first of several, resolved
/// against the URL the request ended at, or [`None`] when the server names
/// none.
pub async fn carddav_addressbook_home_set<V>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    principal_path: &str,
) -> Result<WebdavFollowRedirectsOk<Option<Url>>, WebdavFollowRedirectsError>
where
    V: Yields<HttpSend> + Yields<HttpRedirectDecide>,
{
    let request = WebdavRequest::propfind(base_url, http_auth, user_agent, principal_path)
        .depth(0)
        .content_type_xml()
        .body(propfind_body(&[ADDRESSBOOK_HOME_SET]));

    let ok = webdav_follow_redirects(io, request).await?;
    let xml = body_text(&ok.body);
    let multistatus = parse_multistatus_as::<HomeSetProps>(&xml)?;

    let body = multistatus
        .responses
        .into_iter()
        .filter_map(|response| response.props.addressbook_home_set)
        .flat_map(|home_set| home_set.0)
        .find(|href| !href.is_empty())
        .and_then(|href| resolve_href(&ok.url, &href));

    Ok(WebdavFollowRedirectsOk {
        url: ok.url,
        response: ok.response,
        body,
    })
}

/// The `addressbook-home-set` (RFC 6352 §7.1.1), as a typed multistatus reads
/// it.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct HomeSetProps {
    addressbook_home_set: Option<WebdavHrefs>,
}
