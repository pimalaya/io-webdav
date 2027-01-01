//! # Create calendar
//!
//! `create-calendar` coroutine: `MKCALENDAR` (RFC 4791 §5.3.1) against the
//! calendar home-set URL.
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "client")]
//! # fn main() {
//! use io_free::run::Run;
//! use io_webdav::{
//!     client::WebdavSession,
//!     rfc4791::calendar::{CaldavCalendar, create::caldav_calendar_create},
//! };
//! # use std::sync::Arc;
//! # use io_free::app;
//! # use io_net_std::view::NetView;
//! # app! {
//! #     net: io_net_std;
//! #     env: io_env_std;
//! # }
//! # struct Config(Arc<NetView>);
//! # impl AsRef<Arc<NetView>> for Config {
//! #     fn as_ref(&self) -> &Arc<NetView> {
//! #         &self.0
//! #     }
//! # }
//! # let config = Config(Arc::new(Default::default()));
//! # let mut app = App::new(&config);
//!
//! let base_url = "https://dav.example.org/".parse().unwrap();
//! let mut session = WebdavSession::new(base_url, None);
//!
//! let calendar = CaldavCalendar {
//!     id: "work".into(),
//!     ..Default::default()
//! };
//!
//! let home = "/dav/calendars/alice/";
//! let create = app.run(|io| {
//!     session.run(io, async |http, base, auth, ua| {
//!         caldav_calendar_create(http, base, auth, ua, home, &calendar).await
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
    rfc4791::calendar::{CaldavCalendar, join_path, mkcalendar_body, property_set},
    rfc4918::{
        request::WebdavRequest,
        send::{WebdavSendError, check_created, webdav_send},
    },
};

/// Creates a calendar collection at `home_set_path` joined with
/// `calendar.id`.
///
/// A server refusing one of the properties creates nothing, and may say so in
/// a 207: the creation fails with [`WebdavSendError::PropertiesRejected`]. One
/// dropping a property without a word creates the calendar, which a listing
/// alone tells. Only [`display_name`](CaldavCalendar::display_name),
/// [`color`](CaldavCalendar::color),
/// [`description`](CaldavCalendar::description), [`tz`](CaldavCalendar::tz)
/// and [`components`](CaldavCalendar::components) are sent.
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

    check_created(webdav_send(io, request).await?)?;
    Ok(())
}
