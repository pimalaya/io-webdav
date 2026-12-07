//! # Delete item
//!
//! `delete-item` coroutine: `DELETE` a calendar item by its resource name.
//!
//! Supports the optional `If-Match` precondition so callers can gate the
//! deletion on the last-known ETag (RFC 9110 §13.1.1).
//!
//! Not every server enforces it. Google CalDAV answers 204 and deletes the
//! item whatever the `If-Match` value, a garbage one included (verified
//! 2026-10-01). Against such a server the precondition guards nothing: a
//! caller that needs it there compares the current ETag itself first, at the
//! cost of one more request and of a race between the check and the write.
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "std")]
//! # fn main() {
//! use io_webdav::{
//!     client::{IO, WebdavClient, std::WebdavClientStd},
//!     rfc4791::item::delete::caldav_item_delete,
//! };
//! use url::Url;
//!
//! let base_url: Url = "https://dav.example.org/".parse().unwrap();
//! let opts = Default::default();
//! let mut client = WebdavClientStd::new(base_url.clone(), None, opts);
//!
//! let calendar = "/dav/calendars/alice/work/";
//! let delete = caldav_item_delete(
//!     IO, &base_url, None, "io-webdav", calendar, "event-1.ics", None,
//! );
//! client.run(delete).unwrap();
//! # }
//! # #[cfg(not(feature = "std"))]
//! # fn main() {}
//! ```

use alloc::vec::Vec;

use io_free::{io::Io, vocab::Yields};
use io_http::coroutine::HttpSend;
use secrecy::SecretString;
use url::Url;

use crate::{
    rfc4791::item::join_path,
    rfc4918::{
        delete::webdav_delete,
        send::{WebdavSendError, WebdavSendOk},
    },
};

/// Deletes the calendar item `id`, the resource id as a listing returns it
/// (`CaldavItemRef::id`), gated on `if_match` when given.
pub async fn caldav_item_delete<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    calendar_path: &str,
    id: &str,
    if_match: Option<&str>,
) -> Result<WebdavSendOk<Vec<u8>>, WebdavSendError> {
    let path = join_path(calendar_path, id);
    webdav_delete(io, base_url, http_auth, user_agent, &path, if_match).await
}
