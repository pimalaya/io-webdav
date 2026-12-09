//! # Redirect-aware send
//!
//! The send of the discovery coroutines (current-user-principal,
//! calendar-home-set, addressbook-home-set), for which a redirect belongs to
//! the protocol: a provider relocating its DAV context root answers the
//! discovery with a 3xx.
//!
//! [`webdav_follow_redirects`] sends the request and, on a redirect, asks
//! io-http's [`HttpRedirectDecide`] through [`http_redirect_follow`],
//! proposing [`HttpRedirectDecision::Stop`] whatever the target's origin: the
//! caller alone decides to follow a discovery redirect. A host leaving the
//! request to io-http's layer gets that proposal, and the coroutine fails
//! with [`WebdavFollowRedirectsError::UnexpectedRedirect`], naming the
//! target; a host answering the request itself may decide to follow, the
//! credential going along only on [`HttpRedirectDecision::FollowWithAuth`],
//! and the coroutine then follows [`WEBDAV_DISCOVERY_MAX_REDIRECTS`]
//! redirects at most.
//!
//! io-http asks the host only for a request of a safe method (`GET`, `HEAD`,
//! `OPTIONS`, `TRACE`, `PROPFIND`, `REPORT`), never replaying a request
//! changing the server's state elsewhere: a discovery is a `PROPFIND`, so its
//! redirect reaches the host. A request of another method sent through
//! [`webdav_follow_redirects`] asks nothing and fails on its redirect with
//! [`WebdavFollowRedirectsError::UnexpectedRedirect`].
//!
//! The success body is returned raw, beside the URL the request ended at
//! ([`WebdavFollowRedirectsOk::url`]): callers parse the body as a
//! multistatus and resolve its relative hrefs against that URL, the target of
//! the last redirect followed (RFC 4918 §8.3).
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
//!         follow_redirects::webdav_follow_redirects, request::WebdavRequest,
//!     },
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
//! let ok = app.run(|io| {
//!     session.run(io, async |http, base, auth, ua| {
//!         let request = WebdavRequest::propfind(base, auth, ua, "/")
//!             .content_type_xml()
//!             .body(Vec::new());
//!
//!         webdav_follow_redirects(http, request).await
//!     })
//! });
//!
//! let ok = ok.unwrap();
//! println!("{} bytes from {}", ok.body.len(), ok.url);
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
    coroutine::{
        HttpRedirectDecide, HttpRedirectDecision, HttpSend, HttpSendError, HttpSendParams,
        http_redirect_follow, http_send,
    },
    rfc3986::redact::HttpUrlLog,
    rfc9110::{request::HttpRequest, response::HttpResponse, send::HttpRedirect},
};
use log::{debug, trace};
use url::Url;

use crate::rfc4918::{
    WebdavMultistatusParseError,
    send::{invalid_header, status_debug},
    summarized,
};

/// How many redirects [`webdav_follow_redirects`] follows, when its host
/// decides to follow them.
pub const WEBDAV_DISCOVERY_MAX_REDIRECTS: usize = 5;

/// Failure causes during a redirect-aware WebDAV send.
///
/// Its [`Debug`](fmt::Debug) shows the URL of an unexpected redirect as its
/// [`Display`](fmt::Display) does, through io-http's [`HttpUrlLog`].
pub enum WebdavFollowRedirectsError {
    /// The server returned a non-2xx, non-redirect HTTP status. The body is
    /// kept verbatim but renders as a summary.
    HttpStatus {
        /// The non-2xx status the server answered with.
        status: u16,
        /// The response body, verbatim.
        body: String,
    },
    /// The server redirected and the redirect was not followed: the host
    /// decided to stop (the default), the request was of no safe method, or
    /// past [`WEBDAV_DISCOVERY_MAX_REDIRECTS`]. This URL is the redirect
    /// target, for the caller to retry there.
    UnexpectedRedirect(Url),
    /// The value of the named request header carries a control character,
    /// which could end its line; nothing was sent.
    InvalidHeader(String),
    /// The multistatus body could not be parsed.
    Multistatus(WebdavMultistatusParseError),
    /// The HTTP exchange failed.
    Send(HttpSendError),
}

