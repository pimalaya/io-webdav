//! # Update addressbook
//!
//! `update-addressbook` coroutine: `PROPPATCH` against an addressbook
//! collection.
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "std")]
//! # fn main() {
//! use io_webdav::{
//!     client::{IO, WebdavClient, std::WebdavClientStd},
//!     rfc6352::addressbook::{
//!         CarddavAddressbookPatch, update::carddav_addressbook_update,
//!     },
//! };
//! use url::Url;
//!
//! let base_url: Url = "https://dav.example.org/".parse().unwrap();
//! let opts = Default::default();
//! let mut client = WebdavClientStd::new(base_url.clone(), None, opts);
//!
//! let patch = CarddavAddressbookPatch {
//!     id: "family".into(),
//!     display_name: Some(Some("Family".into())),
//!     ..Default::default()
//! };
//!
//! let home = "/dav/addressbooks/alice/";
//! let update = carddav_addressbook_update(
//!     IO, &base_url, None, "io-webdav", home, &patch,
//! );
//! println!("{:?}", client.run(update).unwrap().multistatus);
//! # }
//! # #[cfg(not(feature = "std"))]
//! # fn main() {}
//! ```

use io_free::{io::Io, vocab::Yields};
use io_http::coroutine::HttpSend;
use secrecy::SecretString;
use url::Url;

use crate::{
    rfc4918::{
        proppatch::{WebdavProppatchOk, webdav_proppatch},
        send::WebdavSendError,
    },
    rfc6352::addressbook::{CarddavAddressbookPatch, join_path, property_updates},
};

/// Updates the properties of the addressbook `patch.id` under
/// `home_set_path`: sets the ones `patch` carries a value for, removes the
/// ones it clears.
pub async fn carddav_addressbook_update<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    home_set_path: &str,
    patch: &CarddavAddressbookPatch,
) -> Result<WebdavProppatchOk, WebdavSendError> {
    let path = join_path(home_set_path, &patch.id);
    let (set, remove) = property_updates(patch);
    webdav_proppatch(io, base_url, http_auth, user_agent, &path, &set, &remove).await
}
