//! # Create addressbook
//!
//! `create-addressbook` coroutine: extended `MKCOL` (RFC 5689) against the
//! addressbook home-set URL.
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "client")]
//! # fn main() {
//! use io_free::run::Run;
//! use io_webdav::{
//!     client::WebdavSession,
//!     rfc6352::addressbook::{
//!         CarddavAddressbook, create::carddav_addressbook_create,
//!     },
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
//! let addressbook = CarddavAddressbook {
//!     id: "family".into(),
//!     ..Default::default()
//! };
//!
//! let home = "/dav/addressbooks/alice/";
//! let create = app.run(|io| {
//!     session.run(io, async |http, base, auth, ua| {
//!         carddav_addressbook_create(
//!             http, base, auth, ua,
//!             home, &addressbook,
//!         )
//!         .await
//!     })
//! });
//! create.unwrap();
//! # }
//! # #[cfg(not(feature = "client"))]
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
