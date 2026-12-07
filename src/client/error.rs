//! # WebDAV client error
//!
//! The one error every client method fails with, wrapping the error of the
//! coroutine it ran or naming what the client refused before any request.

use core::fmt;

use alloc::{
    boxed::Box,
    string::{String, ToString},
    vec::Vec,
};

use io_http::{
    coroutine::{HttpSendError, http_send_error},
    rfc3986::redact::HttpUrlLog,
};
use url::Url;

use crate::{
    rfc4918::{
        WebdavIdError, WebdavPropFailure, follow_redirects::WebdavFollowRedirectsError,
        send::WebdavSendError,
    },
    rfc6578::sync_collection::WebdavSyncCollectionError,
};

/// Errors returned by the client surfaces.
///
/// Its [`Debug`](fmt::Debug) shows the URL of a relocated discovery as its
/// [`Display`](fmt::Display) does, through io-http's [`HttpUrlLog`].
pub enum WebdavClientError {
    /// A WebDAV request failed.
    Send(WebdavSendError),
    /// A discovery request failed.
    WebdavFollowRedirects(WebdavFollowRedirectsError),
    /// A collection enumeration failed.
    WebdavSyncCollection(WebdavSyncCollectionError),
    /// An id was refused before any request was asked: it would address
    /// another resource than the one meant.
    InvalidId(WebdavIdError),
    /// The client has no principal URL yet; `current_user_principal` must run
    /// first.
    MissingPrincipal,
    /// The client has no calendar home-set yet; `calendar_home_set` must run
    /// first.
    MissingCalendarHomeSet,
    /// The client has no addressbook home-set yet; `addressbook_home_set` must
    /// run first.
    MissingAddressbookHomeSet,
    /// A discovery request ended on another origin than the base URL, its
    /// host having followed a redirect there: this URL, where it ended.
    ///
    /// The client addresses every path it discovers on its base URL, so it
    /// goes no further, neither there nor back to the old origin. A caller
    /// accepting the move builds a new client with this URL as its base URL,
    /// which sends that origin the credential: the decision to trust it is
    /// the caller's, as for any base URL.
    DiscoveryRelocated(Url),
    /// The server refused one or more properties of a `PROPPATCH` (RFC 4918
    /// §9.2). The request itself succeeded: a `PROPPATCH` answers 207 whatever
    /// it decided, so only the multistatus tells whether anything changed.
    PropertiesRejected(Vec<WebdavPropFailure>),
    /// The server answered a `PROPPATCH` without mentioning the properties it
    /// was asked to change. RFC 4918 §9.2.1 wants a propstat for each of them,
    /// so a silent response is a change that did not happen: iCloud answers
    /// this way for a collection it does not have.
    PropertiesIgnored(Vec<String>),
    /// The implementor's own transport failed.
    ///
    /// `WebdavClientStd` answers its network failures to the coroutine, so
    /// they come back in its error; this variant is for failures outside any
    /// coroutine, such as a JNI upcall or a runtime-specific socket error.
    Transport(Box<dyn core::error::Error + Send + Sync>),
}

impl WebdavClientError {
    /// Whether the server said it does not implement the report, as opposed to
    /// refusing this particular request.
    ///
    /// A REPORT reaches the caller through two error paths, the enumeration
    /// nesting its send one level deeper than a plain request, so a consumer
    /// matching a single variant misses half of them.
    pub fn is_unsupported_report(&self) -> bool {
        matches!(
            self,
            Self::Send(WebdavSendError::UnsupportedReport { .. })
                | Self::WebdavSyncCollection(WebdavSyncCollectionError::UnsupportedReport)
        )
    }

    /// Whether the server refused the write because the collection already
    /// holds a resource carrying that `UID`, as opposed to refusing it for any
    /// of the other conflicts a write meets.
    ///
    /// A PUT follows no redirects, so the one variant is every way the
    /// refusal arrives. It is named on the RFC 4791 §5.3.2 and RFC 6352
    /// §6.3.2 precondition, or the RFC 6638 one widening it to every calendar
    /// of the user, rather than on the status wrapping it.
    pub fn is_duplicate_uid(&self) -> bool {
        matches!(self, Self::Send(WebdavSendError::DuplicateUid { .. }))
    }

