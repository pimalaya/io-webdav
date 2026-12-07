//! # Delete calendar
//!
//! `delete-calendar` coroutine: `DELETE` against a calendar collection.
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "std")]
//! # fn main() {
//! use io_webdav::{
//!     client::{IO, WebdavClient, std::WebdavClientStd},
//!     rfc4791::calendar::delete::caldav_calendar_delete,
//! };
//! use url::Url;
//!
//! let base_url: Url = "https://dav.example.org/".parse().unwrap();
//! let opts = Default::default();
//! let mut client = WebdavClientStd::new(base_url.clone(), None, opts);
//!
//! let home = "/dav/calendars/alice/";
//! let coroutine = caldav_calendar_delete(
//!     IO, &base_url, None, "io-webdav", home, "work",
//! );
//! client.run(coroutine).unwrap();
//! # }
//! # #[cfg(not(feature = "std"))]
//! # fn main() {}
//! ```

use alloc::vec::Vec;

use io_free::{io::Io, vocab::Yields};
use io_http::coroutine::HttpSend;
use secrecy::SecretString;
use url::Url;

use crate::{
    rfc4791::calendar::join_path,
    rfc4918::{
        delete::webdav_delete,
        send::{WebdavSendError, WebdavSendOk},
    },
};

/// Deletes the calendar collection `calendar_id` under `home_set_path`.
pub async fn caldav_calendar_delete<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    home_set_path: &str,
    calendar_id: &str,
) -> Result<WebdavSendOk<Vec<u8>>, WebdavSendError> {
    let path = join_path(home_set_path, calendar_id);
    webdav_delete(io, base_url, http_auth, user_agent, &path, None).await
}