impl fmt::Debug for WebdavFollowRedirectsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HttpStatus { status, body } => status_debug(f, "HttpStatus", *status, body),
            Self::UnexpectedRedirect(url) => f
                .debug_tuple("UnexpectedRedirect")
                .field(&HttpUrlLog(url.as_str()))
                .finish(),
            Self::InvalidHeader(name) => f.debug_tuple("InvalidHeader").field(name).finish(),
            Self::Multistatus(err) => f.debug_tuple("Multistatus").field(err).finish(),
            Self::Send(err) => f.debug_tuple("Send").field(err).finish(),
        }
    }
}

impl fmt::Display for WebdavFollowRedirectsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HttpStatus { status, body } => {
                let body = summarized(body);
                write!(f, "WebDAV server returned HTTP {status}{body}")
            }
            Self::UnexpectedRedirect(url) => {
                let url = HttpUrlLog(url.as_str());
                write!(f, "WebDAV server returned unexpected redirect to {url}")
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

impl core::error::Error for WebdavFollowRedirectsError {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::Multistatus(err) => core::error::Error::source(err),
            Self::Send(err) => Some(err),
            _ => None,
        }
    }
}

impl From<WebdavMultistatusParseError> for WebdavFollowRedirectsError {
    fn from(err: WebdavMultistatusParseError) -> Self {
        Self::Multistatus(err)
    }
}

impl From<HttpSendError> for WebdavFollowRedirectsError {
    fn from(err: HttpSendError) -> Self {
        Self::Send(err)
    }
}

/// Successful terminal output of a redirect-aware send: the response, its
/// body and the URL the request ended at.
///
/// Its [`Debug`](fmt::Debug) shows the URL through io-http's [`HttpUrlLog`].
pub struct WebdavFollowRedirectsOk<T> {
    /// The URL the response answers: the request's own, or the target of the
    /// last redirect followed. A relative href of the response resolves
    /// against it (RFC 4918 §8.3).
    pub url: Url,
    /// The HTTP response head (status line and headers), its body moved to
    /// [`body`](Self::body).
    pub response: HttpResponse,
    /// The coroutine-specific parsed body.
    pub body: T,
}

impl<T: fmt::Debug> fmt::Debug for WebdavFollowRedirectsOk<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebdavFollowRedirectsOk")
            .field("url", &HttpUrlLog(self.url.as_str()))
            .field("response", &self.response)
            .field("body", &self.body)
            .finish()
    }
}

/// Sends `request`, which already carries its body bytes, asking the host to
/// decide each redirect, and returns the success body as raw bytes beside the
/// URL the request ended at.
///
/// A redirect asks [`HttpRedirectDecide`] proposing
/// [`HttpRedirectDecision::Stop`], and is followed as the host decides,
/// [`WEBDAV_DISCOVERY_MAX_REDIRECTS`] times at most; one not followed fails
/// with [`WebdavFollowRedirectsError::UnexpectedRedirect`]. A request whose
/// header value carries a control character is never sent.
pub async fn webdav_follow_redirects<V>(
    io: Io<V>,
    request: HttpRequest,
) -> Result<WebdavFollowRedirectsOk<Vec<u8>>, WebdavFollowRedirectsError>
where
    V: Yields<HttpSend> + Yields<HttpRedirectDecide>,
{
    if let Some(name) = invalid_header(&request) {
        return Err(WebdavFollowRedirectsError::InvalidHeader(name.to_string()));
    }

    let mut send = HttpSendParams::new(request);
    let mut redirects = 0;

    loop {
        debug!("send WebDAV {} discovery request", send.request.method);
        trace!("request url: {}", HttpUrlLog(send.request.url.as_str()));

        let mut response = http_send(io, send.clone()).await?;

        if let Some(redirect) = HttpRedirect::from_response(&send.request.url, &response) {
            if redirects < WEBDAV_DISCOVERY_MAX_REDIRECTS {
                let stop = |_: &HttpRedirect| HttpRedirectDecision::Stop;
                let next = http_redirect_follow(io, &send, &response, stop).await;

                if let Some(next) = next {
                    redirects += 1;
                    send = next;
                    continue;
                }
            }

            return Err(WebdavFollowRedirectsError::UnexpectedRedirect(redirect.url));
        }

        if !response.status.is_success() {
            let body = String::from_utf8_lossy(&response.body).into_owned();
            let status = *response.status;
            return Err(WebdavFollowRedirectsError::HttpStatus { status, body });
        }

        let body = mem::take(&mut response.body);
        let url = send.request.url;
        return Ok(WebdavFollowRedirectsOk {
            url,
            response,
            body,
        });
    }
}
