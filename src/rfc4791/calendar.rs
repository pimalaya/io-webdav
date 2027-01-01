//! # Calendar collections
//!
//! CalDAV calendar collections (RFC 4791 §4).
//!
//! Holds the shared [`CaldavCalendar`] type, the CalDAV property vocabulary and
//! the request-body helpers the calendar coroutines reuse. Each coroutine is
//! its own submodule.

#[cfg(feature = "client")]
pub mod create;
#[cfg(feature = "client")]
pub mod delete;
#[cfg(feature = "client")]
pub mod home_set;
#[cfg(feature = "client")]
pub mod list;
#[cfg(feature = "client")]
pub mod update;

use alloc::{collections::BTreeSet, format, string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use crate::rfc4918::{
    CURRENT_USER_PRIVILEGE_SET, DISPLAYNAME, GETCTAG, OWNER, RESOURCETYPE, SUPPORTED_REPORT_SET,
    SYNC_TOKEN, WebdavNamespace, WebdavPropValue, WebdavProperty, collection_path, escape_text,
    prop_set_body, report_query_body,
};

/// CalDAV namespace (RFC 4791 §4).
pub const CALDAV: WebdavNamespace = WebdavNamespace {
    uri: "urn:ietf:params:xml:ns:caldav",
    prefix: "C",
};
/// Apple iCal extension namespace (calendar color).
pub const APPLE_ICAL: WebdavNamespace = WebdavNamespace {
    uri: "http://apple.com/ns/ical/",
    prefix: "A",
};
/// inf-it extension namespace, the CardDAV address book color one.
pub const INFIT: WebdavNamespace = WebdavNamespace {
    uri: "http://inf-it.com/ns/ab/",
    prefix: "I",
};

/// `C:calendar` resourcetype marker (RFC 4791 §4.2).
pub const CALENDAR: WebdavProperty = WebdavProperty {
    ns: CALDAV,
    local: "calendar",
};
/// `C:calendar-home-set` (RFC 4791 §6.2.1).
pub const CALENDAR_HOME_SET: WebdavProperty = WebdavProperty {
    ns: CALDAV,
    local: "calendar-home-set",
};
/// `C:calendar-description` (RFC 4791 §5.2.1).
pub const CALENDAR_DESCRIPTION: WebdavProperty = WebdavProperty {
    ns: CALDAV,
    local: "calendar-description",
};
/// `C:calendar-timezone` (RFC 4791 §5.2.2).
pub const CALENDAR_TIMEZONE: WebdavProperty = WebdavProperty {
    ns: CALDAV,
    local: "calendar-timezone",
};
/// `C:calendar-data` (RFC 4791 §9.6).
pub const CALENDAR_DATA: WebdavProperty = WebdavProperty {
    ns: CALDAV,
    local: "calendar-data",
};
/// `A:calendar-color` (Apple iCal extension), the one written.
pub const CALENDAR_COLOR: WebdavProperty = WebdavProperty {
    ns: APPLE_ICAL,
    local: "calendar-color",
};
/// `I:calendar-color` (inf-it extension), read when the other is absent.
pub const INFIT_CALENDAR_COLOR: WebdavProperty = WebdavProperty {
    ns: INFIT,
    local: "calendar-color",
};
/// `C:supported-calendar-component-set` (RFC 4791 §5.2.3).
pub const SUPPORTED_CALENDAR_COMPONENT_SET: WebdavProperty = WebdavProperty {
    ns: CALDAV,
    local: "supported-calendar-component-set",
};
/// `C:calendar-query` REPORT root (RFC 4791 §7.8).
pub const CALENDAR_QUERY: WebdavProperty = WebdavProperty {
    ns: CALDAV,
    local: "calendar-query",
};
/// `C:calendar-multiget` REPORT root (RFC 4791 §7.9).
pub const CALENDAR_MULTIGET: WebdavProperty = WebdavProperty {
    ns: CALDAV,
    local: "calendar-multiget",
};
/// `C:mkcalendar` MKCALENDAR request root (RFC 4791 §5.3.1).
pub const MKCALENDAR: WebdavProperty = WebdavProperty {
    ns: CALDAV,
    local: "mkcalendar",
};

/// Properties requested when listing calendars.
pub const LIST_PROPS: &[WebdavProperty] = &[
    RESOURCETYPE,
    DISPLAYNAME,
    CALENDAR_DESCRIPTION,
    CALENDAR_COLOR,
    INFIT_CALENDAR_COLOR,
    SUPPORTED_CALENDAR_COMPONENT_SET,
    GETCTAG,
    SYNC_TOKEN,
    SUPPORTED_REPORT_SET,
    CALENDAR_TIMEZONE,
    OWNER,
    CURRENT_USER_PRIVILEGE_SET,
];

/// A CalDAV calendar collection (RFC 4791 §4).
#[derive(Clone, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub struct CaldavCalendar {
    /// Calendar identifier: the last non-empty path segment of the calendar
    /// collection URL when the calendar is a direct child of the home set, the
    /// URL's path otherwise, starting with a slash (see
    /// [`collection_id`](crate::rfc4918::collection_id)).
    pub id: String,
    /// The `<href>` a listing served, percent-encoding kept: the key for a
    /// store keeping the server's spelling, which [`id`](Self::id) may decode.
    ///
    /// A create addresses [`id`](Self::id) and ignores it.
    #[serde(default)]
    pub href: String,
    /// Human-readable display name (DAV:displayname).
    pub display_name: Option<String>,
    /// Free-form description (RFC 4791 §6.2.1).
    pub description: Option<String>,
    /// Display color, expressed as a CSS hex string (RFC 7986 §5.9).
    pub color: Option<String>,
    /// Component types the calendar holds (RFC 4791 §5.2.3), e.g. `VEVENT`,
    /// `VTODO`, `VJOURNAL`, empty when the server advertises no restriction and
    /// therefore accepts any type.
    ///
    /// A server fixes this at creation time and refuses to change it
    /// afterwards, so setting it only means something on create.
    pub components: BTreeSet<String>,
    /// Collection change tag (CalendarServer ctag extension), bumped on every
    /// change to the calendar.
    pub ctag: Option<String>,
    /// Collection sync token (RFC 6578 §4), the checkpoint fed back to a
    /// `sync-collection` REPORT.
    pub sync_token: Option<String>,
    /// Default time zone, expressed as a VTIMEZONE block (RFC 4791 §5.2.2).
    pub tz: Option<String>,
    /// Reports the server advertises for this collection (RFC 3253 §3.1.5),
    /// e.g. `sync-collection`, `calendar-query`, `calendar-multiget`.
    ///
    /// RFC 6578 is an extension: a collection whose set holds no
    /// `sync-collection` is enumerated with
    /// [`WebdavSyncCollectionOptions::fallback`] instead, without paying a
    /// failed REPORT first.
    ///
    /// [`WebdavSyncCollectionOptions::fallback`]: crate::rfc6578::sync_collection::WebdavSyncCollectionOptions::fallback
    pub supported_reports: BTreeSet<String>,
    /// The `<href>` of the principal owning the collection (RFC 3744 §5.1),
    /// as the server spelled it: [`None`] when it did not say, refused to or
    /// does not know the property, an empty string when it answered an owner
    /// naming nobody.
    ///
    /// A fact, not a right: some servers name the signed-in user on a
    /// calendar shared with them, which [`types`](Self::types) may tell.
    pub owner: Option<String>,
    /// Privileges the signed-in user holds on the collection (RFC 3744 §5.4),
    /// by local name, e.g. `read`, `write`, `write-properties`, `unbind`:
    /// [`None`] when the server did not say, empty when it granted nothing.
    ///
    /// An aggregate may come without the privileges it contains: `all` or
    /// `write` alone grants `write-properties` too (RFC 3744 §3).
    pub privileges: Option<BTreeSet<String>>,
    /// Types of the collection (RFC 4918 §15.9), by local name: `collection`
    /// and `calendar`, and on a server sharing calendars the CalendarServer
    /// `shared-owner` on one its user shares and `shared` on one shared with
    /// them.
    #[serde(default)]
    pub types: BTreeSet<String>,
}