    /// The HTTP exchange failure this error comes from, if any, whatever the
    /// method: the connection could not be opened ([`HttpSendError::Connect`],
    /// no byte of the request written), was lost or interrupted once the
    /// exchange started ([`HttpSendError::Net`]), or the response could not
    /// be read ([`HttpSendError::Send`]).
    ///
    /// `None` for a failure of WebDAV's own: a status, a multistatus that
    /// does not parse, a refused id, a missing home set; and `None` for a
    /// request refused before any byte of it was sent
    /// ([`HttpSendError::is_refused`]), which fails the same way when sent
    /// again.
    ///
    /// It walks the source chain with io-http's [`http_send_error`], so that
    /// a caller tells a network failure from a refusal without matching every
    /// method's error.
    pub fn http_send_error(&self) -> Option<&HttpSendError> {
        match self {
            Self::Transport(err) => http_send_error(err.as_ref()),
            err => http_send_error(err),
        }
    }
}

impl fmt::Debug for WebdavClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Send(err) => f.debug_tuple("Send").field(err).finish(),
            Self::WebdavFollowRedirects(err) => {
                f.debug_tuple("WebdavFollowRedirects").field(err).finish()
            }
            Self::WebdavSyncCollection(err) => {
                f.debug_tuple("WebdavSyncCollection").field(err).finish()
            }
            Self::InvalidId(err) => f.debug_tuple("InvalidId").field(err).finish(),
            Self::MissingPrincipal => f.write_str("MissingPrincipal"),
            Self::MissingCalendarHomeSet => f.write_str("MissingCalendarHomeSet"),
            Self::MissingAddressbookHomeSet => f.write_str("MissingAddressbookHomeSet"),
            Self::DiscoveryRelocated(url) => f
                .debug_tuple("DiscoveryRelocated")
                .field(&HttpUrlLog(url.as_str()))
                .finish(),
            Self::PropertiesRejected(failures) => {
                f.debug_tuple("PropertiesRejected").field(failures).finish()
            }
            Self::PropertiesIgnored(names) => {
                f.debug_tuple("PropertiesIgnored").field(names).finish()
            }
            Self::Transport(err) => f.debug_tuple("Transport").field(err).finish(),
        }
    }
}

impl fmt::Display for WebdavClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Send(err) => fmt::Display::fmt(err, f),
            Self::WebdavFollowRedirects(err) => fmt::Display::fmt(err, f),
            Self::WebdavSyncCollection(err) => fmt::Display::fmt(err, f),
            Self::InvalidId(err) => fmt::Display::fmt(err, f),
            Self::MissingPrincipal => f.write_str(
                "WebDAV client missing principal URL; call `current_user_principal` first",
            ),
            Self::MissingCalendarHomeSet => f.write_str(
                "WebDAV client missing calendar home-set; call `calendar_home_set` first",
            ),
            Self::MissingAddressbookHomeSet => f.write_str(
                "WebDAV client missing addressbook home-set; call `addressbook_home_set` first",
            ),
            Self::DiscoveryRelocated(url) => {
                let url = HttpUrlLog(url.as_str());
                write!(f, "WebDAV discovery ended on another origin, at {url}")
            }
            Self::PropertiesRejected(failures) => {
                let failures = join_failures(failures);
                write!(f, "WebDAV server rejected the property update: {failures}")
            }
            Self::PropertiesIgnored(names) => {
                let names = names.join(", ");
                write!(f, "WebDAV server ignored the property update: {names}")
            }
            Self::Transport(err) => fmt::Display::fmt(err, f),
        }
    }
}

impl core::error::Error for WebdavClientError {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::Send(err) => core::error::Error::source(err),
            Self::WebdavFollowRedirects(err) => core::error::Error::source(err),
            Self::WebdavSyncCollection(err) => core::error::Error::source(err),
            Self::InvalidId(err) => core::error::Error::source(err),
            Self::Transport(err) => err.as_ref().source(),
            _ => None,
        }
    }
}

impl From<WebdavSendError> for WebdavClientError {
    fn from(err: WebdavSendError) -> Self {
        Self::Send(err)
    }
}

impl From<WebdavFollowRedirectsError> for WebdavClientError {
    fn from(err: WebdavFollowRedirectsError) -> Self {
        Self::WebdavFollowRedirects(err)
    }
}

impl From<WebdavSyncCollectionError> for WebdavClientError {
    fn from(err: WebdavSyncCollectionError) -> Self {
        Self::WebdavSyncCollection(err)
    }
}

impl From<WebdavIdError> for WebdavClientError {
    fn from(err: WebdavIdError) -> Self {
        Self::InvalidId(err)
    }
}

/// Renders refused properties as `name (status), name (status)`.
fn join_failures(failures: &[WebdavPropFailure]) -> String {
    failures
        .iter()
        .map(WebdavPropFailure::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}
