//! # Create item
//!
//! `create-item` coroutine: PUT raw iCalendar bytes against `<calendar>/<id>`.
//!
//! The `id` is the resource name, used verbatim apart from the bytes a path
//! segment cannot hold raw, which are percent-encoded. io-webdav never appends
//! a file extension, so the caller owns the whole name.
//!
//! The returned [`CaldavItemCreateOk::id`] is that name, or the server's own
//! when it relocates the resource and reports it in a `Location` header.
//! Either way it is what read, update and delete address.
//!
//! Uses `If-None-Match: *` so the server rejects the PUT when a resource with
//! the same id already exists (RFC 4791 §5.3.2).
//!
//! A collection that already holds the item's `UID` refuses the PUT with the
//! `CALDAV:no-uid-conflict` precondition of the same section, surfaced as
//! [`DuplicateUid`](crate::rfc4918::send::WebdavSendError::DuplicateUid)
//! rather than as an opaque conflict.
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "client")]
//! # fn main() {
//! use io_free::run::Run;
//! use io_webdav::{
//!     client::WebdavSession,
//!     rfc4791::item::create::caldav_item_create,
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
//! let create = app.run(|io| {
//!     session.run(io, async |http, base, auth, ua| {
//!         caldav_item_create(
//!             http, base, auth, ua,
//!             calendar, "event-1.ics", ical,
//!         )
//!         .await
//!     })
//! });
//! println!("{}", create.unwrap().id);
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

/// Creates the calendar item `<calendar_path>/<id>` holding `ical`, refused
/// when a resource already holds that id.
pub async fn caldav_item_create<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    calendar_path: &str,
    id: &str,
    ical: Vec<u8>,
) -> Result<CaldavItemCreateOk, WebdavSendError> {
    let path = join_path(calendar_path, id);
    let sent = sent_href(base_url, &path);

    let put = webdav_put(
        io,
        WebdavPutArgs {
            base_url,
            http_auth,
            user_agent,
            path: &path,
            content_type: "text/calendar; charset=utf-8",
            body: ical,
            if_match: None,
            if_none_match: Some("*"),
        },
    );

    let WebdavSendOk { response, .. } = put.await.map_err(duplicate_uid)?;
    let etag = read_etag(&response);

    let href = match response.header("location") {
        Some(location) if id_from_location(location).is_some() => location.into(),
        _ => sent,
    };

    let id = id_from_location(&href).unwrap_or_default();
    Ok(CaldavItemCreateOk { id, href, etag })
}

/// Outcome of a successful [`caldav_item_create`].
#[derive(Clone, Debug)]
pub struct CaldavItemCreateOk {
    /// Item resource id: the `Location` header's last path segment when the
    /// server returns one (its own name for the resource), otherwise the last
    /// segment of the request URL; either read as a listing reads it.
    pub id: String,
    /// The `Location` header as served when it names the resource, else the
    /// request URL's path: the key for a store keeping the server's spelling.
    pub href: String,
    /// Entity tag returned by the server, when present.
    pub etag: Option<String>,
}
