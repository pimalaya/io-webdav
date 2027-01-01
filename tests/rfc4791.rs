//! # CalDAV
//!
//! The coroutines of the CalDAV layer (RFC 4791), each driven by hand, every
//! HTTP request answered in process with a canned response.

#![cfg(feature = "client")]

mod common;

use std::{collections::BTreeSet, sync::OnceLock};

use io_http::{coroutine::HttpRedirectDecision, rfc9110::response::HttpResponse};
use io_webdav::{
    rfc4791::{
        calendar::{
            CaldavCalendar, CaldavCalendarPatch, create::caldav_calendar_create,
            delete::caldav_calendar_delete, home_set::caldav_calendar_home_set,
            list::caldav_calendar_list, update::caldav_calendar_update,
        },
        item::{
            create::caldav_item_create, delete::caldav_item_delete, enumerate::caldav_item_enum,
            join_path, list::caldav_item_list, r#move::caldav_item_move,
            multiget::caldav_item_multiget, read::caldav_item_read, update::caldav_item_update,
        },
    },
    rfc4918::{WebdavPropFailure, send::WebdavSendError, typed::WebdavUnreadableEntry},
};
use url::Url;

use crate::common::*;

const UA: &str = "io-webdav/test";

const CALENDAR_PROPSTAT: &str = "<d:propstat><d:prop><d:resourcetype><d:collection/>\
    <c:calendar/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>";
const ITEM_PROPSTAT: &str = "<d:propstat><d:prop><d:getetag>\"e\"</d:getetag>\
    <c:calendar-data>BEGIN:VCALENDAR</c:calendar-data></d:prop>\
    <d:status>HTTP/1.1 200 OK</d:status></d:propstat>";
const GONE_STATUS: &str = "<d:status>HTTP/1.1 404 Not Found</d:status>";

const ITEMS_XML: &str = r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
  <d:response>
    <d:href>/dav/calendars/personal/event-1.ics</d:href>
    <d:propstat>
      <d:prop>
        <d:getetag>"etag-1"</d:getetag>
        <c:calendar-data>BEGIN:VCALENDAR
END:VCALENDAR</c:calendar-data>
      </d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
  </d:response>
  <d:response>
    <d:href>/dav/calendars/personal/event-2</d:href>
    <d:propstat>
      <d:prop>
        <d:getetag>"etag-2"</d:getetag>
        <c:calendar-data>BEGIN:VCALENDAR
END:VCALENDAR</c:calendar-data>
      </d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
  </d:response>
  <d:response>
    <d:href>/dav/calendars/personal/no-data.ics</d:href>
    <d:propstat>
      <d:prop><d:getetag>"etag-3"</d:getetag></d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
  </d:response>
  <d:response>
    <d:href>/dav/calendars/personal/</d:href>
    <d:propstat>
      <d:prop><c:calendar-data>BEGIN:VCALENDAR</c:calendar-data></d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
  </d:response>
  <d:response>
    <d:href></d:href>
    <d:propstat>
      <d:prop><c:calendar-data>BEGIN:VCALENDAR</c:calendar-data></d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
  </d:response>
</d:multistatus>"#;

/// Items whose `calendar-data` escapes each CR, as iCloud and Fastmail write
/// it, one of them indented inside the element and one blank.
const WHOLE_ITEMS_XML: &str =
    "<d:multistatus xmlns:d=\"DAV:\" xmlns:c=\"urn:ietf:params:xml:ns:caldav\">
 <d:response><d:href>/dav/calendars/personal/a.ics</d:href><d:propstat><d:prop>
  <c:calendar-data>BEGIN:VCALENDAR&#13;\nVERSION:2.0&#13;\nEND:VCALENDAR&#13;\n</c:calendar-data>
 </d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
 <d:response><d:href>/dav/calendars/personal/indented.ics</d:href><d:propstat><d:prop>
  <c:calendar-data>\n   BEGIN:VCALENDAR&#13;\nEND:VCALENDAR&#13;\n  </c:calendar-data>
 </d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
 <d:response><d:href>/dav/calendars/personal/blank.ics</d:href><d:propstat><d:prop>
  <c:calendar-data>\n  </c:calendar-data>
 </d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
</d:multistatus>";

/// The base URL the suite addresses, living as long as the coroutines
/// borrowing it.
fn base() -> &'static Url {
    static BASE: OnceLock<Url> = OnceLock::new();
    BASE.get_or_init(|| Url::parse("https://dav.example.org/").unwrap())
}

// --- calendar coroutines ---

#[test]
fn list_calendars_maps_calendar_collections_only() {
    let list = caldav_calendar_list(IO, base(), None, UA, "/dav/calendars/");
    let xml = r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"
        xmlns:cs="http://calendarserver.org/ns/" xmlns:i="http://inf-it.com/ns/ab/">
      <d:response>
        <d:href>/dav/calendars/</d:href>
        <d:propstat>
          <d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
      <d:response>
        <d:href>/dav/calendars/personal/</d:href>
        <d:propstat>
          <d:prop>
            <d:resourcetype><d:collection/><c:calendar/></d:resourcetype>
            <d:displayname>Personal</d:displayname>
            <c:calendar-description>Main calendar</c:calendar-description>
            <i:calendar-color>#00ff00</i:calendar-color>
            <c:supported-calendar-component-set>
              <c:comp name="VEVENT"/>
              <c:comp name="VTODO"/>
            </c:supported-calendar-component-set>
            <cs:getctag>ctag-1</cs:getctag>
            <d:sync-token>http://example.org/ns/sync/42</d:sync-token>
            <c:calendar-timezone>BEGIN:VTIMEZONE\nEND:VTIMEZONE</c:calendar-timezone>
            <d:unknown-extension>x</d:unknown-extension>
          </d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
      <d:response>
        <d:href>/</d:href>
        <d:propstat>
          <d:prop><d:resourcetype><d:collection/><c:calendar/></d:resourcetype></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
    </d:multistatus>"#;

    let (request, ret) = exchange(list, &multistatus_response(xml));
    assert!(request.starts_with("propfind /dav/calendars/ http/1.1\r\n"));
    assert!(request.contains("depth: 1\r\n"));

    let calendars = ret.unwrap();
    // NOTE: the home itself (no calendar resourcetype) and the empty-id root
    // href are both skipped.
    assert_eq!(calendars.len(), 1);
    let calendar = calendars.first().unwrap();
    assert_eq!(calendar.id, "personal");
    assert_eq!(calendar.display_name.as_deref(), Some("Personal"));
    assert_eq!(calendar.description.as_deref(), Some("Main calendar"));
    assert_eq!(calendar.color.as_deref(), Some("#00ff00"));
    assert_eq!(calendar.ctag.as_deref(), Some("ctag-1"));
    assert_eq!(
        calendar.sync_token.as_deref(),
        Some("http://example.org/ns/sync/42")
    );
    assert!(calendar.tz.as_deref().unwrap().contains("VTIMEZONE"));
    let components: Vec<&str> = calendar.components.iter().map(String::as_str).collect();
    assert_eq!(components, ["VEVENT", "VTODO"]);
}

