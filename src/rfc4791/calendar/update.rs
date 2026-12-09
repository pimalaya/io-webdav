//! # Update calendar
//!
//! `update-calendar` coroutine: `PROPPATCH` against a calendar collection.
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "client")]
//! # fn main() {
//! use io_free::run::Run;
//! use io_webdav::{
//!     client::WebdavSession,
//!     rfc4791::calendar::{
//!         CaldavCalendarPatch, update::caldav_calendar_update,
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
//! let patch = CaldavCalendarPatch {
//!     id: "work".into(),
//!     display_name: Some(Some("Work".into())),
//!     ..Default::default()
//! };
//!
//! let home = "/dav/calendars/alice/";
//! let update = app.run(|io| {
//!     session.run(io, async |http, base, auth, ua| {
//!         caldav_calendar_update(http, base, auth, ua, home, &patch).await
//!     })
//! });
//! println!("{:?}", update.unwrap().multistatus);
//! # }
//! # #[cfg(not(feature = "client"))]
//! # fn main() {}
//! ```

use io_free::{io::Io, vocab::Yields};
use io_http::coroutine::HttpSend;
use secrecy::SecretString;
use url::Url;

use crate::{
    rfc4791::calendar::{CaldavCalendarPatch, join_path, property_updates},
    rfc4918::{
        proppatch::{WebdavProppatchOk, webdav_proppatch},
        send::WebdavSendError,
    },
};

/// Updates the properties of the calendar `patch.id` under `home_set_path`:
/// sets the ones `patch` carries a value for, removes the ones it clears.
pub async fn caldav_calendar_update<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    home_set_path: &str,
    patch: &CaldavCalendarPatch,
) -> Result<WebdavProppatchOk, WebdavSendError> {
    let path = join_path(home_set_path, &patch.id);
    let (set, remove) = property_updates(patch);
    webdav_proppatch(io, base_url, http_auth, user_agent, &path, &set, &remove).await
}
