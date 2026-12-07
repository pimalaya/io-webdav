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
//! # #[cfg(feature = "std")]
//! # fn main() {
//! use io_webdav::{
//!     client::{IO, WebdavClient, std::WebdavClientStd},
//!     rfc6352::card::read::carddav_card_read,
//! };
//! use url::Url;
//!
//! let base_url: Url = "https://dav.example.org/".parse().unwrap();
//! let opts = Default::default();
//! let mut client = WebdavClientStd::new(base_url.clone(), None, opts);
//!
//! let addressbook = "/dav/addressbooks/alice/family/";
//! let coroutine = carddav_card_read(
//!     IO, &base_url, None, "io-webdav", addressbook, "card-1.vcf",
//! );
//! let item = client.run(coroutine).unwrap();
//! println!("{} bytes, etag {:?}", item.data.len(), item.etag);
//! # }
//! # #[cfg(not(feature = "std"))]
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