#[test]
fn create_calendar_sends_mkcalendar() {
    let calendar = CaldavCalendar {
        id: "work".into(),
        display_name: Some("Work".into()),
        ..Default::default()
    };
    let create = caldav_calendar_create(IO, base(), None, UA, "/dav/calendars/", &calendar);
    let (request, ret) = exchange(create, &http_response("201 Created", &[], ""));
    assert!(request.starts_with("mkcalendar /dav/calendars/work/ http/1.1\r\n"));
    assert!(request.contains("<c:mkcalendar"));
    ret.unwrap();
}

#[test]
fn update_calendar_sends_proppatch() {
    let patch = CaldavCalendarPatch {
        id: "work".into(),
        display_name: Some(Some("Renamed".into())),
        ..Default::default()
    };
    let update = caldav_calendar_update(IO, base(), None, UA, "/dav/calendars/", &patch);
    let reply = multistatus_response("<d:multistatus xmlns:d=\"DAV:\"/>");
    let (request, ret) = exchange(update, &reply);
    assert!(request.starts_with("proppatch /dav/calendars/work/ http/1.1\r\n"));
    assert!(request.contains("<d:displayname>renamed</d:displayname>"));
    assert!(!request.contains("<d:remove>"));
    ret.unwrap();
}

#[test]
fn update_calendar_removes_the_properties_the_patch_clears() {
    let patch = CaldavCalendarPatch {
        id: "work".into(),
        display_name: Some(Some("Renamed".into())),
        description: Some(None),
        color: Some(None),
        tz: None,
    };
    let update = caldav_calendar_update(IO, base(), None, UA, "/dav/calendars/", &patch);
    let reply = multistatus_response("<d:multistatus xmlns:d=\"DAV:\"/>");
    let (request, ret) = exchange(update, &reply);

    // NOTE: the cleared description and color leave as removals, while the
    // untouched time zone appears in neither instruction.
    assert!(
        request.contains("<d:set><d:prop><d:displayname>renamed</d:displayname></d:prop></d:set>")
    );
    assert!(request.contains(
        "<d:remove><d:prop><a:calendar-color/><c:calendar-description/></d:prop></d:remove>"
    ));
    assert!(request.contains("xmlns:a=\"http://apple.com/ns/ical/\""));
    assert!(!request.contains("calendar-timezone"));
    ret.unwrap();
}

#[test]
fn a_calendar_color_is_written_in_the_apple_ical_namespace() {
    let calendar = CaldavCalendar {
        id: "work".into(),
        color: Some("#00FF00".into()),
        ..Default::default()
    };
    let create = caldav_calendar_create(IO, base(), None, UA, "/dav/calendars/", &calendar);
    let (request, ret) = exchange(create, &http_response("201 Created", &[], ""));
    assert!(request.contains("<a:calendar-color>#00ff00</a:calendar-color>"));
    assert!(request.contains("xmlns:a=\"http://apple.com/ns/ical/\""));
    assert!(!request.contains("inf-it.com"));
    ret.unwrap();

    let patch = CaldavCalendarPatch {
        id: "work".into(),
        color: Some(Some("#00FF00".into())),
        ..Default::default()
    };
    let update = caldav_calendar_update(IO, base(), None, UA, "/dav/calendars/", &patch);
    let reply = multistatus_response("<d:multistatus xmlns:d=\"DAV:\"/>");
    let (request, ret) = exchange(update, &reply);
    assert!(
        request.contains(
            "<d:set><d:prop><a:calendar-color>#00ff00</a:calendar-color></d:prop></d:set>"
        )
    );
    assert!(request.contains("xmlns:a=\"http://apple.com/ns/ical/\""));
    assert!(!request.contains("inf-it.com"));
    ret.unwrap();
}

#[test]
fn a_listed_calendar_or_item_id_is_decoded_when_its_encoding_gives_it_back() {
    let list = caldav_calendar_list(IO, base(), None, UA, "/dav/calendars/");
    let xml = r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
      <d:response>
        <d:href>/dav/calendars/R%C3%A9unions%202026/</d:href>
        <d:propstat>
          <d:prop><d:resourcetype><d:collection/><c:calendar/></d:resourcetype></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
      <d:response>
        <d:href>/dav/calendars/a%2Fb/</d:href>
        <d:propstat>
          <d:prop><d:resourcetype><d:collection/><c:calendar/></d:resourcetype></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
    </d:multistatus>"#;
    let (_, ret) = exchange(list, &multistatus_response(xml));
    let ids: Vec<String> = ret.unwrap().into_iter().map(|c| c.id).collect();
    assert_eq!(ids, ["Réunions 2026", "a%2Fb"]);

    let list = caldav_item_list(
        IO,
        base(),
        None,
        UA,
        "/dav/calendars/R%C3%A9unions%202026/",
        "",
    );
    let xml = r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
      <d:response>
        <d:href>/dav/calendars/R%C3%A9unions%202026/r%C3%A9union%201.ics</d:href>
        <d:propstat>
          <d:prop>
            <d:getetag>"etag-1"</d:getetag>
            <c:calendar-data>BEGIN:VCALENDAR</c:calendar-data>
          </d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
      <d:response>
        <d:href>/dav/calendars/R%C3%A9unions%202026/a%2541.ics</d:href>
        <d:status>HTTP/1.1 403 Forbidden</d:status>
      </d:response>
    </d:multistatus>"#;
    let (_, ret) = exchange(list, &multistatus_response(xml));
    let ok = ret.unwrap();
    assert_eq!(ok.items.first().unwrap().id, "réunion 1.ics");
    assert_eq!(ok.unreadable.first().unwrap().id, "a%2541.ics");
    assert_eq!(
        join_path("/dav/calendars/R%C3%A9unions%202026/", "réunion 1.ics"),
        "/dav/calendars/R%C3%A9unions%202026/r%C3%A9union%201.ics"
    );
}

/// A CalDAV multistatus holding `responses`.
fn caldav_multistatus(responses: &str) -> HttpResponse {
    multistatus_response(&format!(
        r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">{responses}</d:multistatus>"#
    ))
}

