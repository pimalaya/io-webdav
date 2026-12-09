//! # Sync collection
//!
//! Collection enumeration coroutine: the `sync-collection` REPORT
//! (RFC 6578 §3.2) against a sync token, or a `PROPFIND` listing when the
//! caller asks for it.
//!
//! An initial sync (no token) returns every member; a subsequent sync
//! returns only the members changed or removed since the given token, plus
//! the next token to checkpoint.
//!
//! A member row answered with an error (a 403, a 5xx) is neither a change nor
//! a removal: it lands in [`WebdavSyncDelta::unreadable`], so a full listing
//! holding one is known to be incomplete.
//!
//! A rejected token surfaces as
//! [`WebdavSyncCollectionError::InvalidSyncToken`] so the consumer can fall
//! back to a full enumeration.
//!
//! RFC 6578 is an extension and a deployment may implement none of it, which
//! it says with the RFC 3253 §3.6 precondition, surfacing as
//! [`WebdavSyncCollectionError::UnsupportedReport`].
//!
//! Setting [`WebdavSyncCollectionOptions::fallback`] then enumerates the
//! collection with a `PROPFIND` at Depth 1 instead, which returns every
//! member and no token.
//!
//! Which of the two runs stays the caller's decision: an incremental delta
//! traded for a full listing is not a trade a library makes behind its
//! consumer's back, and [`supported_reports`] tells which one the server has.
//!
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "client")]
//! # fn main() {
//! use io_free::run::Run;
//! use io_webdav::{
//!     client::WebdavSession,
//!     rfc4918::GETETAG,
//!     rfc6578::sync_collection::webdav_sync_collection,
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
//! let path = "/dav/calendars/alice/work/";
//! let opts = Default::default();
//! let sync = app.run(|io| {
//!     session.run(io, async |http, base, auth, ua| {
//!         webdav_sync_collection(
//!             http, base, auth, ua,
//!             path, None, &[GETETAG], opts,
//!         )
//!         .await
//!     })
//! });
//! let delta = sync.unwrap();
//!
//! println!("{} changed", delta.changed.len());
//! println!("next token {:?}", delta.sync_token);
//! # }
//! # #[cfg(not(feature = "client"))]
//! # fn main() {}
//! ```
//!
//! [`supported_reports`]: crate::rfc4918::WebdavResponseEntry::supported_reports

use core::fmt;

use alloc::{format, string::String, vec, vec::Vec};

use io_free::{io::Io, vocab::Yields};
use io_http::{coroutine::HttpSend, rfc3986::redact::HttpUrlLog};
use log::trace;
use secrecy::SecretString;
use url::Url;

use crate::rfc4918::{
    DAV, WebdavEtagProps, WebdavProperty, XML_DECL, escape_text, has_element, href_path,
    prop_block,
    propfind::webdav_propfind,
    report::webdav_report,
    same_path,
    send::WebdavSendError,
    typed::{WebdavMultistatusOf, WebdavUnreadableEntry},
    unquoted_etag, xmlns_decls,
};

/// `DAV:sync-collection` REPORT root (RFC 6578 §6.1), the name a collection
/// advertises it under in its
/// [`supported_reports`](crate::rfc4918::WebdavResponseEntry::supported_reports).
pub const SYNC_COLLECTION: WebdavProperty = WebdavProperty {
    ns: DAV,
    local: "sync-collection",
};

/// Local name of the precondition refusing a sync token (RFC 6578 §3.2).
const VALID_SYNC_TOKEN: &str = "valid-sync-token";

/// Failure causes during a collection enumeration.
#[derive(Debug)]
pub enum WebdavSyncCollectionError {
    /// The server rejected the sync token; a full enumeration is needed.
    InvalidSyncToken,
    /// The server does not implement the report at all (RFC 3253 §3.6); the
    /// [`fallback`](WebdavSyncCollectionOptions::fallback) enumerates it
    /// anyway.
    UnsupportedReport,
    /// The underlying WebDAV send failed.
    Send(WebdavSendError),
}

