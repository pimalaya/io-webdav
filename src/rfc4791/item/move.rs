//! # Move item
//!
//! `move-item` coroutine: moves a calendar item into another calendar of the
//! same server with `MOVE` (RFC 4918 §9.9), keeping its resource id.
//!
//! The server moves the resource itself, so its `UID` never lives in two
//! places at once: a server keeping one `UID` per account (Fastmail) refuses a
//! create of the item in the target while the source still holds it, never
//! this. `Overwrite: F` refuses to replace a resource already at the target,
//! and the optional `If-Match` gates the move on the last-known ETag of the
//! source (RFC 9110 §13.1.1). A target refusing the `UID` with the
//! `CALDAV:no-uid-conflict` precondition (RFC 4791 §5.3.2) surfaces as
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
//!     rfc4791::item::r#move::caldav_item_move,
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
//! let target = "/dav/calendars/alice/home/";
//! let r#move = app.run(|io| {
//!     session.run(io, async |http, base, auth, ua| {
//!         caldav_item_move(
//!             http, base, auth, ua,
//!             calendar, "event-1.ics", target, None,
//!         )
//!         .await
//!     })
//! });
//! println!("{}", r#move.unwrap().href);
//! # }
//! # #[cfg(not(feature = "client"))]
//! # fn main() {}
//! ```

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use io_free::{io::Io, vocab::Yields};
use io_http::coroutine::HttpSend;
use secrecy::SecretString;
use url::Url;

use crate::{
    rfc4791::item::join_path,
    rfc4918::{
        id_from_location,
        put::duplicate_uid,
        read_etag,
        request::WebdavRequest,
        send::{WebdavSendError, WebdavSendOk, check_members, webdav_send},
        sent_href,
    },
};

/// Moves `<calendar_path>/<id>` to `<target_path>/<id>`. `id` is the
/// resource id, as a listing returns it (`CaldavItemRef::id`), the same on
/// both sides.
///
/// The `Destination` is an absolute URL, which RFC 2518 required and every
/// server takes, where RFC 4918 also allows a path.
#[allow(clippy::too_many_arguments)]
pub async fn caldav_item_move<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    calendar_path: &str,
    id: &str,
    target_path: &str,
    if_match: Option<&str>,
) -> Result<CaldavItemMoveOk, WebdavSendError> {
    let path = join_path(calendar_path, id);
    let target = join_path(target_path, id);
    let href = sent_href(base_url, &target);
    let destination = base_url.join(&target).map_or(target, |url| url.to_string());

    let mut request = WebdavRequest::r#move(base_url, http_auth, user_agent, &path)
        .destination(&destination)
        .overwrite(false);

    if let Some(etag) = if_match {
        request = request.if_match(etag);
    }

    let ok = webdav_send(io, request.body(Vec::new()))
        .await
        .map_err(duplicate_uid)?;

    let WebdavSendOk { response, .. } = check_members(ok)?;
    let etag = read_etag(&response);
    let id = id_from_location(&href).unwrap_or_default();

    Ok(CaldavItemMoveOk { id, href, etag })
}

/// Outcome of a successful [`caldav_item_move`].
#[derive(Clone, Debug)]
pub struct CaldavItemMoveOk {
    /// Item resource id in the target calendar, the source's own: the last
    /// segment of the `Destination` URL, read as a listing reads it.
    pub id: String,
    /// The `Destination` URL's path as sent: the key for a store keeping the
    /// server's spelling, which [`id`](Self::id) may decode.
    pub href: String,
    /// Entity tag of the moved item, when the server returns one: most do not,
    /// and a reader of the target learns it from its next listing.
    pub etag: Option<String>,
}