#[test]
fn a_listed_calendar_or_item_carries_its_href_as_served() {
    let home = "/dav/calendars/";
    let list = caldav_calendar_list(IO, base(), None, UA, home);
    let reply = caldav_multistatus(&served_responses(home, "/", CALENDAR_PROPSTAT));
    let (_, ret) = exchange(list, &reply);
    let calendars: BTreeSet<_> = ret.unwrap().into_iter().map(|c| (c.id, c.href)).collect();
    assert_eq!(calendars, served_pairs(home, "/"));

    let calendar = "/dav/calendars/personal/";
    let responses = served_responses(calendar, ".ics", ITEM_PROPSTAT)
        + &served_responses(calendar, "-gone.ics", GONE_STATUS);
    let list = caldav_item_list(IO, base(), None, UA, calendar, "");
    let (_, ret) = exchange(list, &caldav_multistatus(&responses));
    let ok = ret.unwrap();
    let items: BTreeSet<_> = ok.items.into_iter().map(|i| (i.id, i.href)).collect();
    let unreadable: BTreeSet<_> = ok.unreadable.into_iter().map(|u| (u.id, u.href)).collect();
    assert_eq!(items, served_pairs(calendar, ".ics"));
    assert_eq!(unreadable, served_pairs(calendar, "-gone.ics"));

    let ids = ["My Cal.ics"];
    let multiget = caldav_item_multiget(IO, base(), None, UA, calendar, &ids);
    let (_, ret) = exchange(multiget, &caldav_multistatus(&responses));
    let ok = ret.unwrap();
    let items: BTreeSet<_> = ok.items.into_iter().map(|i| (i.id, i.href)).collect();
    let unreadable: BTreeSet<_> = ok.unreadable.into_iter().map(|u| (u.id, u.href)).collect();
    assert_eq!(items, served_pairs(calendar, ".ics"));
    assert_eq!(unreadable, served_pairs(calendar, "-gone.ics"));

    let enumerate = caldav_item_enum(IO, base(), None, UA, calendar, "");
    let reply = caldav_multistatus(&served_responses(calendar, ".ics", ITEM_PROPSTAT));
    let (_, ret) = exchange(enumerate, &reply);
    let refs: BTreeSet<_> = ret
        .unwrap()
        .refs
        .into_iter()
        .map(|r| (r.id, r.href))
        .collect();
    assert_eq!(refs, served_pairs(calendar, ".ics"));
}

#[test]
fn a_written_item_carries_the_href_it_was_sent_to_or_located_at() {
    let calendar = "/dav/calendars/personal/";
    let ical = || b"BEGIN:VCALENDAR".to_vec();

    for (segment, id) in SERVED_SEGMENTS.iter().zip(SERVED_IDS) {
        let location = format!("{calendar}{segment}.ics");
        let create = caldav_item_create(IO, base(), None, UA, calendar, "x.ics", ical());
        let reply = http_response("201 Created", &[("Location", &location)], "");
        let ok = exchange(create, &reply).1.unwrap();
        assert_eq!((ok.id, ok.href), (format!("{id}.ics"), location));
    }

    let create = caldav_item_create(IO, base(), None, UA, calendar, "My Cal.ics", ical());
    let reply = http_response("201 Created", &[], "");
    let ok = exchange(create, &reply).1.unwrap();
    assert_eq!(ok.id, "My Cal.ics");
    assert_eq!(ok.href, "/dav/calendars/personal/My%20Cal.ics");

    for (id, href) in [
        ("Réunion.ics", "/dav/calendars/personal/R%C3%A9union.ics"),
        ("a%2Fb.ics", "/dav/calendars/personal/a%2Fb.ics"),
    ] {
        let update = caldav_item_update(IO, base(), None, UA, calendar, id, ical(), None);
        let reply = http_response("204 No Content", &[], "");
        let ok = exchange(update, &reply).1.unwrap();
        assert_eq!((ok.id.as_str(), ok.href.as_str()), (id, href));
    }

    let target = "/dav/calendars/work/";
    let moving = caldav_item_move(IO, base(), None, UA, calendar, "My Cal.ics", target, None);
    let ok = exchange(moving, &http_response("201 Created", &[], ""))
        .1
        .unwrap();
    assert_eq!(ok.id, "My Cal.ics");
    assert_eq!(ok.href, "/dav/calendars/work/My%20Cal.ics");
}

#[test]
fn a_calendar_color_is_read_from_either_namespace_the_apple_one_first() {
    let list = caldav_calendar_list(IO, base(), None, UA, "/dav/calendars/");
    let xml = r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"
        xmlns:i="http://inf-it.com/ns/ab/" xmlns:x1="http://apple.com/ns/ical/">
      <d:response>
        <d:href>/dav/calendars/both/</d:href>
        <d:propstat>
          <d:prop>
            <d:resourcetype><d:collection/><c:calendar/></d:resourcetype>
            <i:calendar-color>#111111</i:calendar-color>
            <x1:calendar-color>#222222</x1:calendar-color>
          </d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
      <d:response>
        <d:href>/dav/calendars/inline/</d:href>
        <d:propstat>
          <d:prop>
            <d:resourcetype><d:collection/><c:calendar/></d:resourcetype>
            <calendar-color xmlns="http://apple.com/ns/ical/">#333333</calendar-color>
          </d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
        <d:propstat>
          <d:prop><i:calendar-color/></d:prop>
          <d:status>HTTP/1.1 404 Not Found</d:status>
        </d:propstat>
      </d:response>
      <d:response>
        <d:href>/dav/calendars/infit/</d:href>
        <d:propstat>
          <d:prop>
            <d:resourcetype><d:collection/><c:calendar/></d:resourcetype>
            <i:calendar-color>#444444</i:calendar-color>
            <x1:calendar-color></x1:calendar-color>
          </d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
    </d:multistatus>"#;

    let (request, ret) = exchange(list, &multistatus_response(xml));
    assert!(request.contains("<a:calendar-color/>"));
    assert!(request.contains("<i:calendar-color/>"));

    let colors: Vec<_> = ret
        .unwrap()
        .into_iter()
        .map(|calendar| (calendar.id, calendar.color))
        .collect();
    assert_eq!(
        colors,
        [
            ("both".to_string(), Some("#222222".to_string())),
            ("infit".to_string(), Some("#444444".to_string())),
            ("inline".to_string(), Some("#333333".to_string())),
        ]
    );
}

/// RFC 4791 §5.3.1 wants every property of a `MKCALENDAR` set or none, so a
/// 207 refusing one is a calendar the server never created.
#[test]
fn a_creation_refused_in_a_multistatus_is_a_failure() {
    let calendar = CaldavCalendar {
        id: "work".into(),
        display_name: Some("Work".into()),
        components: ["VTODO".to_string()].into(),
        ..Default::default()
    };
    let create = || caldav_calendar_create(IO, base(), None, UA, "/dav/calendars/", &calendar);
    let reply = |rows: &str| {
        multistatus_response(&format!(
            r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:response>
              <d:href>/dav/calendars/work/</d:href>{rows}
            </d:response></d:multistatus>"#
        ))
    };

    let refused = reply(
        "<d:propstat><d:prop><c:supported-calendar-component-set/></d:prop>\
           <d:status>HTTP/1.1 403 Forbidden</d:status></d:propstat>\
         <d:propstat><d:prop><d:displayname/></d:prop>\
           <d:status>HTTP/1.1 424 Failed Dependency</d:status></d:propstat>",
    );
    let (_, ret) = exchange(create(), &refused);
    let err = ret.expect_err("a refused property passed for a creation");
    let failures = [
        WebdavPropFailure {
            status: 403,
            property: "supported-calendar-component-set".into(),
        },
        WebdavPropFailure {
            status: 424,
            property: "displayname".into(),
        },
    ];
    assert!(matches!(&err, WebdavSendError::PropertiesRejected(got) if *got == failures));
    assert_eq!(
        err.to_string(),
        "WebDAV server refused to create with supported-calendar-component-set (403), \
         displayname (424)"
    );

    let refused = reply("<d:status>HTTP/1.1 403 Forbidden</d:status>");
    let (_, ret) = exchange(create(), &refused);
    let err = ret.expect_err("a refused collection passed for a creation");
    assert!(matches!(&err, WebdavSendError::MemberFailures(members)
        if members.len() == 1 && members[0].status == Some(403)));

    let created = reply(
        "<d:propstat><d:prop><c:supported-calendar-component-set/><d:displayname/></d:prop>\
           <d:status>HTTP/1.1 200 OK</d:status></d:propstat>",
    );
    let (_, ret) = exchange(create(), &created);
    ret.unwrap();
}

