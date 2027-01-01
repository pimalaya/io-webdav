//! # Send
//!
//! The exchange every WebDAV coroutine runs: [`webdav_send`] asks io-http's
//! `HttpSend` once and returns the raw response body, which higher layers
//! either parse as a multistatus or keep as-is.
//!
//! A redirect, a 301, 302, 303, 307 or 308 whose `Location` resolves (io-http's
//! `HttpRedirect`), fails with [`WebdavSendError::UnexpectedRedirect`]: a
//! WebDAV request follows no redirect. The discovery coroutines run
//! [`webdav_follow_redirects`] instead, which asks the host to decide one.
//! Any other 3xx (a 300, a 304, a 305, a `Location` or not) is no redirect
//! and fails with [`WebdavSendError::HttpStatus`].
//!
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
//!     rfc4918::{request::WebdavRequest, send::webdav_send},
//! };
//! # use std::sync::Arc;
//! # use io_free::app;
//! # use io_net_std::view::NetView;
//! # app! {
//! #     net: io_net_std;
//! #     env: io_env_std;
//! # }
//! # struct Config(Arc<NetView>);
//! # impl AsRef<Arc<NetView>> for Config {
//! #     fn as_ref(&self) -> &Arc<NetView> {
//! #         &self.0
//! #     }
//! # }
//! # let config = Config(Arc::new(Default::default()));
//! # let mut app = App::new(&config);
//!
//! let base_url = "https://dav.example.org/".parse().unwrap();
//! let mut session = WebdavSession::new(base_url, None);
//!
//! let path = "/dav/file.txt";
//! let ok = app.run(|io| {
//!     session.run(io, async |http, base, auth, ua| {
//!         let request = WebdavRequest::get(base, auth, ua, path);
//!         webdav_send(http, request.body(Vec::new())).await
//!     })
//! });
//!
//! println!("{} bytes", ok.unwrap().body.len());
//! # }
//! # #[cfg(not(feature = "client"))]
//! # fn main() {}
//! ```

use core::{fmt, mem};

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use io_free::{io::Io, vocab::Yields};
use io_http::{
    coroutine::{HttpSend, HttpSendError, HttpSendParams, http_send},
    rfc3986::redact::HttpUrlLog,
    rfc9110::{request::HttpRequest, response::HttpResponse, send::HttpRedirect},
};
use log::{debug, trace};
use url::Url;

use crate::rfc4918::{
    WebdavMemberFailure, WebdavMultistatusParseError, WebdavPropFailure, body_text,
    parse_multistatus, summarized,
};

/// Failure causes during a WebDAV send.
///
/// Its [`Debug`](fmt::Debug) shows the URL of an unexpected redirect as its
/// [`Display`](fmt::Display) does, through io-http's [`HttpUrlLog`].
pub enum WebdavSendError {
    /// The server returned a non-2xx HTTP status. The body is kept verbatim for
    /// callers inspecting it, but renders as a
    /// [summary](crate::rfc4918::summarize_body).
    HttpStatus {
        /// The non-2xx status the server answered with.
        status: u16,
        /// The response body, verbatim.
        body: String,
    },
    /// The server does not implement the requested report, as opposed to
    /// refusing this particular request. Raised by
    /// [`webdav_report`](crate::rfc4918::report::webdav_report) alone, a
    /// report being the only request that can be unimplemented while the
    /// resource exists; the consumer enumerates another way rather than
    /// giving up.
    UnsupportedReport {
        /// The status the server wrapped the refusal in.
        status: u16,
        /// The response body, verbatim.
        body: String,
    },
    /// The collection already holds a resource carrying the `UID` of the
    /// written one, which RFC 4791 §5.3.2 and RFC 6352 §6.3.2 both forbid and
    /// both name: `CALDAV:no-uid-conflict` and `CARDDAV:no-uid-conflict`.
    /// Raised by the item and card create and update coroutines, the writes
    /// that carry a `UID`; one variant serves both flavours, the caller
    /// knowing which one it called. The consumer fixes the source, this layer
    /// neither retries nor renames.
    DuplicateUid {
        /// The status the server wrapped the refusal in.
        status: u16,
        /// The response body, verbatim.
        body: String,
    },
    /// The server cannot evaluate the query filter: a property, parameter or
    /// match type it does not support (`supported-filter`), or a collation it
    /// does not know (`supported-collation`), both RFC 6352 §8.6. Raised by
    /// the card list coroutine, the one sending a caller's filter.
    UnsupportedFilter {
        /// The status the server wrapped the refusal in.
        status: u16,
        /// The response body, verbatim.
        body: String,
    },
    /// The server answered with a redirect, to this URL, where none was
    /// expected.
    UnexpectedRedirect(Url),
    /// The server answered a `DELETE`, `COPY` or `MOVE` with a 207 naming the
    /// members it failed on (RFC 4918 §9.6.1, §9.8.5, §9.9.4).
    ///
    /// Raised too by a creation answered 207 when it refused the collection
    /// itself.
    MemberFailures(Vec<WebdavMemberFailure>),
    /// The server answered a `MKCALENDAR` with a 207 refusing these
    /// properties, and so created nothing: RFC 4791 §5.3.1 wants all of them
    /// set or none.
    PropertiesRejected(Vec<WebdavPropFailure>),
    /// The value of the named request header carries a control character,
    /// which could end its line; nothing was sent.
    InvalidHeader(String),
    /// The multistatus body could not be parsed.
    Multistatus(WebdavMultistatusParseError),
    /// The HTTP exchange failed.
    Send(HttpSendError),
}

