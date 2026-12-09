//! # Update item
//!
//! `update-item` coroutine: PUT raw iCalendar bytes against an existing
//! calendar item.
//!
//! Supports the optional `If-Match` precondition so callers can gate the write
//! on the last-known ETag (RFC 9110 §13.1.1).
//!
//! A collection that already holds the item's `UID` under another resource
//! refuses the PUT with the `CALDAV:no-uid-conflict` precondition (RFC 4791
//! §5.3.2), surfaced as
//! [`DuplicateUid`](crate::rfc4918::send::WebdavSendError::DuplicateUid).
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "client")]
//! # fn main() {
//! use io_free::run::Run;
//! use io_webdav::{
//!     client::WebdavSession,
//!     rfc4791::item::update::caldav_item_update,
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
//! let ical = b"BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n".to_vec();
//! let update = app.run(|io| {
//!     session.run(io, async |http, base, auth, ua| {
//!         caldav_item_update(
//!             http, base, auth, ua,
//!             calendar, "event-1.ics", ical, Some("etag-1"),
//!         )
//!         .await
//!     })
//! });
//! println!("{:?}", update.unwrap().etag);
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
    rfc4791::item::join_path,
    rfc4918::{
        id_from_location,
        put::{WebdavPutArgs, duplicate_uid, webdav_put},
        read_etag,
        send::{WebdavSendError, WebdavSendOk},
        sent_href,
    },
};

/// Replaces the calendar item `id`, the resource id as a listing returns it
/// (`CaldavItemEntry::id`), with `ical`, gated on `if_match` when given.
#[allow(clippy::too_many_arguments)]
pub async fn caldav_item_update<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    calendar_path: &str,
    id: &str,
    ical: Vec<u8>,
    if_match: Option<&str>,
) -> Result<CaldavItemUpdateOk, WebdavSendError> {
    let path = join_path(calendar_path, id);
    let href = sent_href(base_url, &path);

    let put = webdav_put(
        io,
        WebdavPutArgs {
            base_url,
            http_auth,
            user_agent,
            path: &path,
            content_type: "text/calendar; charset=utf-8",
            body: ical,
            if_match,
            if_none_match: None,
        },
    );

    let WebdavSendOk { response, .. } = put.await.map_err(duplicate_uid)?;
    let etag = read_etag(&response);
    let id = id_from_location(&href).unwrap_or_default();

    Ok(CaldavItemUpdateOk { id, href, etag })
}

/// Outcome of a successful [`caldav_item_update`].
#[derive(Clone, Debug)]
pub struct CaldavItemUpdateOk {
    /// Item resource id: the last segment of the request URL, read as a
    /// listing reads it.
    pub id: String,
    /// The request URL's path as sent, percent-encoding kept: the key for a
    /// store keeping the server's spelling, which [`id`](Self::id) may decode.
    pub href: String,
    /// Updated entity tag returned by the server, when present.
    pub etag: Option<String>,
}