/// The owner, the privileges and the types of a listed calendar are what its
/// server said, nothing and an empty answer told apart.
#[test]
fn a_listed_calendar_tells_its_owner_its_privileges_and_its_types() {
    let list = caldav_calendar_list(IO, base(), None, UA, "/dav/calendars/");
    let row = |id: &str, types: &str, props: &str, refused: &str| {
        format!(
            "<d:response><d:href>/dav/calendars/{id}/</d:href>\
             <d:propstat><d:prop><d:resourcetype><d:collection/><c:calendar/>{types}\
             </d:resourcetype>{props}</d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>\
             {refused}</d:response>"
        )
    };
    let refused = "<d:propstat><d:prop><d:owner/></d:prop>\
        <d:status>HTTP/1.1 403 Forbidden</d:status></d:propstat>\
        <d:propstat><d:prop><d:current-user-privilege-set/></d:prop>\
        <d:status>HTTP/1.1 404 Not Found</d:status></d:propstat>";
    let rows = [
        row(
            "a-shared",
            "<cs:shared/>",
            "<d:owner><d:href> /principals/bob/ </d:href></d:owner>\
             <d:current-user-privilege-set>\
             <d:privilege><d:read/></d:privilege>\
             <d:privilege><d:write-properties/><c:read-free-busy/></d:privilege>\
             <d:privilege/>\
             </d:current-user-privilege-set>",
            "",
        ),
        row(
            "b-empty",
            "",
            "<d:owner/><d:current-user-privilege-set/>",
            "",
        ),
        row(
            "c-nobody",
            "",
            "<d:owner><d:unauthenticated/></d:owner>",
            "",
        ),
        row("d-refused", "", "", refused),
        row("e-silent", "", "", ""),
    ];
    let xml = format!(
        r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"
            xmlns:cs="http://calendarserver.org/ns/">{}</d:multistatus>"#,
        rows.concat()
    );

    let (request, ret) = exchange(list, &multistatus_response(&xml));
    assert!(request.contains("<d:owner/>"));
    assert!(request.contains("<d:current-user-privilege-set/>"));

    let set =
        |names: &[&str]| -> BTreeSet<String> { names.iter().map(ToString::to_string).collect() };
    let plain = set(&["calendar", "collection"]);
    let facts: Vec<_> = ret
        .unwrap()
        .into_iter()
        .map(|calendar| {
            (
                calendar.id,
                calendar.owner,
                calendar.privileges,
                calendar.types,
            )
        })
        .collect();
    assert_eq!(
        facts,
        [
            (
                "a-shared".to_string(),
                Some("/principals/bob/".to_string()),
                Some(set(&["read", "read-free-busy", "write-properties"])),
                set(&["calendar", "collection", "shared"]),
            ),
            (
                "b-empty".to_string(),
                Some(String::new()),
                Some(set(&[])),
                plain.clone()
            ),
            (
                "c-nobody".to_string(),
                Some(String::new()),
                None,
                plain.clone()
            ),
            ("d-refused".to_string(), None, None, plain.clone()),
            ("e-silent".to_string(), None, None, plain),
        ]
    );
}

#[test]
fn delete_calendar_targets_the_collection() {
    let delete = caldav_calendar_delete(IO, base(), None, UA, "/dav/calendars/", "work");
    let (request, ret) = exchange(delete, &http_response("204 No Content", &[], ""));
    assert!(request.starts_with("delete /dav/calendars/work/ http/1.1\r\n"));
    ret.unwrap();
}

#[test]
fn calendar_home_set_resolves_the_href() {
    let discovery = caldav_calendar_home_set(IO, base(), None, UA, "/principals/alice/");
    let xml = r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
      <d:response>
        <d:href>/principals/alice/</d:href>
        <d:propstat>
          <d:prop>
            <c:calendar-home-set><d:href>/dav/calendars/</d:href></c:calendar-home-set>
          </d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
    </d:multistatus>"#;

    let (request, ret) = exchange(discovery, &multistatus_response(xml));
    assert!(request.starts_with("propfind /principals/alice/ http/1.1\r\n"));
    assert!(request.contains("<c:calendar-home-set/>"));

    let home = ret.unwrap().body.expect("home-set discovered");
    assert_eq!(home.as_str(), "https://dav.example.org/dav/calendars/");
}

#[test]
fn calendar_home_set_takes_the_first_of_several_hrefs() {
    let discovery = caldav_calendar_home_set(IO, base(), None, UA, "/principals/alice/");
    let xml = r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
      <d:response>
        <d:href>/principals/alice/</d:href>
        <d:propstat>
          <d:prop>
            <c:calendar-home-set>
              <d:href>/dav/calendars/alice/</d:href>
              <d:href>/dav/calendars/shared/</d:href>
            </c:calendar-home-set>
          </d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
    </d:multistatus>"#;

    let (_, ret) = exchange(discovery, &multistatus_response(xml));

    let home = ret.unwrap().body.expect("home-set discovered");
    assert_eq!(
        home.as_str(),
        "https://dav.example.org/dav/calendars/alice/"
    );
}

#[test]
fn calendar_home_set_reads_bare_text_when_no_href_is_given() {
    let discovery = caldav_calendar_home_set(IO, base(), None, UA, "/principals/alice/");
    let xml = r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
      <d:response>
        <d:href>/principals/alice/</d:href>
        <d:propstat>
          <d:prop>
            <c:calendar-home-set>
              /dav/calendars/
            </c:calendar-home-set>
          </d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
    </d:multistatus>"#;

    let (_, ret) = exchange(discovery, &multistatus_response(xml));

    let home = ret.unwrap().body.expect("home-set discovered");
    assert_eq!(home.as_str(), "https://dav.example.org/dav/calendars/");
}

#[test]
fn calendar_home_set_yields_none_on_an_empty_multistatus() {
    let discovery = caldav_calendar_home_set(IO, base(), None, UA, "/principals/alice/");
    let reply = multistatus_response("<d:multistatus xmlns:d=\"DAV:\"/>");
    let (_, ret) = exchange(discovery, &reply);
    assert!(ret.unwrap().body.is_none());
}

