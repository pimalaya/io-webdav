//! # List items
//!
//! `list-items` coroutine: REPORT `calendar-query` against a calendar
//! collection.
//!
//! Stays byte-oriented: the iCalendar payload is returned as raw bytes and
//! parsed upstream (ical).
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "client")]
//! # fn main() {
//! use io_free::run::Run;
//! use io_webdav::{
//!     client::WebdavSession,
//!     rfc4791::item::list::caldav_item_list,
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
//!         caldav_item_list(http, base, auth, ua, calendar, "VEVENT").await
//!     })
//! });
//! let list = coroutine.unwrap();
//! println!("{} items", list.items.len());
//! # }
//! # #[cfg(not(feature = "client"))]
//! # fn main() {}
//! ```

use alloc::{collections::BTreeSet, vec::Vec};

use io_free::{io::Io, vocab::Yields};
use io_http::coroutine::HttpSend;
use secrecy::SecretString;
use url::Url;

use crate::{
    rfc4791::{
        calendar::calendar_query_body,
        item::{CaldavItemEntry, CaldavItemProps, ITEM_PROPS, item_from_response},
    },
    rfc4918::{
        report::webdav_report,
        send::WebdavSendError,
        typed::{WebdavMultistatusOf, WebdavUnreadableEntry},
    },
};

/// Successful terminal output of [`caldav_item_list`].
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CaldavItemListOk {
    /// The matching items.
    pub items: BTreeSet<CaldavItemEntry>,
    /// Whether the server truncated the result with a 507 row (RFC 6578
    /// §3.6), in which case [`items`](Self::items) is not every match.
    ///
    /// The row names the collection itself, which the self-entry skip would
    /// otherwise discard, so a partial listing would read as complete.
    pub truncated: bool,
    /// The items that came without their data, in the order met.
    pub unreadable: Vec<WebdavUnreadableEntry>,
}

/// Lists the items inside the calendar `calendar_path` with a REPORT
/// `calendar-query`, `comp_filter` being the optional VCALENDAR child filter,
/// an empty string listing every component type.
pub async fn caldav_item_list<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    calendar_path: &str,
    comp_filter: &str,
) -> Result<CaldavItemListOk, WebdavSendError> {
    let body = calendar_query_body(ITEM_PROPS, comp_filter);
    let multistatus: WebdavMultistatusOf<CaldavItemProps> =
        webdav_report(io, base_url, http_auth, user_agent, calendar_path, 1, body).await?;

    let truncated = multistatus
        .responses
        .iter()
        .any(|entry| entry.status == Some(507));

    let mut items = BTreeSet::new();
    let mut unreadable = Vec::new();

    for response in multistatus.responses {
        match item_from_response(response) {
            Some(Ok(item)) => {
                items.insert(item);
            }
            Some(Err(entry)) => unreadable.push(entry),
            None => {}
        }
    }

    Ok(CaldavItemListOk {
        items,
        truncated,
        unreadable,
    })
}