impl fmt::Debug for WebdavSendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HttpStatus { status, body } => status_debug(f, "HttpStatus", *status, body),
            Self::UnsupportedReport { status, body } => {
                status_debug(f, "UnsupportedReport", *status, body)
            }
            Self::DuplicateUid { status, body } => status_debug(f, "DuplicateUid", *status, body),
            Self::UnsupportedFilter { status, body } => {
                status_debug(f, "UnsupportedFilter", *status, body)
            }
            Self::UnexpectedRedirect(url) => f
                .debug_tuple("UnexpectedRedirect")
                .field(&HttpUrlLog(url.as_str()))
                .finish(),
            Self::MemberFailures(failures) => {
                f.debug_tuple("MemberFailures").field(failures).finish()
            }
            Self::PropertiesRejected(failures) => {
                f.debug_tuple("PropertiesRejected").field(failures).finish()
            }
            Self::InvalidHeader(name) => f.debug_tuple("InvalidHeader").field(name).finish(),
            Self::Multistatus(err) => f.debug_tuple("Multistatus").field(err).finish(),
            Self::Send(err) => f.debug_tuple("Send").field(err).finish(),
        }
    }
}

impl fmt::Display for WebdavSendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HttpStatus { status, body } => {
                let body = summarized(body);
                write!(f, "WebDAV server returned HTTP {status}{body}")
            }
            Self::UnsupportedReport { status, body } => {
                let body = summarized(body);
                let message = "WebDAV server does not implement the report";
                write!(f, "{message} (HTTP {status}){body}")
            }
            Self::DuplicateUid { status, body } => {
                let body = summarized(body);
                let message = "WebDAV collection already holds a resource with the same UID";
                write!(f, "{message} (HTTP {status}){body}")
            }
            Self::UnsupportedFilter { status, body } => {
                let body = summarized(body);
                let message = "WebDAV server does not support the query filter";
                write!(f, "{message} (HTTP {status}){body}")
            }
            Self::UnexpectedRedirect(url) => {
                let url = HttpUrlLog(url.as_str());
                write!(f, "WebDAV server returned unexpected redirect to {url}")
            }
            Self::MemberFailures(failures) => {
                write!(f, "WebDAV server failed on {}", joined(failures))
            }
            Self::PropertiesRejected(failures) => {
                let failures = joined(failures);
                write!(f, "WebDAV server refused to create with {failures}")
            }
            Self::InvalidHeader(name) => {
                write!(
                    f,
                    "WebDAV request header {name} carries a control character"
                )
            }
            Self::Multistatus(err) => fmt::Display::fmt(err, f),
            Self::Send(_) => f.write_str("WebDAV send failed"),
        }
    }
}

impl core::error::Error for WebdavSendError {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::Multistatus(err) => core::error::Error::source(err),
            Self::Send(err) => Some(err),
            _ => None,
        }
    }
}

impl From<WebdavMultistatusParseError> for WebdavSendError {
    fn from(err: WebdavMultistatusParseError) -> Self {
        Self::Multistatus(err)
    }
}

impl From<HttpSendError> for WebdavSendError {
    fn from(err: HttpSendError) -> Self {
        Self::Send(err)
    }
}

/// Successful terminal output of a WebDAV send coroutine.
#[derive(Debug)]
pub struct WebdavSendOk<T> {
    /// The HTTP response head (status line and headers), its body moved to
    /// [`body`](Self::body).
    pub response: HttpResponse,
    /// The coroutine-specific parsed body.
    pub body: T,
}