/// A home set discovery followed to another origin resolves a relative href
/// against the URL it ended at, the principal moved there.
#[test]
fn calendar_home_set_follows_a_redirect_and_resolves_against_its_target() {
    let discovery = caldav_calendar_home_set(IO, base(), None, UA, "/principals/alice/");
    let target = "https://other.example.org/principals/alice/";
    let xml = r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
      <d:response>
        <d:href>/principals/alice/</d:href>
        <d:propstat>
          <d:prop><c:calendar-home-set><d:href>calendars/</d:href></c:calendar-home-set></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
    </d:multistatus>"#;
    let replies = vec![
        send_with(301, &[("Location", target)]),
        decide(HttpRedirectDecision::FollowWithoutAuth),
        send(207, xml.as_bytes()),
    ];

    let ok = script(discovery, replies).output.unwrap();
    assert_eq!(ok.url.as_str(), target);
    assert_eq!(
        ok.body.expect("home-set discovered").as_str(),
        "https://other.example.org/principals/alice/calendars/"
    );
}

// --- item coroutines ---

#[test]
fn list_items_maps_calendar_data_entries() {
    let list = caldav_item_list(
        IO,
        base(),
        None,
        UA,
        "/dav/calendars/personal/",
        "<C:comp-filter name=\"VEVENT\" />",
    );

    let (request, ret) = exchange(list, &multistatus_response(ITEMS_XML));
    assert!(request.starts_with("report /dav/calendars/personal/ http/1.1\r\n"));
    assert!(request.contains("comp-filter name=\"vevent\""));

    let ok = ret.unwrap();
    let items = ok.items;
    // NOTE: the collection self-entry and the empty href are skipped, the
    // data-less entry is unreadable. Every id is the href's last segment
    // verbatim, so `event-1.ics` stays `event-1.ics` and `event-2` stays
    // `event-2`.
    assert_eq!(items.len(), 2);
    assert!(!ok.truncated);
    assert_eq!(ok.unreadable.len(), 1);
    assert_eq!(ok.unreadable[0].id, "no-data.ics");
    let first = items.iter().find(|item| item.id == "event-1.ics").unwrap();
    assert_eq!(first.etag.as_deref(), Some("etag-1"));
    assert!(first.data.starts_with(b"BEGIN:VCALENDAR"));
    let second = items.iter().find(|item| item.id == "event-2").unwrap();
    assert_eq!(second.etag.as_deref(), Some("etag-2"));
}

#[test]
fn list_items_returns_the_rows_it_could_not_read() {
    let list = caldav_item_list(IO, base(), None, UA, "/dav/calendars/personal/", "");
    let xml = r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
      <d:response>
        <d:href>/dav/calendars/personal/event-1.ics</d:href>
        <d:propstat>
          <d:prop>
            <d:getetag>"etag-1"</d:getetag>
            <c:calendar-data>BEGIN:VCALENDAR</c:calendar-data>
          </d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
      <d:response>
        <d:href>/dav/calendars/personal/</d:href>
        <d:propstat>
          <d:prop><d:getetag>"coll-etag"</d:getetag></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
      <d:response>
        <d:href>/dav/calendars/personal/e3.ics</d:href>
        <d:status>HTTP/1.1 403 Forbidden</d:status>
      </d:response>
      <d:response>
        <d:href>/dav/calendars/personal/e4.ics</d:href>
        <d:propstat>
          <d:prop><d:getetag>"etag-4"</d:getetag></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
        <d:propstat>
          <d:prop><c:calendar-data/></d:prop>
          <d:status>HTTP/1.1 404 Not Found</d:status>
        </d:propstat>
      </d:response>
      <d:response>
        <d:href>/dav/calendars/personal/</d:href>
        <d:status>HTTP/1.1 507 Insufficient Storage</d:status>
      </d:response>
    </d:multistatus>"#;

    let (_request, ret) = exchange(list, &multistatus_response(xml));

    let ok = ret.unwrap();
    assert_eq!(ok.items.len(), 1);
    assert_eq!(ok.items.first().unwrap().id, "event-1.ics");
    assert!(ok.truncated);
    assert_eq!(
        ok.unreadable,
        vec![
            WebdavUnreadableEntry {
                id: "e3.ics".into(),
                href: "/dav/calendars/personal/e3.ics".into(),
                status: Some(403),
                failures: vec![],
            },
            WebdavUnreadableEntry {
                id: "e4.ics".into(),
                href: "/dav/calendars/personal/e4.ics".into(),
                status: None,
                failures: vec![WebdavPropFailure {
                    status: 404,
                    property: "calendar-data".into(),
                }],
            },
        ]
    );
}

#[test]
fn enum_items_returns_etag_only_references() {
    let enumerate = caldav_item_enum(IO, base(), None, UA, "/dav/calendars/personal/", "");
    let xml = r#"<d:multistatus xmlns:d="DAV:">
      <d:response>
        <d:href>/dav/calendars/personal/event-1.ics</d:href>
        <d:propstat>
          <d:prop><d:getetag>"etag-1"</d:getetag></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
    </d:multistatus>"#;

    let (request, ret) = exchange(enumerate, &multistatus_response(xml));
    assert!(request.contains("<d:getetag/>"));
    assert!(!request.contains("calendar-data"));

    let refs = ret.unwrap();
    assert_eq!(refs.refs.len(), 1);
    let first = refs.refs.first().unwrap();
    // NOTE: the id is the href's last segment verbatim, `.ics` included
    assert_eq!(first.id, "event-1.ics");
    assert_eq!(first.etag.as_deref(), Some("etag-1"));
}

#[test]
fn enum_items_skips_the_collection_self_entry_and_empty_hrefs() {
    // NOTE: iCloud echoes the calendar collection itself (its href ends in a
    // slash) in the calendar-query response; it must not enter the spine as a
    // bogus item named after the collection. An href with no last segment at
    // all yields no addressable id either.
    let enumerate = caldav_item_enum(IO, base(), None, UA, "/17170244959/calendars/work/", "");
    let xml = r#"<d:multistatus xmlns:d="DAV:">
      <d:response>
        <d:href>/17170244959/calendars/work/</d:href>
        <d:propstat>
          <d:prop><d:getetag>"coll-etag"</d:getetag></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
      <d:response>
        <d:href></d:href>
        <d:propstat>
          <d:prop><d:getetag>"empty-href"</d:getetag></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
      <d:response>
        <d:href>/17170244959/calendars/work/5d18175a.ics</d:href>
        <d:propstat>
          <d:prop><d:getetag>"etag-1"</d:getetag></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
    </d:multistatus>"#;

    let (_request, ret) = exchange(enumerate, &multistatus_response(xml));

    let refs = ret.unwrap();
    assert_eq!(refs.refs.len(), 1);
    assert_eq!(refs.refs.first().unwrap().id, "5d18175a.ics");
}

#[test]
fn multiget_items_requests_each_href() {
    let multiget = caldav_item_multiget(
        IO,
        base(),
        None,
        UA,
        "/dav/calendars/personal/",
        &["event-1.ics", "event-2"],
    );
    let (request, ret) = exchange(multiget, &multistatus_response(ITEMS_XML));
    assert!(request.starts_with("report /dav/calendars/personal/ http/1.1\r\n"));
    assert!(request.contains("depth: 0\r\n"));
    assert!(request.contains("<d:href>/dav/calendars/personal/event-1.ics</d:href>"));
    assert!(request.contains("<d:href>/dav/calendars/personal/event-2</d:href>"));

    let ok = ret.unwrap();
    assert_eq!(ok.items.len(), 2);
    assert_eq!(ok.unreadable.len(), 1);
}

