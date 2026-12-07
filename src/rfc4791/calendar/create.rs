//! # Create calendar
//!
//! `create-calendar` coroutine: `MKCALENDAR` (RFC 4791 §5.3.1) against the
//! calendar home-set URL.
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "std")]
//! # fn main() {
//! use io_webdav::{
//!     client::{IO, WebdavClient, std::WebdavClientStd},
//!     rfc4791::calendar::{CaldavCalendar, create::caldav_calendar_create},
//! };
//! use url::Url;
//!
//! let base_url: Url = "https://dav.example.org/".parse().unwrap();
//! let opts = Default::default();
//! let mut client = WebdavClientStd::new(base_url.clone(), None, opts);
//!
//! let calendar = CaldavCalendar {
//!     id: "work".into(),
//!     ..Default::default()
//! };
//!
//! let home = "/dav/calendars/alice/";
//! let create = caldav_calendar_create(
//!     IO, &base_url, None, "io-webdav", home, &calendar,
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
    rfc4791::calendar::{CaldavCalendar, join_path, mkcalendar_body, property_set},
    rfc4918::{
        request::WebdavRequest,
        send::{WebdavSendError, webdav_send},
    },
};

/// Creates a calendar collection at `home_set_path` joined with
/// `calendar.id`.
pub async fn caldav_calendar_create<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    home_set_path: &str,
    calendar: &CaldavCalendar,
) -> Result<(), WebdavSendError> {
    let path = join_path(home_set_path, &calendar.id);
    let set = property_set(calendar);
    let request = WebdavRequest::new(base_url, http_auth, user_agent, "MKCALENDAR", &path)
        .content_type_xml()
        .body(mkcalendar_body(&set));

    webdav_send(io, request).await?;
    Ok(())
}
