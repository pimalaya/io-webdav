//! # Create addressbook
//!
//! `create-addressbook` coroutine: extended `MKCOL` (RFC 5689) against the
//! addressbook home-set URL.
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "std")]
//! # fn main() {
//! use io_webdav::{
//!     client::{IO, WebdavClient, std::WebdavClientStd},
//!     rfc6352::addressbook::{
//!         CarddavAddressbook, create::carddav_addressbook_create,
//!     },
//! };
//! use url::Url;
//!
//! let base_url: Url = "https://dav.example.org/".parse().unwrap();
//! let opts = Default::default();
//! let mut client = WebdavClientStd::new(base_url.clone(), None, opts);
//!
//! let addressbook = CarddavAddressbook {
//!     id: "family".into(),
//!     ..Default::default()
//! };
//!
//! let home = "/dav/addressbooks/alice/";
//! let create = carddav_addressbook_create(
//!     IO, &base_url, None, "io-webdav", home, &addressbook,
//! );
//! client.run(create).unwrap();
//! # }
//! # #[cfg(not(feature = "std"))]
//! # fn main() {}
//! ```

use io_free::{io::Io, vocab::Yields};
use io_http::coroutine::HttpSend;
use secrecy::SecretString;
use url::Url;

use crate::{
    rfc4918::{mkcol::webdav_mkcol, send::WebdavSendError},
    rfc6352::addressbook::{ADDRESSBOOK, CarddavAddressbook, join_path, property_set},
};

/// Creates an addressbook collection at `home_set_path` joined with
/// `addressbook.id`.
pub async fn carddav_addressbook_create<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    home_set_path: &str,
    addressbook: &CarddavAddressbook,
) -> Result<(), WebdavSendError> {
    let path = join_path(home_set_path, &addressbook.id);
    let set = property_set(addressbook);
    let types = [ADDRESSBOOK];
    webdav_mkcol(io, base_url, http_auth, user_agent, &path, &types, &set).await
}