#[test]
fn multiget_items_returns_a_missing_item() {
    let multiget = caldav_item_multiget(
        IO,
        base(),
        None,
        UA,
        "/dav/calendars/personal/",
        &["event-1.ics", "gone.ics"],
    );
    let xml = r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
      <d:response>
        <d:href>/dav/calendars/personal/event-1.ics</d:href>
        <d:propstat>
          <d:prop>
            <d:getetag>"etag-1"</d:getetag>
            <c:calendar-data>BEGIN:VCALENDAR</c:calendar-data>
          </d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
      <d:response>
        <d:href>/dav/calendars/personal/gone.ics</d:href>
        <d:status>HTTP/1.1 404 Not Found</d:status>
      </d:response>
    </d:multistatus>"#;

    let (_request, ret) = exchange(multiget, &multistatus_response(xml));

    let ok = ret.unwrap();
    assert_eq!(ok.items.len(), 1);
    assert_eq!(
        ok.unreadable,
        vec![WebdavUnreadableEntry {
            id: "gone.ics".into(),
            href: "/dav/calendars/personal/gone.ics".into(),
            status: Some(404),
            failures: vec![],
        }]
    );
}

#[test]
fn an_item_keeps_its_calendar_data_whole() {
    let list = caldav_item_list(IO, base(), None, UA, "/dav/calendars/personal/", "");
    let multiget = caldav_item_multiget(
        IO,
        base(),
        None,
        UA,
        "/dav/calendars/personal/",
        &["a.ics", "indented.ics", "blank.ics"],
    );
    let reply = multistatus_response(WHOLE_ITEMS_XML);
    let list = exchange(list, &reply).1.unwrap();
    let multiget = exchange(multiget, &reply).1.unwrap();

    // NOTE: the PCDATA is the iCalendar object (RFC 4791 §9.6), its final
    // CRLF included, as a GET returns it; indentation inside the element is
    // PCDATA too, so it stays.
    let want = vec![
        (
            "a.ics".to_string(),
            b"BEGIN:VCALENDAR\r\nVERSION:2.0\r\nEND:VCALENDAR\r\n".to_vec(),
        ),
        (
            "indented.ics".to_string(),
            b"\n   BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n  ".to_vec(),
        ),
    ];
    for (items, unreadable) in [
        (Vec::from_iter(list.items), list.unreadable),
        (multiget.items, multiget.unreadable),
    ] {
        let items: Vec<_> = items.into_iter().map(|item| (item.id, item.data)).collect();
        assert_eq!(items, want);
        assert_eq!(unreadable.len(), 1);
        assert_eq!(unreadable[0].id, "blank.ics");
    }
}

#[test]
fn read_item_returns_body_and_etag() {
    let read = caldav_item_read(
        IO,
        base(),
        None,
        UA,
        "/dav/calendars/personal/",
        "event-1.ics",
    );
    let reply = http_response("200 OK", &[("ETag", "\"etag-1\"")], "BEGIN:VCALENDAR");
    let (request, ret) = exchange(read, &reply);
    assert!(request.starts_with("get /dav/calendars/personal/event-1.ics http/1.1\r\n"));

    let body = ret.unwrap();
    assert_eq!(body.data, b"BEGIN:VCALENDAR");
    assert_eq!(body.etag.as_deref(), Some("etag-1"));
}

#[test]
fn create_item_uses_the_id_verbatim() {
    // NOTE: the id is the resource name. io-webdav never appends `.ics`, so a
    // bare `event-1` is PUT at `.../event-1`, not `.../event-1.ics`. The caller
    // owns the whole name and picks its own extension.
    let create = caldav_item_create(
        IO,
        base(),
        None,
        UA,
        "/dav/calendars/personal/",
        "event-1",
        b"BEGIN:VCALENDAR".to_vec(),
    );
    // NOTE: no `Location` in the reply → the returned id falls back to the
    // caller's name.
    let reply = http_response("201 Created", &[("ETag", "\"etag-1\"")], "");
    let (request, ret) = exchange(create, &reply);
    assert!(request.starts_with("put /dav/calendars/personal/event-1 http/1.1\r\n"));
    assert!(request.contains("if-none-match: *\r\n"));
    assert!(request.contains("content-type: text/calendar; charset=utf-8\r\n"));

    let ok = ret.unwrap();
    assert_eq!(ok.id, "event-1");
    assert_eq!(ok.etag.as_deref(), Some("etag-1"));
}

#[test]
fn create_and_update_item_return_the_id_a_listing_gives() {
    let create = caldav_item_create(
        IO,
        base(),
        None,
        UA,
        "/dav/calendars/personal/",
        "réunion 1.ics",
        b"BEGIN:VCALENDAR".to_vec(),
    );
    let (request, ret) = exchange(create, &http_response("201 Created", &[], ""));
    assert!(request.starts_with("put /dav/calendars/personal/r%c3%a9union%201.ics http/1.1\r\n"));
    assert_eq!(ret.unwrap().id, "réunion 1.ics");

    let update = caldav_item_update(
        IO,
        base(),
        None,
        UA,
        "/dav/calendars/personal/",
        "réunion 1.ics",
        b"BEGIN:VCALENDAR".to_vec(),
        None,
    );
    let (_, ret) = exchange(update, &http_response("204 No Content", &[], ""));
    assert_eq!(ret.unwrap().id, "réunion 1.ics");
}

#[test]
fn move_item_returns_the_id_a_listing_gives() {
    let moving = caldav_item_move(
        IO,
        base(),
        None,
        UA,
        "/dav/calendars/personal/",
        "réunion 1.ics",
        "/dav/calendars/work/",
        None,
    );
    let (request, ret) = exchange(moving, &http_response("201 Created", &[], ""));
    assert!(request.contains(
        "\r\ndestination: https://dav.example.org/dav/calendars/work/r%c3%a9union%201.ics\r\n"
    ));
    assert_eq!(ret.unwrap().id, "réunion 1.ics");
}

#[test]
fn create_item_prefers_the_location_id_when_the_server_relocates() {
    // NOTE: a server may store the item under a name of its own and report it
    // in `Location`: the returned id is then that name, not the caller's, while
    // the PUT still targets the caller's name.
    let create = caldav_item_create(
        IO,
        base(),
        None,
        UA,
        "/dav/calendars/personal/",
        "client-name.ics",
        b"BEGIN:VCALENDAR".to_vec(),
    );
    let reply = http_response(
        "201 Created",
        &[
            ("ETag", "\"etag-1\""),
            (
                "Location",
                "https://dav.example.org/dav/calendars/personal/server-9f8e7d.ics",
            ),
        ],
        "",
    );
    let (request, ret) = exchange(create, &reply);
    assert!(request.starts_with("put /dav/calendars/personal/client-name.ics http/1.1\r\n"));

    let ok = ret.unwrap();
    assert_eq!(ok.id, "server-9f8e7d.ics");
    assert_eq!(
        ok.href,
        "https://dav.example.org/dav/calendars/personal/server-9f8e7d.ics"
    );
    assert_eq!(ok.etag.as_deref(), Some("etag-1"));
}