impl fmt::Display for WebdavSyncCollectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSyncToken => {
                f.write_str("WebDAV server rejected the sync token; run a full enumeration")
            }
            Self::UnsupportedReport => f.write_str(
                "WebDAV server does not implement `sync-collection`; enumerate with the fallback",
            ),
            Self::Send(err) => fmt::Display::fmt(err, f),
        }
    }
}

impl core::error::Error for WebdavSyncCollectionError {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::Send(err) => core::error::Error::source(err),
            _ => None,
        }
    }
}

impl From<WebdavSendError> for WebdavSyncCollectionError {
    fn from(err: WebdavSendError) -> Self {
        Self::Send(err)
    }
}

/// Delta returned by a `sync-collection` REPORT.
#[derive(Clone, Debug, Default)]
pub struct WebdavSyncDelta {
    /// Members created or updated since the request token.
    pub changed: Vec<WebdavSyncChange>,
    /// Hrefs of the members removed since the request token (404 response-level
    /// status, RFC 6578 §3.4).
    pub vanished: Vec<String>,
    /// The next checkpoint token, fed back to the following sync.
    pub sync_token: Option<String>,
    /// Whether the server truncated the result set with a 507 row (RFC 6578
    /// §3.6), leaving the consumer to run the report again from
    /// [`sync_token`](Self::sync_token) to drain the rest.
    pub truncated: bool,
    /// The member rows the server answered with another non-2xx status than
    /// 404 and 507 (a 403, a 5xx), in the order met.
    ///
    /// Such a member is neither changed nor removed: its state is unknown, so
    /// a consumer reading the delta as a full listing reads it as incomplete
    /// and infers no removal from what it lacks.
    pub unreadable: Vec<WebdavUnreadableEntry>,
}

/// A changed member reported by a `sync-collection` REPORT.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct WebdavSyncChange {
    /// The member `<href>`, as returned by the server.
    pub href: String,
    /// Entity tag (RFC 9110 §8.8.3), without surrounding quotes.
    pub etag: Option<String>,
}

/// Options for [`webdav_sync_collection`].
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct WebdavSyncCollectionOptions {
    /// When `true`, skip the `sync-collection` REPORT and enumerate the
    /// collection with a `PROPFIND` at Depth 1; defaults to the REPORT.
    ///
    /// The consumer sets this from a
    /// [`supported_reports`](crate::rfc4918::WebdavResponseEntry::supported_reports)
    /// check, or after meeting an
    /// [`UnsupportedReport`](WebdavSyncCollectionError::UnsupportedReport). The
    /// `PROPFIND` lists every member and returns no token, so the delta is a
    /// full snapshot the consumer diffs itself.
    pub fallback: bool,
}

/// Enumerates the collection at `path` through a `sync-collection` REPORT
/// (RFC 6578 §3.2) or, on
/// [`fallback`](WebdavSyncCollectionOptions::fallback), a `PROPFIND` at
/// Depth 1, requesting `props` on each member and taking [`None`] as
/// `sync_token` for an initial sync, and returns the parsed
/// [`WebdavSyncDelta`] either way.
///
/// The REPORT pins its `Depth` to 0 as RFC 6578 §3.3 requires, the scope
/// riding the sync-level element instead; the `PROPFIND` fallback takes
/// Depth 1, where its members live, and ignores `sync_token`.
#[allow(clippy::too_many_arguments)]
pub async fn webdav_sync_collection<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    path: &str,
    sync_token: Option<&str>,
    props: &[WebdavProperty],
    opts: WebdavSyncCollectionOptions,
) -> Result<WebdavSyncDelta, WebdavSyncCollectionError> {
    let multistatus: WebdavMultistatusOf<WebdavEtagProps> = if opts.fallback {
        trace!("using WebDAV PROPFIND enumeration fallback");
        webdav_propfind(io, base_url, http_auth, user_agent, path, 1, props).await?
    } else {
        let body = sync_collection_body(sync_token, props);
        let report = webdav_report(io, base_url, http_auth, user_agent, path, 0, body);

        match report.await {
            Ok(multistatus) => multistatus,
            Err(WebdavSendError::HttpStatus { body, .. })
                if has_element(&body, &[VALID_SYNC_TOKEN]) =>
            {
                return Err(WebdavSyncCollectionError::InvalidSyncToken);
            }
            Err(WebdavSendError::UnsupportedReport { .. }) => {
                return Err(WebdavSyncCollectionError::UnsupportedReport);
            }
            Err(err) => return Err(err.into()),
        }
    };

    Ok(from_multistatus(multistatus, path))
}

