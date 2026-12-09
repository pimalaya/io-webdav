//! # Update card
//!
//! `update-card` coroutine: PUT raw vCard bytes against an existing card.
//!
//! Supports the optional `If-Match` precondition so callers can gate the write
//! on the last-known ETag (RFC 9110 §13.1.1).
//!
//! Not every server enforces it. Google CardDAV answers 204 and applies the
//! write whatever the `If-Match` value, a garbage one included (verified
//! 2026-10-01). Against such a server the precondition guards nothing: a
//! caller that needs it there compares the current ETag itself first, at the
//! cost of one more request and of a race between the check and the write.
//!
//! A collection that already holds the card's `UID` under another resource
//! refuses the PUT with the `CARDDAV:no-uid-conflict` precondition (RFC 6352
//! §6.3.2), surfaced as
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
//!     rfc6352::card::update::carddav_card_update,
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
//! let addressbook = "/dav/addressbooks/alice/family/";
//! let vcard = b"BEGIN:VCARD\r\nEND:VCARD\r\n".to_vec();
//! let update = app.run(|io| {
//!     session.run(io, async |http, base, auth, ua| {
//!         carddav_card_update(
//!             http, base, auth, ua,
//!             addressbook, "card-1.vcf", vcard, Some("etag-1"),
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
    rfc4918::{
        id_from_location,
        put::{WebdavPutArgs, duplicate_uid, webdav_put},
        read_etag,
        send::{WebdavSendError, WebdavSendOk},
        sent_href,
    },
    rfc6352::card::join_path,
};

/// Replaces the card `id`, the resource id as a listing returns it
/// (`CarddavCardEntry::id`), with `vcard`, gated on `if_match` when given.
#[allow(clippy::too_many_arguments)]
pub async fn carddav_card_update<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    addressbook_path: &str,
    id: &str,
    vcard: Vec<u8>,
    if_match: Option<&str>,
) -> Result<CarddavCardUpdateOk, WebdavSendError> {
    let path = join_path(addressbook_path, id);
    let href = sent_href(base_url, &path);

    let put = webdav_put(
        io,
        WebdavPutArgs {
            base_url,
            http_auth,
            user_agent,
            path: &path,
            content_type: "text/vcard; charset=utf-8",
            body: vcard,
            if_match,
            if_none_match: None,
        },
    );

    let WebdavSendOk { response, .. } = put.await.map_err(duplicate_uid)?;
    let etag = read_etag(&response);
    let id = id_from_location(&href).unwrap_or_default();

    Ok(CarddavCardUpdateOk { id, href, etag })
}

/// Outcome of a successful [`carddav_card_update`].
#[derive(Clone, Debug)]
pub struct CarddavCardUpdateOk {
    /// Card resource id: the last segment of the request URL, read as a
    /// listing reads it.
    pub id: String,
    /// The request URL's path as sent, percent-encoding kept: the key for a
    /// store keeping the server's spelling, which [`id`](Self::id) may decode.
    pub href: String,
    /// Updated entity tag returned by the server, when present.
    pub etag: Option<String>,
}