#[test]
fn update_item_puts_with_the_known_etag() {
    let update = caldav_item_update(
        IO,
        base(),
        None,
        UA,
        "/dav/calendars/personal/",
        "event-1.ics",
        b"BEGIN:VCALENDAR".to_vec(),
        Some("etag-1"),
    );
    // NOTE: no ETag header in the reply, so the outcome carries none.
    let (request, ret) = exchange(update, &http_response("204 No Content", &[], ""));
    assert!(request.starts_with("put /dav/calendars/personal/event-1.ics http/1.1\r\n"));
    assert!(request.contains("if-match: \"etag-1\"\r\n"));

    let ok = ret.unwrap();
    assert_eq!(ok.id, "event-1.ics");
    assert!(ok.etag.is_none());
}

#[test]
fn create_and_update_name_a_refused_duplicate_uid() {
    // NOTE: RFC 4791 §5.3.2 names the element and only recommends the status,
    // so the element is what says the collection already holds the UID.
    const REFUSAL: &str = r#"<?xml version="1.0" encoding="utf-8"?>
    <d:error xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
      <c:no-uid-conflict><d:href>/dav/calendars/personal/other.ics</d:href></c:no-uid-conflict>
      <d:responsedescription>UID already in use</d:responsedescription>
    </d:error>"#;

    let create = caldav_item_create(
        IO,
        base(),
        None,
        UA,
        "/dav/calendars/personal/",
        "event-1.ics",
        b"BEGIN:VCALENDAR".to_vec(),
    );
    let (_, ret) = exchange(create, &http_response("409 Conflict", &[], REFUSAL));

    let err = ret.unwrap_err();
    assert!(matches!(
        err,
        WebdavSendError::DuplicateUid { status: 409, .. }
    ));
    let message = err.to_string();
    assert!(message.contains("already holds a resource with the same UID"));
    assert!(message.contains("UID already in use"));

    let update = caldav_item_update(
        IO,
        base(),
        None,
        UA,
        "/dav/calendars/personal/",
        "event-1.ics",
        b"BEGIN:VCALENDAR".to_vec(),
        Some("etag-1"),
    );
    let (_, ret) = exchange(update, &http_response("409 Conflict", &[], REFUSAL));
    assert!(matches!(
        ret.unwrap_err(),
        WebdavSendError::DuplicateUid { status: 409, .. }
    ));

    // NOTE: RFC 6638 refuses the same UID across every calendar of the user
    // for a scheduling object resource, under its own precondition; Fastmail
    // answers a duplicate event with it, in a 403.
    const SCHEDULING: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<D:error xmlns:D="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav">
  <C:unique-scheduling-object-resource>
    <D:href>/dav/calendars/user/alice/personal/other.ics</D:href>
  </C:unique-scheduling-object-resource>
</D:error>
"#;
    let create = caldav_item_create(
        IO,
        base(),
        None,
        UA,
        "/dav/calendars/personal/",
        "event-1.ics",
        b"BEGIN:VCALENDAR".to_vec(),
    );
    let (_, ret) = exchange(create, &http_response("403 Forbidden", &[], SCHEDULING));
    assert!(matches!(
        ret.unwrap_err(),
        WebdavSendError::DuplicateUid { status: 403, .. }
    ));

    // NOTE: a 409 carrying no precondition is any of the other conflicts a
    // write meets, and one merely spelling the words in its description is
    // none: the element is what classifies, not the text.
    let quoted = r#"<d:error xmlns:d="DAV:">
      <d:responsedescription>this is not a no-uid-conflict</d:responsedescription>
    </d:error>"#;
    let create = caldav_item_create(
        IO,
        base(),
        None,
        UA,
        "/dav/calendars/personal/",
        "event-1.ics",
        b"BEGIN:VCALENDAR".to_vec(),
    );
    let (_, ret) = exchange(create, &http_response("409 Conflict", &[], quoted));
    assert!(matches!(
        ret.unwrap_err(),
        WebdavSendError::HttpStatus { status: 409, .. }
    ));

    // NOTE: a server is free to wrap the precondition in another status, which
    // the element outlives.
    let update = caldav_item_update(
        IO,
        base(),
        None,
        UA,
        "/dav/calendars/personal/",
        "event-1.ics",
        b"BEGIN:VCALENDAR".to_vec(),
        None,
    );
    let (_, ret) = exchange(
        update,
        &http_response("507 Insufficient Storage", &[], REFUSAL),
    );
    assert!(matches!(
        ret.unwrap_err(),
        WebdavSendError::DuplicateUid { status: 507, .. }
    ));

    // NOTE: a failure that never carried a status passes through untouched,
    // there being no precondition to read out of it.
    let create = caldav_item_create(
        IO,
        base(),
        None,
        UA,
        "/dav/calendars/personal/",
        "event-1.ics",
        b"BEGIN:VCALENDAR".to_vec(),
    );
    let redirect = http_response(
        "302 Found",
        &[("Location", "https://elsewhere.example.org/")],
        "",
    );
    let (_, ret) = exchange(create, &redirect);
    assert!(matches!(
        ret.unwrap_err(),
        WebdavSendError::UnexpectedRedirect { .. }
    ));
}

#[test]
fn move_item_fails_on_a_multistatus_naming_a_failed_member() {
    let moving = caldav_item_move(
        IO,
        base(),
        None,
        UA,
        "/dav/calendars/personal/",
        "event-1.ics",
        "/dav/calendars/work/",
        None,
    );
    let xml = r#"<d:multistatus xmlns:d="DAV:">
      <d:response>
        <d:href>/dav/calendars/work/event-1.ics</d:href>
        <d:status>HTTP/1.1 423 Locked</d:status>
      </d:response>
    </d:multistatus>"#;
    let (_, ret) = exchange(moving, &multistatus_response(xml));

    let err = ret.expect_err("MOVE answered 207 passed for a success");
    assert!(
        matches!(err, WebdavSendError::MemberFailures(_)),
        "unexpected error {err:?}",
    );
}

#[test]
fn delete_item_targets_the_resource() {
    let delete = caldav_item_delete(
        IO,
        base(),
        None,
        UA,
        "/dav/calendars/personal/",
        "event-1.ics",
        Some("etag-1"),
    );
    let (request, ret) = exchange(delete, &http_response("204 No Content", &[], ""));
    assert!(request.starts_with("delete /dav/calendars/personal/event-1.ics http/1.1\r\n"));
    assert!(request.contains("if-match: \"etag-1\"\r\n"));
    ret.unwrap();
}

