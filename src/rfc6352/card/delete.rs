//! # Delete card
//!
//! `delete-card` coroutine: `DELETE` a card by its resource name.
//!
//! Supports the optional `If-Match` precondition so callers can gate the
//! deletion on the last-known ETag (RFC 9110 §13.1.1).
//!
//! Not every server enforces it. Google CardDAV answers 204 and deletes the
//! card whatever the `If-Match` value, a garbage one included (verified
//! 2026-10-01). Against such a server the precondition guards nothing: a
//! caller that needs it there compares the current ETag itself first, at the
//! cost of one more request and of a race between the check and the write.
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "client")]
//! # fn main() {
//! use io_free::run::Run;
//! use io_webdav::{
//!     client::WebdavSession,
//!     rfc6352::card::delete::carddav_card_delete,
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
//! let delete = app.run(|io| {
//!     session.run(io, async |http, base, auth, ua| {
//!         carddav_card_delete(
//!             http, base, auth, ua,
//!             addressbook, "card-1.vcf", None,
//!         )
//!         .await
//!     })
//! });
//! delete.unwrap();
//! # }
//! # #[cfg(not(feature = "client"))]
//! # fn main() {}
//! ```

use alloc::vec::Vec;

use io_free::{io::Io, vocab::Yields};
use io_http::coroutine::HttpSend;
use secrecy::SecretString;
use url::Url;

use crate::{
    rfc4918::{
        delete::webdav_delete,
        send::{WebdavSendError, WebdavSendOk},
    },
    rfc6352::card::join_path,
};

/// Deletes the card `id`, the resource id as a listing returns it
/// (`CarddavCardRef::id`), gated on `if_match` when given.
pub async fn carddav_card_delete<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    addressbook_path: &str,
    id: &str,
    if_match: Option<&str>,
) -> Result<WebdavSendOk<Vec<u8>>, WebdavSendError> {
    let path = join_path(addressbook_path, id);
    webdav_delete(io, base_url, http_auth, user_agent, &path, if_match).await
}
