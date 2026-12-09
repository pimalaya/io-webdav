//! # Enumerate items
//!
//! `enum-items` coroutine: REPORT `calendar-query` requesting ETags only,
//! against a calendar collection.
//!
//! Enumerates the full item spine (id plus ETag) without downloading any
//! iCalendar body; bodies are then batch-fetched with
//! [`caldav_item_multiget`].
//!
//! A 507 row flags the listing truncated, so a partial spine is never taken
//! for the whole calendar.
//!
//! [`caldav_item_multiget`]: crate::rfc4791::item::multiget::caldav_item_multiget
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "client")]
//! # fn main() {
//! use io_free::run::Run;
//! use io_webdav::{
//!     client::WebdavSession,
//!     rfc4791::item::enumerate::caldav_item_enum,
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
//! let calendar = "/dav/calendars/alice/work/";
//! let coroutine = app.run(|io| {
//!     session.run(io, async |http, base, auth, ua| {
//!         caldav_item_enum(http, base, auth, ua, calendar, "VEVENT").await
//!     })
//! });
//! let refs = coroutine.unwrap();
//! println!("{} items, truncated: {}", refs.refs.len(), refs.truncated);
//! # }
//! # #[cfg(not(feature = "client"))]
//! # fn main() {}
//! ```

use alloc::collections::BTreeSet;

use io_free::{io::Io, vocab::Yields};
use io_http::coroutine::HttpSend;
use secrecy::SecretString;
use url::Url;

use crate::{
    rfc4791::{calendar::calendar_query_body, item::CaldavItemRef},
    rfc4918::{
        GETETAG, WebdavEtagProps, WebdavProperty,
        report::webdav_report,
        send::WebdavSendError,
        typed::{WebdavMultistatusOf, WebdavResponseOf},
        unquoted_etag,
    },
};

const ENUM_PROPS: &[WebdavProperty] = &[GETETAG];

/// Successful terminal output of [`caldav_item_enum`].
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CaldavItemEnumOk {
    /// The enumerated item references (id plus ETag, no body).
    pub refs: BTreeSet<CaldavItemRef>,
    /// Whether the server truncated the listing with a 507 row (RFC 6578
    /// §3.6), in which case [`refs`](Self::refs) is a part of the calendar
    /// and not the whole of it.
    ///
    /// A full enumeration is how removals are detected without a sync token, so
    /// a consumer taking a truncated one for a complete snapshot reads the
    /// missing members as deletions.
    pub truncated: bool,
}

/// Enumerates the item references (id plus ETag, no body) inside the
/// calendar `calendar_path` with a REPORT `calendar-query`, `comp_filter`
/// being the optional VCALENDAR child filter, an empty string enumerating
/// every component type.
pub async fn caldav_item_enum<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    calendar_path: &str,
    comp_filter: &str,
) -> Result<CaldavItemEnumOk, WebdavSendError> {
    let body = calendar_query_body(ENUM_PROPS, comp_filter);
    let multistatus: WebdavMultistatusOf<WebdavEtagProps> =
        webdav_report(io, base_url, http_auth, user_agent, calendar_path, 1, body).await?;

    let truncated = multistatus
        .responses
        .iter()
        .any(|entry| entry.status == Some(507));

    let refs = multistatus
        .responses
        .into_iter()
        .filter_map(from_response)
        .collect();

    Ok(CaldavItemEnumOk { refs, truncated })
}

/// The item a response names, `None` for a response naming no item.
///
/// An item href never ends in a slash, but some servers (iCloud) echo the
/// calendar itself, which would otherwise enter the spine as a bogus item
/// named after the collection.
fn from_response(response: WebdavResponseOf<WebdavEtagProps>) -> Option<CaldavItemRef> {
    if response.href.ends_with('/') {
        return None;
    }

    let id = response.id();
    if id.is_empty() {
        return None;
    }

    Some(CaldavItemRef {
        id: id.into_owned(),
        href: response.href,
        etag: unquoted_etag(response.props.getetag),
    })
}