#[test]
fn a_listed_item_id_round_trips_through_read() {
    // NOTE: a listed id must address the very resource the server enumerated,
    // with no extension added or stripped in between. That asymmetry broke
    // read, update and delete on every server.
    let list = caldav_item_list(IO, base(), None, UA, "/dav/calendars/personal/", "");
    let (_request, ret) = exchange(list, &multistatus_response(ITEMS_XML));
    let items = ret.unwrap().items;
    let second = items.iter().find(|item| item.id == "event-2").unwrap();

    let read = caldav_item_read(IO, base(), None, UA, "/dav/calendars/personal/", &second.id);
    let reply = http_response("200 OK", &[("ETag", "\"etag-2\"")], "BEGIN:VCALENDAR");
    let (request, ret) = exchange(read, &reply);
    assert!(request.starts_with("get /dav/calendars/personal/event-2 http/1.1\r\n"));
    ret.unwrap();
}

#[test]
fn list_calendars_reads_the_supported_report_set() {
    // NOTE: the whole point of reading it while listing is that a consumer picks
    // its enumeration from what the server advertises, rather than from a
    // REPORT that has already failed.
    let list = caldav_calendar_list(IO, base(), None, UA, "/dav/calendars/");
    let xml = r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
      <d:response>
        <d:href>/dav/calendars/personal/</d:href>
        <d:propstat>
          <d:prop>
            <d:resourcetype><d:collection/><c:calendar/></d:resourcetype>
            <d:supported-report-set>
              <d:supported-report><d:report><c:calendar-multiget/></d:report></d:supported-report>
              <d:supported-report><d:report><d:sync-collection/></d:report></d:supported-report>
            </d:supported-report-set>
          </d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
    </d:multistatus>"#;

    let (request, ret) = exchange(list, &multistatus_response(xml));
    assert!(request.contains("<d:supported-report-set/>"));

    let calendars = ret.unwrap();
    let calendar = calendars.first().unwrap();
    assert_eq!(calendar.supported_reports.len(), 2);
    assert!(calendar.supported_reports.contains("sync-collection"));
}

#[test]
fn enum_items_flags_a_truncated_listing() {
    let enumerate = caldav_item_enum(IO, base(), None, UA, "/dav/calendars/personal/", "");
    let xml = r#"<d:multistatus xmlns:d="DAV:">
      <d:response>
        <d:href>/dav/calendars/personal/event-1.ics</d:href>
        <d:propstat>
          <d:prop><d:getetag>"etag-1"</d:getetag></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
      <d:response>
        <d:href>/dav/calendars/personal/</d:href>
        <d:status>HTTP/1.1 507 Insufficient Storage</d:status>
      </d:response>
    </d:multistatus>"#;

    let (_request, ret) = exchange(enumerate, &multistatus_response(xml));

    let refs = ret.unwrap();
    assert_eq!(refs.refs.len(), 1);
    assert!(refs.truncated);
}

#[test]
fn list_calendars_names_a_calendar_outside_the_home_set_by_its_path() {
    // NOTE: Google's shape: the primary calendar is the home set's `events`,
    // every other calendar an `events` of its own elsewhere.
    let list = caldav_calendar_list(IO, base(), None, UA, "/caldav/v2/alice%40example.org/");
    let xml = r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
      <d:response>
        <d:href>/caldav/v2/alice@example.org/events/</d:href>
        <d:propstat>
          <d:prop><d:resourcetype><d:collection/><c:calendar/></d:resourcetype></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
      <d:response>
        <d:href>https://dav.example.org/caldav/v2/team%40group.example.org/events/</d:href>
        <d:propstat>
          <d:prop><d:resourcetype><d:collection/><c:calendar/></d:resourcetype></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
    </d:multistatus>"#;

    let (_, ret) = exchange(list, &multistatus_response(xml));
    let ids: Vec<String> = ret
        .unwrap()
        .into_iter()
        .map(|calendar| calendar.id)
        .collect();
    assert_eq!(
        ids,
        ["/caldav/v2/team%40group.example.org/events", "events"]
    );
}

#[test]
fn a_calendar_id_starting_with_a_slash_addresses_its_path() {
    let id = "/caldav/v2/team%40group.example.org/events";
    let patch = CaldavCalendarPatch {
        id: id.into(),
        display_name: Some(Some("Team".into())),
        ..Default::default()
    };

    let update = caldav_calendar_update(IO, base(), None, UA, "/caldav/v2/alice/", &patch);
    let reply = multistatus_response("<d:multistatus xmlns:d=\"DAV:\"/>");
    let (request, _) = exchange(update, &reply);
    assert!(
        request.starts_with("proppatch /caldav/v2/team%40group.example.org/events/ http/1.1\r\n")
    );

    let delete = caldav_calendar_delete(IO, base(), None, UA, "/caldav/v2/alice/", id);
    let (request, _) = exchange(delete, &http_response("204 No Content", &[], ""));
    assert!(request.starts_with("delete /caldav/v2/team%40group.example.org/events/ http/1.1\r\n"));
}

#[test]
fn move_item_moves_the_resource_without_overwriting() {
    let mv = caldav_item_move(
        IO,
        base(),
        None,
        UA,
        "/dav/calendars/personal/",
        "task-1.ics",
        "/dav/calendars/work/",
        Some("etag-1"),
    );
    let (request, ret) = exchange(
        mv,
        &http_response("201 Created", &[("ETag", "\"etag-2\"")], ""),
    );
    assert!(request.starts_with("move /dav/calendars/personal/task-1.ics http/1.1\r\n"));
    assert!(
        request.contains("destination: https://dav.example.org/dav/calendars/work/task-1.ics\r\n")
    );
    assert!(request.contains("overwrite: f\r\n"));
    assert!(request.contains("if-match: \"etag-1\"\r\n"));

    let moved = ret.unwrap();
    assert_eq!(moved.id, "task-1.ics");
    assert_eq!(moved.etag.as_deref(), Some("etag-2"));

    let mv = caldav_item_move(
        IO,
        base(),
        None,
        UA,
        "/dav/calendars/personal/",
        "task-1.ics",
        "/dav/calendars/work/",
        None,
    );
    let (request, ret) = exchange(mv, &http_response("204 No Content", &[], ""));
    assert!(!request.contains("if-match"));
    assert_eq!(ret.unwrap().etag, None);
}

#[test]
fn move_item_names_a_refused_duplicate_uid() {
    const REFUSAL: &str = r#"<d:error xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
      <c:no-uid-conflict><d:href>/dav/calendars/work/other.ics</d:href></c:no-uid-conflict>
    </d:error>"#;

    let mv = caldav_item_move(
        IO,
        base(),
        None,
        UA,
        "/dav/calendars/personal/",
        "task-1.ics",
        "/dav/calendars/work/",
        None,
    );
    let (_, ret) = exchange(mv, &http_response("403 Forbidden", &[], REFUSAL));
    assert!(matches!(
        ret.unwrap_err(),
        WebdavSendError::DuplicateUid { status: 403, .. }
    ));

    let mv = caldav_item_move(
        IO,
        base(),
        None,
        UA,
        "/dav/calendars/personal/",
        "task-1.ics",
        "/dav/calendars/work/",
        None,
    );
    let (_, ret) = exchange(mv, &http_response("412 Precondition Failed", &[], ""));
    assert!(matches!(
        ret.unwrap_err(),
        WebdavSendError::HttpStatus { status: 412, .. }
    ));
}
