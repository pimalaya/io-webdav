//! # WebDAV client error
//!
//! The one error every command fails with, wrapping the error of the
//! coroutine it ran or naming what the session refused before any request.

use core::fmt;

use alloc::{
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

/// Errors returned by the commands of `WebdavRun` and `WebdavRunAsync`.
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
    /// The session has no principal URL; `webdav_current_user_principal`
    /// must find one first.
    MissingPrincipal,
    /// The session has no calendar home-set; `caldav_calendar_home_set` must
    /// find one first.
    MissingCalendarHomeSet,
    /// The session has no addressbook home-set;
    /// `carddav_addressbook_home_set` must find one first.
    MissingAddressbookHomeSet,
    /// A discovery request ended on another origin than the base URL, the
    /// session's redirect decision having followed it there: this URL,
    /// where it ended.
    ///
    /// The session addresses every path it discovers on its base URL, so it
    /// goes no further, neither there nor back to the old origin. A caller
    /// accepting the move builds a new session with this URL as its base
    /// URL, which sends that origin the credential: the decision to trust it
    /// is the caller's, as for any base URL.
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
    /// command's error.
    pub fn http_send_error(&self) -> Option<&HttpSendError> {
        http_send_error(self)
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
                "WebDAV session missing principal URL; call `webdav_current_user_principal` first",
            ),
            Self::MissingCalendarHomeSet => f.write_str(
                "WebDAV session missing calendar home-set; call `caldav_calendar_home_set` first",
            ),
            Self::MissingAddressbookHomeSet => f.write_str(
                "WebDAV session missing addressbook home-set; call `carddav_addressbook_home_set` first",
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

#[cfg(test)]
mod tests {
    extern crate std;

    use alloc::{boxed::Box, format, string::ToString, vec, vec::Vec};

    use std::{error::Error, io};

    use io_http::{coroutine::HttpSendError, rfc9112::send::Http11SendError};
    use io_net::NetError;
    use url::Url;

    use crate::{
        client::error::WebdavClientError,
        rfc4918::{
            WebdavMultistatusParseError, follow_redirects::WebdavFollowRedirectsError,
            send::WebdavSendError,
        },
        rfc6578::sync_collection::WebdavSyncCollectionError,
    };

    fn reset() -> NetError {
        NetError::failed(io::Error::other("connection reset"))
    }

    /// A request refused before it was sent, as a URL with no host is, reads
    /// as no network failure.
    #[test]
    fn a_refused_request_reads_as_no_network_failure() {
        let refused = [
            HttpSendError::UrlUnsupportedScheme("data".into()),
            HttpSendError::UrlMissingHost,
        ];

        for refused in refused {
            let err = WebdavFollowRedirectsError::Send(refused);
            let err = WebdavClientError::WebdavFollowRedirects(err);
            assert!(err.http_send_error().is_none(), "{err:?}");
        }
    }

    /// A relocated discovery prints the URL it ended at as io-http's
    /// `HttpUrlLog` does, in its message and in its `Debug`.
    #[test]
    fn a_relocated_discovery_prints_its_url_redacted() {
        let url = Url::parse("https://alice:hunter2@other.example.org/dav/?token=s3cr3t").unwrap();
        let err = WebdavClientError::DiscoveryRelocated(url);

        let shown = format!("{err} {err:?}");
        assert!(!shown.contains("hunter2"), "{shown}");
        assert!(!shown.contains("s3cr3t"), "{shown}");
        assert!(shown.contains("other.example.org"), "{shown}");
        assert!(shown.contains("DiscoveryRelocated"), "{shown}");
    }

    /// A network failure reads as one through the command error, whatever
    /// the path it took; a failure of WebDAV's own reads as none.
    #[test]
    fn io_failures_surface_as_io_errors() {
        let discovery = WebdavFollowRedirectsError::Send(HttpSendError::Net(reset()));
        let err = WebdavClientError::from(discovery);
        assert!(
            matches!(err.http_send_error(), Some(HttpSendError::Net(_))),
            "{err:?}"
        );

        let send = WebdavSendError::Send(HttpSendError::Net(reset()));
        let err = WebdavClientError::from(send);
        assert!(err.http_send_error().is_some(), "{err:?}");

        let eof = HttpSendError::Send(Http11SendError::Eof);
        let sync = WebdavSyncCollectionError::Send(WebdavSendError::Send(eof));
        let err = WebdavClientError::from(sync);
        assert!(err.http_send_error().is_some(), "{err:?}");

        let connect = WebdavSendError::Send(HttpSendError::Connect(NetError::Eof));
        let err = WebdavClientError::from(connect);
        assert!(err.http_send_error().is_some(), "{err:?}");

        let status = WebdavSendError::HttpStatus {
            status: 403,
            body: "".into(),
        };
        let err = WebdavClientError::from(status);
        assert!(err.http_send_error().is_none(), "{err:?}");
        assert!(
            WebdavClientError::MissingPrincipal
                .http_send_error()
                .is_none()
        );
    }

    /// No error message repeats the message of an error it wraps: each level
    /// of the chain walked through `source()` says its own part once.
    #[test]
    fn no_error_message_repeats_its_source() {
        let lost = || HttpSendError::Connect(NetError::Eof);
        let parse = || WebdavMultistatusParseError::Incomplete(1);

        let errors: Vec<Box<dyn Error>> = vec![
            Box::new(WebdavClientError::from(WebdavSendError::Send(lost()))),
            Box::new(WebdavSendError::Multistatus(parse())),
            Box::new(WebdavClientError::from(WebdavFollowRedirectsError::Send(
                lost(),
            ))),
            Box::new(WebdavClientError::from(WebdavFollowRedirectsError::from(
                parse(),
            ))),
            Box::new(WebdavClientError::from(WebdavSyncCollectionError::Send(
                WebdavSendError::Send(lost()),
            ))),
        ];

        for err in errors {
            let top = err.to_string();
            let mut cur = err.source();

            while let Some(source) = cur {
                assert!(
                    !top.contains(&source.to_string()),
                    "{top:?} repeats {source}"
                );
                cur = source.source();
            }
        }
    }

    /// A REPORT the server does not implement is recognised whichever path
    /// brought it: a query's send, or an enumeration nesting it one level
    /// deeper. A refused PROPFIND is no missing report.
    #[test]
    fn an_unimplemented_report_is_recognised_through_either_path() {
        let body = r#"<d:error xmlns:d="DAV:"><d:supported-report/></d:error>"#;

        let queried = WebdavSendError::UnsupportedReport {
            status: 403,
            body: body.into(),
        };
        assert!(WebdavClientError::from(queried).is_unsupported_report());

        let enumerated = WebdavSyncCollectionError::UnsupportedReport;
        assert!(WebdavClientError::from(enumerated).is_unsupported_report());

        let denied = WebdavSendError::HttpStatus {
            status: 403,
            body: body.into(),
        };
        assert!(
            !WebdavClientError::from(denied).is_unsupported_report(),
            "a PROPFIND refusal is not a missing report",
        );
    }

    /// A write refused on the no-uid-conflict precondition is recognised; a
    /// bare conflict is any of the others a write meets.
    #[test]
    fn a_refused_duplicate_uid_is_recognised_on_create_and_update() {
        let duplicate = WebdavSendError::DuplicateUid {
            status: 409,
            body: "".into(),
        };
        assert!(WebdavClientError::from(duplicate).is_duplicate_uid());

        let conflict = WebdavSendError::HttpStatus {
            status: 409,
            body: "".into(),
        };
        assert!(
            !WebdavClientError::from(conflict).is_duplicate_uid(),
            "a bare conflict is not a duplicate UID",
        );

        let lost = WebdavSendError::Send(HttpSendError::Net(reset()));
        assert!(!WebdavClientError::from(lost).is_duplicate_uid());
    }
}