/// Builds a `sync-collection` REPORT body (RFC 6578 §6.1): the request token
/// (an empty element for an initial sync), sync-level 1 and the requested
/// `props`, in DTD order.
pub fn sync_collection_body(sync_token: Option<&str>, props: &[WebdavProperty]) -> Vec<u8> {
    let mut nss = vec![DAV];
    nss.extend(props.iter().map(|prop| prop.ns));
    let decls = xmlns_decls(&nss);

    let token = match sync_token {
        Some(token) => format!("<D:sync-token>{}</D:sync-token>", escape_text(token)),
        None => String::from("<D:sync-token/>"),
    };

    let mut body =
        format!("{XML_DECL}<D:sync-collection{decls}>{token}<D:sync-level>1</D:sync-level>");
    body.push_str(&prop_block(props));
    body.push_str("</D:sync-collection>");
    body.into_bytes()
}

/// Sorts the multistatus rows into a [`WebdavSyncDelta`]: 404 rows are
/// removals, a 507 row flags truncation, any other non-2xx row is unreadable,
/// everything else is a change. Both enumerations answer a multistatus, so
/// both are sorted here.
///
/// A 2xx row whose `getetag` the server refused stays a change with no ETag:
/// the member exists and changed, only its version is unknown.
///
/// `collection` is the request-target path, against which the collection's own
/// self-entry is recognised and dropped rather than taken for a member: some
/// servers (iCloud) echo the collection itself in the sync report, and a
/// PROPFIND always answers with it, neither being a member resource; either
/// would otherwise enter the spine as a bogus member named after the
/// collection.
fn from_multistatus(
    multistatus: WebdavMultistatusOf<WebdavEtagProps>,
    collection: &str,
) -> WebdavSyncDelta {
    let mut delta = WebdavSyncDelta {
        sync_token: multistatus.sync_token,
        ..Default::default()
    };

    let collection = collection.trim_end_matches('/');

    for entry in multistatus.responses {
        match entry.status {
            Some(404) => delta.vanished.push(entry.href),
            Some(507) => delta.truncated = true,
            _ if same_path(href_path(&entry.href).trim_end_matches('/'), collection) => {
                trace!("skip enumeration self-entry {}", HttpUrlLog(&entry.href));
            }
            Some(status) if status / 100 != 2 => {
                let id = entry.id().into_owned();
                if id.is_empty() {
                    trace!(
                        "skip enumeration row {} naming no member",
                        HttpUrlLog(&entry.href)
                    );
                    continue;
                }

                trace!(
                    "enumeration row {} unreadable: {status}",
                    HttpUrlLog(&entry.href)
                );
                delta.unreadable.push(WebdavUnreadableEntry {
                    id,
                    href: entry.href,
                    status: entry.status,
                    failures: entry.failures,
                });
            }
            _ => {
                let etag = unquoted_etag(entry.props.getetag);
                delta.changed.push(WebdavSyncChange {
                    href: entry.href,
                    etag,
                });
            }
        }
    }

    delta
}

