//! # List calendars
//!
//! `list-calendars` coroutine: PROPFIND Depth:1 against the calendar home-set
//! URL, collecting every child collection whose resourcetype is
//! `<C:calendar/>`.
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "std")]
//! # fn main() {
//! use io_webdav::{
//!     client::{IO, WebdavClient, std::WebdavClientStd},
//!     rfc4791::calendar::list::caldav_calendar_list,
//! };
//! use url::Url;
//!
//! let base_url: Url = "https://dav.example.org/".parse().unwrap();
//! let opts = Default::default();
//! let mut client = WebdavClientStd::new(base_url.clone(), None, opts);
//!
//! let home = "/dav/calendars/alice/";
//! let coroutine = caldav_calendar_list(
//!     IO, &base_url, None, "io-webdav", home,
//! );
//! let calendars = client.run(coroutine).unwrap();
//!
//! for calendar in calendars {
//!     println!("{}: {:?}", calendar.id, calendar.display_name);
//! }
//! # }
//! # #[cfg(not(feature = "std"))]
//! # fn main() {}
//! ```

use alloc::{collections::BTreeSet, string::String, vec::Vec};

use io_free::{io::Io, vocab::Yields};
use io_http::{coroutine::HttpSend, rfc3986::redact::HttpUrlLog};
use log::trace;
use secrecy::SecretString;
use serde::Deserialize;
use url::Url;

use crate::{
    rfc4791::calendar::{CALENDAR, CaldavCalendar, LIST_PROPS},
    rfc4918::{
        WebdavChildNames, WebdavReportSet, collection_id, non_empty,
        propfind::webdav_propfind,
        send::WebdavSendError,
        typed::{WebdavMultistatusOf, WebdavResponseOf},
    },
};

/// Lists the calendars under `home_set_path`.
pub async fn caldav_calendar_list<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    home_set_path: &str,
) -> Result<BTreeSet<CaldavCalendar>, WebdavSendError> {
    let multistatus: WebdavMultistatusOf<CalendarProps> = webdav_propfind(
        io,
        base_url,
        http_auth,
        user_agent,
        home_set_path,
        1,
        LIST_PROPS,
    )
    .await?;

    let calendars = multistatus
        .responses
        .into_iter()
        .filter_map(|response| from_response(response, home_set_path))
        .collect();

    Ok(calendars)
}

/// The properties of [`LIST_PROPS`], as a typed multistatus reads them.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct CalendarProps {
    resourcetype: Option<WebdavChildNames>,
    displayname: Option<String>,
    calendar_description: Option<String>,
    #[serde(rename = "{http://apple.com/ns/ical/}calendar-color")]
    apple_calendar_color: Option<String>,
    calendar_color: Option<String>,
    supported_calendar_component_set: Option<ComponentSet>,
    getctag: Option<String>,
    sync_token: Option<String>,
    supported_report_set: Option<WebdavReportSet>,
    calendar_timezone: Option<String>,
}

/// A `supported-calendar-component-set` (RFC 4791 §5.2.3), each type the
/// `name` attribute of a `comp` child.
#[derive(Debug, Default, Deserialize)]
struct ComponentSet {
    #[serde(default)]
    comp: Vec<Component>,
}

#[derive(Debug, Default, Deserialize)]
struct Component {
    #[serde(rename = "@name")]
    name: Option<String>,
}

fn from_response(
    response: WebdavResponseOf<CalendarProps>,
    home_set_path: &str,
) -> Option<CaldavCalendar> {
    let props = response.props;

    if !props
        .resourcetype
        .is_some_and(|types| types.0.contains_key(CALENDAR.local))
    {
        trace!("skip non-calendar response {}", HttpUrlLog(&response.href));
        return None;
    }

    let id = collection_id(home_set_path, &response.href);
    if id.is_empty() {
        return None;
    }

    let components = props
        .supported_calendar_component_set
        .map(|set| set.comp.into_iter().filter_map(|comp| comp.name).collect())
        .unwrap_or_default();

    Some(CaldavCalendar {
        id,
        href: response.href,
        display_name: non_empty(props.displayname),
        description: non_empty(props.calendar_description),
        color: non_empty(props.apple_calendar_color).or(non_empty(props.calendar_color)),
        components,
        ctag: non_empty(props.getctag),
        sync_token: non_empty(props.sync_token),
        tz: non_empty(props.calendar_timezone),
        supported_reports: props
            .supported_report_set
            .map(WebdavReportSet::reports)
            .unwrap_or_default(),
    })
}
