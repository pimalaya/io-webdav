//! # Read item
//!
//! `read-item` coroutine: GET a calendar item by its resource name.
//!
//! Stays byte-oriented: returns raw iCalendar bytes plus the response's `ETag`,
//! leaving the parse to ical upstream.
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "client")]
//! # fn main() {
//! use io_free::run::Run;
//! use io_webdav::{
//!     client::WebdavSession,
//!     rfc4791::item::read::caldav_item_read,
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
//!         caldav_item_read(
//!             http, base, auth, ua,
//!             calendar, "event-1.ics",
//!         )
//!         .await
//!     })
//! });
//! let item = coroutine.unwrap();
//! println!("{} bytes, etag {:?}", item.data.len(), item.etag);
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
        get::webdav_get,
        read_etag,
        send::{WebdavSendError, WebdavSendOk},
    },
};

/// Reads the calendar item `id`, the resource id as a listing returns it
/// (`CaldavItemEntry::id`).
pub async fn caldav_item_read<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    calendar_path: &str,
    id: &str,
) -> Result<CaldavItemBody, WebdavSendError> {
    let path = join_path(calendar_path, id);
    let WebdavSendOk { response, body } =
        webdav_get(io, base_url, http_auth, user_agent, &path).await?;
    let etag = read_etag(&response);

    Ok(CaldavItemBody { data: body, etag })
}

/// Item body plus optional ETag returned by [`caldav_item_read`].
#[derive(Clone, Debug)]
pub struct CaldavItemBody {
    /// Raw iCalendar bytes.
    pub data: Vec<u8>,
    /// Entity tag (RFC 9110 §8.8.3), without surrounding quotes.
    pub etag: Option<String>,
}
