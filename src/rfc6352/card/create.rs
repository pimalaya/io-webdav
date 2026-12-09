//! # Create card
//!
//! `create-card` coroutine: PUT raw vCard bytes against `<addressbook>/<id>`.
//!
//! The `id` is the resource name, used verbatim apart from the bytes a path
//! segment cannot hold raw, which are percent-encoded. io-webdav never appends
//! a file extension, so the caller owns the whole name.
//!
//! The returned [`CarddavCardCreateOk::id`] is that name, or the server's own
//! when it relocates the resource and reports it in a `Location` header.
//! Either way it is what read, update and delete address.
//!
//! Uses `If-None-Match: *` so the server rejects the PUT when a resource with
//! the same id already exists.
//!
//! A collection that already holds the card's `UID` refuses the PUT with the
//! `CARDDAV:no-uid-conflict` precondition (RFC 6352 §6.3.2), surfaced as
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
//!     rfc6352::card::create::carddav_card_create,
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
//! let create = app.run(|io| {
//!     session.run(io, async |http, base, auth, ua| {
//!         carddav_card_create(
//!             http, base, auth, ua,
//!             addressbook, "card-1.vcf", vcard,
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
    rfc4918::{
        id_from_location,
        put::{WebdavPutArgs, duplicate_uid, webdav_put},
        read_etag,
        send::{WebdavSendError, WebdavSendOk},
        sent_href,
    },
    rfc6352::card::join_path,
};

/// Creates the card `<addressbook_path>/<id>` holding `vcard`, refused
/// when a resource already holds that id.
pub async fn carddav_card_create<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    addressbook_path: &str,
    id: &str,
    vcard: Vec<u8>,
) -> Result<CarddavCardCreateOk, WebdavSendError> {
    let path = join_path(addressbook_path, id);
    let sent = sent_href(base_url, &path);

    let put = webdav_put(
        io,
        WebdavPutArgs {
            base_url,
            http_auth,
            user_agent,
            path: &path,
            content_type: "text/vcard; charset=utf-8",
            body: vcard,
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
    Ok(CarddavCardCreateOk { id, href, etag })
}

/// Outcome of a successful [`carddav_card_create`].
#[derive(Clone, Debug)]
pub struct CarddavCardCreateOk {
    /// Card resource id: the `Location` header's last path segment when the
    /// server returns one (its own name for the resource), otherwise the last
    /// segment of the request URL; either read as a listing reads it.
    pub id: String,
    /// The `Location` header as served when it names the resource, else the
    /// request URL's path: the key for a store keeping the server's spelling.
    pub href: String,
    /// Entity tag returned by the server, when present.
    pub etag: Option<String>,
}
