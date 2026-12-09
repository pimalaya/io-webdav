//! # Read card
//!
//! `read-card` coroutine: GET a card by its resource name.
//!
//! Stays byte-oriented: returns raw vCard bytes plus the response's ETag,
//! leaving the parse to vcard upstream.
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "client")]
//! # fn main() {
//! use io_free::run::Run;
//! use io_webdav::{
//!     client::WebdavSession,
//!     rfc6352::card::read::carddav_card_read,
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
//! let coroutine = app.run(|io| {
//!     session.run(io, async |http, base, auth, ua| {
//!         carddav_card_read(
//!             http, base, auth, ua,
//!             addressbook, "card-1.vcf",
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
    rfc4918::{
        get::webdav_get,
        read_etag,
        send::{WebdavSendError, WebdavSendOk},
    },
    rfc6352::card::join_path,
};

/// Reads the card `id`, the resource id as a listing returns it
/// (`CarddavCardEntry::id`).
pub async fn carddav_card_read<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    addressbook_path: &str,
    id: &str,
) -> Result<CarddavCardBody, WebdavSendError> {
    let path = join_path(addressbook_path, id);
    let WebdavSendOk { response, body } =
        webdav_get(io, base_url, http_auth, user_agent, &path).await?;
    let etag = read_etag(&response);

    Ok(CarddavCardBody { data: body, etag })
}

/// Card body plus optional ETag returned by [`carddav_card_read`].
#[derive(Clone, Debug)]
pub struct CarddavCardBody {
    /// Raw vCard bytes.
    pub data: Vec<u8>,
    /// Entity tag (RFC 9110 §8.8.3), without surrounding quotes.
    pub etag: Option<String>,
}
