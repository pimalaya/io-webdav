//! # Multiget items
//!
//! `multiget-items` coroutine: REPORT `calendar-multiget` against a calendar
//! collection (RFC 4791 §7.9).
//!
//! Fetches a batch of item bodies by resource name in a single round-trip,
//! instead of one GET per item. Stays byte-oriented: the iCalendar payload is
//! returned as raw bytes.
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "client")]
//! # fn main() {
//! use io_free::run::Run;
//! use io_webdav::{
//!     client::WebdavSession,
//!     rfc4791::item::multiget::caldav_item_multiget,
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
//! let ids = ["event-1.ics", "event-2.ics"];
//! let multiget = app.run(|io| {
//!     session.run(io, async |http, base, auth, ua| {
//!         caldav_item_multiget(http, base, auth, ua, calendar, &ids).await
//!     })
//! });
//! println!("{} items", multiget.unwrap().items.len());
//! # }
//! # #[cfg(not(feature = "client"))]
//! # fn main() {}
//! ```

use alloc::{string::String, vec::Vec};

use io_free::{io::Io, vocab::Yields};
use io_http::coroutine::HttpSend;
use secrecy::SecretString;
use url::Url;

use crate::{
    rfc4791::{
        calendar::calendar_multiget_body,
        item::{CaldavItemEntry, CaldavItemProps, ITEM_PROPS, item_from_response, join_path},
    },
    rfc4918::{
        report::webdav_report,
        send::WebdavSendError,
        typed::{WebdavMultistatusOf, WebdavUnreadableEntry},
    },
};

/// Successful terminal output of [`caldav_item_multiget`].
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CaldavItemMultigetOk {
    /// The fetched items, in the order met.
    pub items: Vec<CaldavItemEntry>,
    /// The items that came without their data (a 404 for a missing id), in
    /// the order met.
    pub unreadable: Vec<WebdavUnreadableEntry>,
}

/// Batch-fetches the calendar items `ids` (resource ids, as a listing returns
/// them) inside `calendar_path` with a REPORT `calendar-multiget`. The
/// `Depth` header is pinned to 0: RFC 4791 §7.9 only defines the report for
/// that value.
pub async fn caldav_item_multiget<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    calendar_path: &str,
    ids: &[&str],
) -> Result<CaldavItemMultigetOk, WebdavSendError> {
    let hrefs: Vec<String> = ids.iter().map(|id| join_path(calendar_path, id)).collect();
    let body = calendar_multiget_body(&hrefs, ITEM_PROPS);
    let multistatus: WebdavMultistatusOf<CaldavItemProps> =
        webdav_report(io, base_url, http_auth, user_agent, calendar_path, 0, body).await?;

    let mut items = Vec::new();
    let mut unreadable = Vec::new();

    for response in multistatus.responses {
        match item_from_response(response) {
            Some(Ok(item)) => items.push(item),
            Some(Err(entry)) => unreadable.push(entry),
            None => {}
        }
    }

    Ok(CaldavItemMultigetOk { items, unreadable })
}
