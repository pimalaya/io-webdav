//! # Delete addressbook
//!
//! `delete-addressbook` coroutine: `DELETE` against an addressbook collection.
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "client")]
//! # fn main() {
//! use io_free::run::Run;
//! use io_webdav::{
//!     client::WebdavSession,
//!     rfc6352::addressbook::delete::carddav_addressbook_delete,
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
//! let home = "/dav/addressbooks/alice/";
//! let delete = app.run(|io| {
//!     session.run(io, async |http, base, auth, ua| {
//!         carddav_addressbook_delete(
//!             http, base, auth, ua,
//!             home, "family",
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
    rfc6352::addressbook::join_path,
};

/// Deletes the addressbook collection `addressbook_id` under
/// `home_set_path`.
pub async fn carddav_addressbook_delete<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    home_set_path: &str,
    addressbook_id: &str,
) -> Result<WebdavSendOk<Vec<u8>>, WebdavSendError> {
    let path = join_path(home_set_path, addressbook_id);
    webdav_delete(io, base_url, http_auth, user_agent, &path, None).await
}