/// A partial update over a [`CaldavCalendar`]'s properties.
///
/// Each property is doubly optional, which a flat [`CaldavCalendar`] cannot
/// express: [`None`] leaves the property alone, `Some(None)` removes it
/// (`DAV:remove`, RFC 4918 §9.2) and `Some(Some(value))` sets it (`DAV:set`).
/// The component set is left out: a server fixes it at creation time.
#[derive(Clone, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub struct CaldavCalendarPatch {
    /// Identifier of the calendar to patch, as [`CaldavCalendar::id`] carries
    /// it.
    pub id: String,
    /// New human-readable display name (DAV:displayname).
    pub display_name: Option<Option<String>>,
    /// New free-form description (RFC 4791 §5.2.1).
    pub description: Option<Option<String>>,
    /// New display color, as a CSS hex string (RFC 7986 §5.9).
    pub color: Option<Option<String>>,
    /// New default time zone, as a VTIMEZONE block (RFC 4791 §5.2.2).
    pub tz: Option<Option<String>>,
}

/// Joins a home-set path with a calendar id into a collection path (trailing
/// slash included); an id starting with a slash is the path itself (see
/// [`collection_path`]).
pub fn join_path(home: &str, id: &str) -> String {
    collection_path(home, id)
}

/// Builds a CalDAV `MKCALENDAR` request body (RFC 4791 §5.3.1) setting the
/// given properties, calendars requiring this dedicated method rather than the
/// extended `MKCOL` of plain collections.
pub fn mkcalendar_body(set: &[(WebdavProperty, WebdavPropValue<'_>)]) -> Vec<u8> {
    prop_set_body(MKCALENDAR, set)
}

/// Turns the display name, color, description, time zone and component set of
/// `calendar` into `MKCALENDAR` set pairs, a [`None`] field left out.
pub fn property_set(calendar: &CaldavCalendar) -> Vec<(WebdavProperty, WebdavPropValue<'_>)> {
    let mut set = Vec::new();
    if let Some(name) = &calendar.display_name {
        set.push((DISPLAYNAME, WebdavPropValue::Text(name)));
    }
    if let Some(color) = &calendar.color {
        set.push((CALENDAR_COLOR, WebdavPropValue::Text(color)));
    }
    if let Some(description) = &calendar.description {
        set.push((CALENDAR_DESCRIPTION, WebdavPropValue::Text(description)));
    }
    if let Some(tz) = &calendar.tz {
        set.push((CALENDAR_TIMEZONE, WebdavPropValue::Text(tz)));
    }
    if !calendar.components.is_empty() {
        let mut comps = String::new();
        for component in &calendar.components {
            // NOTE: an attribute value, so the double quote needs escaping on
            // top of what escape_text covers.
            let name = escape_text(component).replace('"', "&quot;");
            comps.push_str(&format!("<C:comp name=\"{name}\"/>"));
        }
        set.push((
            SUPPORTED_CALENDAR_COMPONENT_SET,
            WebdavPropValue::Raw(comps),
        ));
    }
    set
}

/// Splits `patch` into the `PROPPATCH` set pairs and the properties to remove.
pub fn property_updates(
    patch: &CaldavCalendarPatch,
) -> (
    Vec<(WebdavProperty, WebdavPropValue<'_>)>,
    Vec<WebdavProperty>,
) {
    let fields = [
        (DISPLAYNAME, &patch.display_name),
        (CALENDAR_COLOR, &patch.color),
        (CALENDAR_DESCRIPTION, &patch.description),
        (CALENDAR_TIMEZONE, &patch.tz),
    ];

    let mut set = Vec::new();
    let mut remove = Vec::new();

    for (property, field) in fields {
        match field {
            None => continue,
            Some(None) => remove.push(property),
            Some(Some(value)) => set.push((property, WebdavPropValue::Text(value))),
        }
    }

    (set, remove)
}

/// Builds a CalDAV `calendar-multiget` REPORT body (RFC 4791 §7.9) requesting
/// `props` for each given href.
pub fn calendar_multiget_body(hrefs: &[String], props: &[WebdavProperty]) -> Vec<u8> {
    let mut fragment = String::new();
    for href in hrefs {
        fragment.push_str(&format!("<D:href>{}</D:href>", escape_text(href)));
    }
    report_query_body(CALENDAR_MULTIGET, &[CALDAV], props, &fragment)
}

/// Builds a CalDAV `calendar-query` REPORT body requesting `props`.
///
/// `comp_filter` is the optional VCALENDAR child filter (e.g. `<C:comp-filter
/// name="VEVENT" />`), an empty string listing every component type.
pub fn calendar_query_body(props: &[WebdavProperty], comp_filter: &str) -> Vec<u8> {
    let filter = format!(
        "<C:filter><C:comp-filter name=\"VCALENDAR\">{comp_filter}</C:comp-filter></C:filter>"
    );
    report_query_body(CALENDAR_QUERY, &[CALDAV], props, &filter)
}

#[cfg(test)]
mod tests {
    use alloc::{string::ToString, vec};

    use crate::{rfc4791::calendar::*, rfc4918::GETETAG};

    #[test]
    fn property_set_keeps_only_the_present_fields() {
        let calendar = CaldavCalendar {
            id: "personal".into(),
            display_name: Some("Personal".into()),
            color: Some("#ff0000".into()),
            description: Some("Main calendar".into()),
            ..Default::default()
        };
        let set = property_set(&calendar);
        assert_eq!(set.len(), 3);
        assert_eq!(set[0], (DISPLAYNAME, WebdavPropValue::Text("Personal")));

        assert!(property_set(&CaldavCalendar::default()).is_empty());
    }

    #[test]
    fn property_set_carries_the_time_zone_and_the_component_set() {
        // NOTE: both are read back by a listing, so both have to be writable,
        // or a calendar cannot be round-tripped through create.
        let calendar = CaldavCalendar {
            id: "personal".into(),
            components: ["VEVENT".to_string(), "VTODO".to_string()].into(),
            tz: Some("BEGIN:VTIMEZONE\r\nEND:VTIMEZONE".into()),
            ..Default::default()
        };
        let body = mkcalendar_body(&property_set(&calendar));
        let xml = core::str::from_utf8(&body).unwrap();
        assert!(xml.contains("<C:calendar-timezone>BEGIN:VTIMEZONE"));
        // NOTE: the component set is markup, not text: escaping it would leave
        // the server with a property whose value is a literal string.
        assert!(xml.contains(
        "<C:supported-calendar-component-set><C:comp name=\"VEVENT\"/><C:comp name=\"VTODO\"/></C:supported-calendar-component-set>"
    ));
    }

    #[test]
    fn mkcalendar_body_roots_at_the_caldav_element() {
        let body = mkcalendar_body(&[(DISPLAYNAME, WebdavPropValue::Text("Work"))]);
        let xml = core::str::from_utf8(&body).unwrap();
        assert!(xml.contains("<C:mkcalendar"));
        assert!(xml.contains("<D:displayname>Work</D:displayname>"));
    }

    #[test]
    fn calendar_query_body_nests_the_component_filter() {
        let body = calendar_query_body(&[GETETAG], "<C:comp-filter name=\"VEVENT\" />");
        let xml = core::str::from_utf8(&body).unwrap();
        assert!(xml.contains(
        "<C:filter><C:comp-filter name=\"VCALENDAR\"><C:comp-filter name=\"VEVENT\" /></C:comp-filter></C:filter>"
    ));
    }

    #[test]
    fn calendar_multiget_body_lists_escaped_hrefs() {
        let hrefs = vec![
            "/dav/calendars/personal/event-1.ics".to_string(),
            "/dav/calendars/personal/a&b.ics".to_string(),
        ];
        let body = calendar_multiget_body(&hrefs, &[GETETAG]);
        let xml = core::str::from_utf8(&body).unwrap();
        assert!(xml.contains("<C:calendar-multiget"));
        assert!(xml.contains("<D:href>/dav/calendars/personal/event-1.ics</D:href>"));
        assert!(xml.contains("<D:href>/dav/calendars/personal/a&amp;b.ics</D:href>"));
    }
}