#[cfg(test)]
mod tests {
    use crate::{
        rfc4918::{GETETAG, typed::parse_multistatus_as},
        rfc6578::sync_collection::*,
    };

    #[test]
    fn body_carries_empty_token_on_initial_sync() {
        let body = sync_collection_body(None, &[GETETAG]);
        let xml = core::str::from_utf8(&body).unwrap();
        assert!(xml.contains("<D:sync-collection xmlns:D=\"DAV:\">"));
        assert!(xml.contains("<D:sync-token/><D:sync-level>1</D:sync-level>"));
        assert!(xml.contains("<D:prop><D:getetag/></D:prop>"));
        assert!(xml.ends_with("</D:sync-collection>"));
    }

    #[test]
    fn body_carries_the_given_token() {
        let body = sync_collection_body(Some("http://example.com/ns/sync/1234"), &[GETETAG]);
        let xml = core::str::from_utf8(&body).unwrap();
        assert!(xml.contains("<D:sync-token>http://example.com/ns/sync/1234</D:sync-token>"));
    }

    #[test]
    fn delta_sorts_changed_vanished_and_truncated_rows() {
        let xml = r#"<?xml version="1.0"?>
        <d:multistatus xmlns:d="DAV:">
          <d:response>
            <d:href>/dav/addressbooks/contacts/changed.vcf</d:href>
            <d:propstat>
              <d:prop><d:getetag>"etag-1"</d:getetag></d:prop>
              <d:status>HTTP/1.1 200 OK</d:status>
            </d:propstat>
          </d:response>
          <d:response>
            <d:href>/dav/addressbooks/contacts/removed.vcf</d:href>
            <d:status>HTTP/1.1 404 Not Found</d:status>
          </d:response>
          <d:response>
            <d:href>/dav/addressbooks/contacts/</d:href>
            <d:status>HTTP/1.1 507 Insufficient Storage</d:status>
          </d:response>
          <d:sync-token>http://example.com/ns/sync/1234</d:sync-token>
        </d:multistatus>"#;

        let delta = from_multistatus(
            parse_multistatus_as(xml).unwrap(),
            "/dav/addressbooks/contacts",
        );

        assert_eq!(delta.changed.len(), 1);
        assert_eq!(
            delta.changed[0].href,
            "/dav/addressbooks/contacts/changed.vcf"
        );
        assert_eq!(delta.changed[0].etag.as_deref(), Some("etag-1"));
        assert_eq!(delta.vanished, ["/dav/addressbooks/contacts/removed.vcf"]);
        assert_eq!(
            delta.sync_token.as_deref(),
            Some("http://example.com/ns/sync/1234")
        );
        assert!(delta.truncated);
    }

    #[test]
    fn delta_skips_the_collection_self_entry() {
        // NOTE: iCloud echoes the addressbook collection itself, as its own
        // path with no trailing slash.
        let xml = r#"<?xml version="1.0"?>
        <d:multistatus xmlns:d="DAV:">
          <d:response>
            <d:href>/17170244959/carddavhome/card</d:href>
            <d:propstat>
              <d:prop><d:getetag>"coll-etag"</d:getetag></d:prop>
              <d:status>HTTP/1.1 200 OK</d:status>
            </d:propstat>
          </d:response>
          <d:response>
            <d:href>/17170244959/carddavhome/card/5d18175a.vcf</d:href>
            <d:propstat>
              <d:prop><d:getetag>"etag-1"</d:getetag></d:prop>
              <d:status>HTTP/1.1 200 OK</d:status>
            </d:propstat>
          </d:response>
        </d:multistatus>"#;

        let delta = from_multistatus(
            parse_multistatus_as(xml).unwrap(),
            "/17170244959/carddavhome/card/",
        );

        assert_eq!(delta.changed.len(), 1);
        assert_eq!(
            delta.changed[0].href,
            "/17170244959/carddavhome/card/5d18175a.vcf"
        );
    }
}