/// Shows a variant carrying a status and a body.
pub(crate) fn status_debug(
    f: &mut fmt::Formatter<'_>,
    name: &str,
    status: u16,
    body: &str,
) -> fmt::Result {
    f.debug_struct(name)
        .field("status", &status)
        .field("body", &body)
        .finish()
}

/// Sends `request`, which already carries its body bytes (see
/// [`request`](crate::rfc4918::request)), and returns the response body as
/// raw bytes.
///
/// A request whose header value carries a control character is never sent:
/// the coroutine fails with [`WebdavSendError::InvalidHeader`] without asking
/// anything. A redirect fails with [`WebdavSendError::UnexpectedRedirect`], a
/// non-2xx status with [`WebdavSendError::HttpStatus`].
pub async fn webdav_send<V: Yields<HttpSend>>(
    io: Io<V>,
    request: HttpRequest,
) -> Result<WebdavSendOk<Vec<u8>>, WebdavSendError> {
    if let Some(name) = invalid_header(&request) {
        return Err(WebdavSendError::InvalidHeader(name.to_string()));
    }

    debug!("send WebDAV {} request", request.method);
    trace!("request url: {}", HttpUrlLog(request.url.as_str()));

    let url = request.url.clone();
    let mut response = http_send(io, HttpSendParams::new(request)).await?;

    if let Some(redirect) = HttpRedirect::from_response(&url, &response) {
        return Err(WebdavSendError::UnexpectedRedirect(redirect.url));
    }

    if !response.status.is_success() {
        let body = String::from_utf8_lossy(&response.body).into_owned();
        let status = *response.status;
        return Err(WebdavSendError::HttpStatus { status, body });
    }

    let body = mem::take(&mut response.body);
    Ok(WebdavSendOk { response, body })
}

/// Returns the name of the first header of `request` whose value carries a
/// control character (a byte below 0x20, or 0x7F).
pub(crate) fn invalid_header(request: &HttpRequest) -> Option<&str> {
    let control = |byte: u8| byte < 0x20 || byte == 0x7f;

    request
        .headers
        .iter()
        .find(|(_, value)| value.bytes().any(control))
        .map(|(name, _)| name.as_str())
}

/// Fails a `DELETE`, `COPY` or `MOVE` answered 207, unless every row of it
/// carries a 2xx status.
pub(crate) fn check_members(
    ok: WebdavSendOk<Vec<u8>>,
) -> Result<WebdavSendOk<Vec<u8>>, WebdavSendError> {
    if *ok.response.status != 207 {
        return Ok(ok);
    }

    let failures: Vec<WebdavMemberFailure> = parse_multistatus(&body_text(&ok.body))?
        .responses
        .into_iter()
        .filter(|entry| entry.status.is_none_or(|status| status / 100 != 2))
        .map(|entry| WebdavMemberFailure {
            href: entry.href,
            status: entry.status,
        })
        .collect();

    if failures.is_empty() {
        return Ok(ok);
    }

    Err(WebdavSendError::MemberFailures(failures))
}

/// Fails a creation answered 207 when it refused a property or the collection
/// itself: a server setting all of the properties or none created nothing.
///
/// A 207 accepting every property is a creation, and any other 2xx status is
/// one without its body being read: a property the server dropped without a
/// word shows in a listing alone.
pub(crate) fn check_created(
    ok: WebdavSendOk<Vec<u8>>,
) -> Result<WebdavSendOk<Vec<u8>>, WebdavSendError> {
    if *ok.response.status != 207 {
        return Ok(ok);
    }

    let mut members = Vec::new();
    let mut properties = Vec::new();

    for entry in parse_multistatus(&body_text(&ok.body))?.responses {
        if entry.status.is_some_and(|status| status / 100 != 2) {
            members.push(WebdavMemberFailure {
                href: entry.href,
                status: entry.status,
            });
        }
        properties.extend(entry.failures);
    }

    if !properties.is_empty() {
        return Err(WebdavSendError::PropertiesRejected(properties));
    }

    if !members.is_empty() {
        return Err(WebdavSendError::MemberFailures(members));
    }

    Ok(ok)
}

/// Renders failures as `name (status), name (status)`, the name a href or a
/// property.
fn joined(failures: &[impl ToString]) -> String {
    let failures: Vec<String> = failures.iter().map(ToString::to_string).collect();
    failures.join(", ")
}
