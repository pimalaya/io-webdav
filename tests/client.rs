//! # Commands
//!
//! Offline coverage of the commands of `WebdavRun` and `WebdavRunAsync`:
//! every command runs on a test catalogue against canned HTTP responses,
//! through the session's layer over the wire net module.

#![cfg(feature = "client")]

mod common;

use io_free::{
    net::{
        NetError,
        connect::{NetEndpoint, NetProfile},
    },
    run::Run,
};
use io_http::{
    coroutine::{HttpRedirectDecideParams, HttpRedirectDecision, HttpSendError},
    rfc9112::send::Http11SendError,
};
use io_webdav::{
    client::{WebdavRun, WebdavRunAsync, WebdavSession, error::WebdavClientError},
    rfc4791::calendar::{CaldavCalendar, CaldavCalendarPatch},
    rfc4918::{
        RESOURCETYPE, WebdavIdError, WebdavMultistatus, encode_id,
        follow_redirects::WebdavFollowRedirectsError, propfind::webdav_propfind,
        report::webdav_report, send::WebdavSendError,
    },
    rfc6352::{
        addressbook::{CarddavAddressbook, CarddavAddressbookPatch},
        card::list::CarddavCardListOptions,
    },
    rfc6578::sync_collection::WebdavSyncCollectionOptions,
};
use secrecy::SecretString;
use url::Url;

use crate::common::*;

const PRINCIPAL_XML: &str = r#"<d:multistatus xmlns:d="DAV:">
  <d:response>
    <d:href>/</d:href>
    <d:propstat>
      <d:prop>
        <d:current-user-principal><d:href>/principals/alice/</d:href></d:current-user-principal>
      </d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
  </d:response>
</d:multistatus>"#;

const CALENDAR_HOME_XML: &str = r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
  <d:response>
    <d:href>/principals/alice/</d:href>
    <d:propstat>
      <d:prop><c:calendar-home-set><d:href>/dav/calendars/</d:href></c:calendar-home-set></d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
  </d:response>
</d:multistatus>"#;

const ADDRESSBOOK_HOME_XML: &str = r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:carddav">
  <d:response>
    <d:href>/principals/alice/</d:href>
    <d:propstat>
      <d:prop><c:addressbook-home-set><d:href>/dav/books/</d:href></c:addressbook-home-set></d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
  </d:response>
</d:multistatus>"#;

const CALENDARS_XML: &str = r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
  <d:response>
    <d:href>/dav/calendars/personal/</d:href>
    <d:propstat>
      <d:prop>
        <d:resourcetype><d:collection/><c:calendar/></d:resourcetype>
        <d:displayname>Personal</d:displayname>
      </d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
  </d:response>
</d:multistatus>"#;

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
</d:multistatus>"#;

const ITEM_SYNC_XML: &str = r#"<d:multistatus xmlns:d="DAV:">
  <d:response>
    <d:href>/dav/calendars/personal/event-1.ics</d:href>
    <d:propstat>
      <d:prop><d:getetag>"etag-1"</d:getetag></d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
  </d:response>
  <d:sync-token>http://example.org/ns/sync/7</d:sync-token>
</d:multistatus>"#;

const PROPPATCH_OK_XML: &str = r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:carddav">
  <d:response>
    <d:href>/dav/books/team/</d:href>
    <d:propstat>
      <d:prop><d:displayname/><c:calendar-description/></d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
  </d:response>
</d:multistatus>"#;

const ADDRESSBOOKS_XML: &str = r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:carddav">
  <d:response>
    <d:href>/dav/books/contacts/</d:href>
    <d:propstat>
      <d:prop>
        <d:resourcetype><d:collection/><c:addressbook/></d:resourcetype>
        <d:displayname>Contacts</d:displayname>
      </d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
  </d:response>
</d:multistatus>"#;

const CARDS_XML: &str = r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:carddav">
  <d:response>
    <d:href>/dav/books/contacts/alice.vcf</d:href>
    <d:propstat>
      <d:prop>
        <d:getetag>"etag-1"</d:getetag>
        <c:address-data>BEGIN:VCARD
END:VCARD</c:address-data>
      </d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
  </d:response>
</d:multistatus>"#;

const SYNC_XML: &str = r#"<d:multistatus xmlns:d="DAV:">
  <d:response>
    <d:href>/dav/books/contacts/alice.vcf</d:href>
    <d:propstat>
      <d:prop><d:getetag>"etag-1"</d:getetag></d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
  </d:response>
  <d:sync-token>http://example.org/ns/sync/42</d:sync-token>
</d:multistatus>"#;

/// Collection ids addressing the server root, the home set or a parent.
const CLIMBING_COLLECTION_IDS: &[&str] = &[
    "", "/", "//", ".", "..", "./x", "a/../..", "a//b", "//x", "%2e%2E", "a\\..", "a%2F..",
];

/// Item and card ids addressing the collection itself or a parent.
const CLIMBING_RESOURCE_IDS: &[&str] = &[
    "",
    "/",
    ".",
    "..",
    "../x.ics",
    "a/../../x.ics",
    "x.ics/",
    "%2E%2E",
    "x\\..\\..",
];

/// A blocking catalogue over the wire net module, and the session its
/// commands are lent.
struct Scripted {
    app: blocking::App<'static>,
    session: WebdavSession,
}

fn base() -> Url {
    Url::parse("https://dav.example.org/").unwrap()
}

/// A session addressing [`base`] with nothing discovered, its layer probing
/// no idle connection: a closed one is found by the request sent on it.
fn session() -> WebdavSession {
    let mut session = WebdavSession::new(base(), None);
    session.layer.probe = false;
    session
}

/// Session with nothing discovered, answered with `responses`.
fn scripted(responses: impl IntoIterator<Item = Vec<u8>>) -> Scripted {
    Scripted {
        app: app(responses.into_iter().map(Read::Bytes)),
        session: session(),
    }
}

/// Session with the whole discovery state pre-cached, so each command
/// consumes exactly one scripted response.
fn discovered_client(responses: Vec<Vec<u8>>) -> Scripted {
    let mut client = recording_client(responses);
    let principal = Url::parse("https://dav.example.org/principals/alice/").unwrap();
    client.session.principal_url = Some(principal);
    client
}

/// Session with both home sets cached, answered with `responses`.
fn recording_client(responses: Vec<Vec<u8>>) -> Scripted {
    let mut client = scripted(responses);
    let calendars = Url::parse("https://dav.example.org/dav/calendars/").unwrap();
    let books = Url::parse("https://dav.example.org/dav/books/").unwrap();
    client.session.calendar_home_set = Some(calendars);
    client.session.addressbook_home_set = Some(books);
    client
}

// --- construction and options ---

#[test]
fn new_applies_the_defaults() {
    let session = WebdavSession::new(base(), None);
    assert!(session.user_agent.starts_with("io-webdav/"));
    assert!(session.principal_url.is_none());
    assert!(session.calendar_home_set.is_none());
    assert!(session.addressbook_home_set.is_none());
    assert_eq!(session.profile, NetProfile::default());
    assert_eq!(session.layer.alpn, ["http/1.1"]);

    let debug = format!("{session:?}");
    assert!(debug.contains("https://dav.example.org/"));
    assert!(debug.contains("user_agent"));
}

/// Every request carries the credential, discovery included.
#[test]
fn every_request_carries_the_credential() {
    let mut client = scripted([
        multistatus_response(PRINCIPAL_XML),
        multistatus_response(CALENDAR_HOME_XML),
        multistatus_response(CALENDARS_XML),
    ]);
    client.session.http_auth = Some(bearer_auth("t0ken"));

    client
        .app
        .caldav_calendar_home_set(&mut client.session)
        .expect("discovery");
    client
        .app
        .caldav_calendar_list(&mut client.session)
        .expect("list calendars");

    let written = client.app.modules.net.written_lowercase();
    assert_eq!(
        written
            .matches("\r\nauthorization: bearer t0ken\r\n")
            .count(),
        3
    );
}

/// The session shows its URLs redacted, and never the credential.
#[test]
fn the_session_debug_redacts_urls_and_the_credential() {
    let base = Url::parse("https://alice:hunter2@dav.example.org/dav/?token=s3cr3t").unwrap();
    let mut session = WebdavSession::new(base, Some(basic_auth("alice", "secret")));
    session.principal_url = Some(Url::parse("https://dav.example.org/p/?key=abc123").unwrap());

    let debug = format!("{session:?}");
    for secret in ["hunter2", "s3cr3t", "abc123", "YWxpY2U6c2VjcmV0"] {
        assert!(!debug.contains(secret), "{debug}");
    }
    assert!(debug.contains("dav.example.org"), "{debug}");
}

/// Every connection opens with the session's profile and offers the ALPN
/// list of its layer, whatever profile the coroutines asked.
#[test]
fn a_command_connects_with_the_session_profile_and_alpn() {
    let mut client = discovered_client(vec![multistatus_response(CALENDARS_XML)]);
    client.session.profile = NetProfile(3);
    client.session.layer.alpn = vec!["h2".to_string()];

    client
        .app
        .caldav_calendar_list(&mut client.session)
        .expect("list calendars");

    let [connect] = &client.app.modules.net.connected[..] else {
        panic!("expected one connection");
    };
    assert_eq!(connect.profile, NetProfile(3));
    assert_eq!(
        connect.endpoint,
        NetEndpoint::Tls {
            host: "dav.example.org".into(),
            port: 443,
            alpn: vec!["h2".into()],
        }
    );
}

/// A base URL with no host (no `http` URL lacks one, the URL parser refusing
/// it) is refused at the first request, no connection asked, and reads as no
/// network failure.
#[test]
fn connect_rejects_hostless_urls() {
    let mut client = scripted([]);
    client.session.base_url = Url::parse("data:,x").unwrap();

    let err = client
        .app
        .webdav_current_user_principal(&mut client.session)
        .unwrap_err();
    assert!(
        matches!(
            err,
            WebdavClientError::WebdavFollowRedirects(WebdavFollowRedirectsError::Send(
                HttpSendError::UrlUnsupportedScheme(_)
            ))
        ),
        "{err:?}"
    );
    assert!(err.http_send_error().is_none());
    assert_eq!(client.app.modules.net.connects, 0);
}

#[test]
fn connect_rejects_unsupported_schemes() {
    let mut client = scripted([]);
    client.session.base_url = Url::parse("ftp://dav.example.org/").unwrap();

    let err = client
        .app
        .webdav_current_user_principal(&mut client.session)
        .unwrap_err();
    let WebdavClientError::WebdavFollowRedirects(WebdavFollowRedirectsError::Send(
        HttpSendError::UrlUnsupportedScheme(scheme),
    )) = err
    else {
        panic!("expected UrlUnsupportedScheme, got {err:?}");
    };
    assert_eq!(scheme, "ftp");
    assert_eq!(client.app.modules.net.connects, 0);
}

/// An `http` base URL connects over plain TCP.
#[test]
fn connect_opens_plain_tcp_for_http() {
    let mut client = scripted([multistatus_response(PRINCIPAL_XML)]);
    client.session.base_url = Url::parse("http://127.0.0.1:8080/").unwrap();

    let principal = client
        .app
        .webdav_current_user_principal(&mut client.session)
        .expect("discovery over TCP");
    assert_eq!(principal.path(), "/principals/alice/");

    let [connect] = &client.app.modules.net.connected[..] else {
        panic!("expected one connection");
    };
    let tcp = NetEndpoint::Tcp {
        host: "127.0.0.1".into(),
        port: 8080,
    };
    assert_eq!(connect.endpoint, tcp);

    let written = client.app.modules.net.written_lowercase();
    assert!(written.starts_with("propfind / http/1.1\r\n"), "{written}");
}

/// A connection the net module refuses fails the command as
/// `HttpSendError::Connect`, a network failure to retry later, no byte of
/// it written.
#[test]
fn a_refused_connection_surfaces_as_a_connect_failure() {
    let mut client = scripted([]);
    client.app.modules.net.max_connects = Some(0);

    let err = client
        .app
        .webdav_current_user_principal(&mut client.session)
        .unwrap_err();
    assert!(
        matches!(err.http_send_error(), Some(HttpSendError::Connect(_))),
        "{err:?}"
    );
    assert!(client.app.modules.net.written.is_empty());
}

// --- discovery ---

#[test]
fn current_user_principal_discovers_then_caches() {
    let mut client = scripted([multistatus_response(PRINCIPAL_XML)]);

    let principal = client
        .app
        .webdav_current_user_principal(&mut client.session)
        .expect("discovery");
    assert_eq!(
        principal.as_str(),
        "https://dav.example.org/principals/alice/"
    );

    // NOTE: no scripted response left; a second call must hit the cache.
    let cached = client
        .app
        .webdav_current_user_principal(&mut client.session)
        .expect("cached");
    assert_eq!(cached, principal);
}

#[test]
fn current_user_principal_fails_on_an_empty_multistatus() {
    let empty = multistatus_response("<d:multistatus xmlns:d=\"DAV:\"/>");
    let mut client = scripted([empty]);
    let err = client
        .app
        .webdav_current_user_principal(&mut client.session)
        .unwrap_err();
    assert!(matches!(err, WebdavClientError::MissingPrincipal));
}

#[test]
fn calendar_home_set_runs_the_full_discovery_then_caches() {
    let mut client = scripted([
        multistatus_response(PRINCIPAL_XML),
        multistatus_response(CALENDAR_HOME_XML),
    ]);

    let home = client
        .app
        .caldav_calendar_home_set(&mut client.session)
        .expect("discovery");
    assert_eq!(home.as_str(), "https://dav.example.org/dav/calendars/");
    assert_eq!(
        client
            .app
            .caldav_calendar_home_set(&mut client.session)
            .expect("cached"),
        home
    );
}

#[test]
fn calendar_home_set_fails_on_an_empty_multistatus() {
    let mut client = scripted([
        multistatus_response(PRINCIPAL_XML),
        multistatus_response("<d:multistatus xmlns:d=\"DAV:\"/>"),
    ]);
    let err = client
        .app
        .caldav_calendar_home_set(&mut client.session)
        .unwrap_err();
    assert!(matches!(err, WebdavClientError::MissingCalendarHomeSet));
}

#[test]
fn addressbook_home_set_runs_the_full_discovery_then_caches() {
    let mut client = scripted([
        multistatus_response(PRINCIPAL_XML),
        multistatus_response(ADDRESSBOOK_HOME_XML),
    ]);

    let home = client
        .app
        .carddav_addressbook_home_set(&mut client.session)
        .expect("discovery");
    assert_eq!(home.as_str(), "https://dav.example.org/dav/books/");
    assert_eq!(
        client
            .app
            .carddav_addressbook_home_set(&mut client.session)
            .expect("cached"),
        home
    );
}

#[test]
fn addressbook_home_set_fails_on_an_empty_multistatus() {
    let mut client = scripted([
        multistatus_response(PRINCIPAL_XML),
        multistatus_response("<d:multistatus xmlns:d=\"DAV:\"/>"),
    ]);
    let err = client
        .app
        .carddav_addressbook_home_set(&mut client.session)
        .unwrap_err();
    assert!(matches!(err, WebdavClientError::MissingAddressbookHomeSet));
}

#[test]
fn methods_require_the_home_set_cache() {
    let mut client = scripted([]);

    let calendar = CaldavCalendar::default();
    assert!(matches!(
        client
            .app
            .caldav_calendar_list(&mut client.session)
            .unwrap_err(),
        WebdavClientError::MissingCalendarHomeSet
    ));
    assert!(matches!(
        client
            .app
            .caldav_calendar_create(&mut client.session, &calendar)
            .unwrap_err(),
        WebdavClientError::MissingCalendarHomeSet
    ));
    assert!(matches!(
        client
            .app
            .caldav_calendar_update(&mut client.session, &CaldavCalendarPatch::default())
            .unwrap_err(),
        WebdavClientError::MissingCalendarHomeSet
    ));
    assert!(matches!(
        client
            .app
            .caldav_calendar_delete(&mut client.session, "personal")
            .unwrap_err(),
        WebdavClientError::MissingCalendarHomeSet
    ));
    assert!(matches!(
        client
            .app
            .caldav_item_list(&mut client.session, "personal", "")
            .unwrap_err(),
        WebdavClientError::MissingCalendarHomeSet
    ));

    let addressbook = CarddavAddressbook::default();
    assert!(matches!(
        client
            .app
            .carddav_addressbook_list(&mut client.session)
            .unwrap_err(),
        WebdavClientError::MissingAddressbookHomeSet
    ));
    assert!(matches!(
        client
            .app
            .carddav_addressbook_create(&mut client.session, &addressbook)
            .unwrap_err(),
        WebdavClientError::MissingAddressbookHomeSet
    ));
    assert!(matches!(
        client
            .app
            .carddav_addressbook_update(&mut client.session, &CarddavAddressbookPatch::default())
            .unwrap_err(),
        WebdavClientError::MissingAddressbookHomeSet
    ));
    assert!(matches!(
        client
            .app
            .carddav_addressbook_delete(&mut client.session, "contacts")
            .unwrap_err(),
        WebdavClientError::MissingAddressbookHomeSet
    ));
    assert!(matches!(
        client
            .app
            .carddav_card_list(
                &mut client.session,
                "contacts",
                &CarddavCardListOptions::default()
            )
            .unwrap_err(),
        WebdavClientError::MissingAddressbookHomeSet
    ));
}

#[test]
fn http_failures_surface_as_send_errors() {
    let mut client = discovered_client(vec![http_response("403 Forbidden", &[], "denied")]);
    let err = client
        .app
        .caldav_calendar_list(&mut client.session)
        .unwrap_err();
    assert!(matches!(
        err,
        WebdavClientError::Send(WebdavSendError::HttpStatus { status: 403, .. })
    ));
}

#[test]
fn discovery_http_failures_surface_as_follow_redirects_errors() {
    let forbidden = http_response("403 Forbidden", &[], "denied");
    let mut client = scripted([forbidden]);
    let err = client
        .app
        .webdav_current_user_principal(&mut client.session)
        .unwrap_err();
    assert!(matches!(err, WebdavClientError::WebdavFollowRedirects(_)));
}

#[test]
fn discovery_redirects_surface_as_unexpected_with_the_target() {
    let redirect = http_response("301 Moved Permanently", &[("Location", "/dav/")], "");
    let mut client = scripted([redirect]);
    let err = client
        .app
        .webdav_current_user_principal(&mut client.session)
        .unwrap_err();
    let WebdavClientError::WebdavFollowRedirects(WebdavFollowRedirectsError::UnexpectedRedirect(
        url,
    )) = err
    else {
        panic!("expected UnexpectedRedirect, got {err:?}");
    };
    assert_eq!(url.as_str(), "https://dav.example.org/dav/");
}

#[test]
fn home_set_discovery_redirects_surface_as_unexpected() {
    let redirect = || http_response("301 Moved Permanently", &[("Location", "/dav/")], "");
    let unexpected = |err| {
        matches!(
            err,
            WebdavClientError::WebdavFollowRedirects(
                WebdavFollowRedirectsError::UnexpectedRedirect(_)
            )
        )
    };

    let mut client = scripted([multistatus_response(PRINCIPAL_XML), redirect()]);
    assert!(unexpected(
        client
            .app
            .caldav_calendar_home_set(&mut client.session)
            .unwrap_err()
    ));

    let mut client = scripted([multistatus_response(PRINCIPAL_XML), redirect()]);
    assert!(unexpected(
        client
            .app
            .carddav_addressbook_home_set(&mut client.session)
            .unwrap_err()
    ));
}

/// Each request line written, lowercased, and whether its request carried
/// the credential.
fn sent(client: &Scripted) -> Vec<(String, bool)> {
    let written = client.app.modules.net.written_lowercase();
    let mut rest = written.as_str();
    let mut sent = Vec::new();

    while let Some(end) = rest.find("\r\n\r\n") {
        let head = &rest[..end];
        let line = head.lines().next().unwrap_or_default().to_string();
        let auth = head.contains("\r\nauthorization: ");

        let length = head
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "))
            .map_or(0, |n| n.trim().parse().unwrap());

        sent.push((line, auth));
        rest = &rest[end + 4 + length..];
    }

    sent
}

/// A session whose discovery redirects are decided by `decide`, sending
/// `t0ken`, answered with `responses`.
fn deciding(
    decide: fn(&HttpRedirectDecideParams) -> HttpRedirectDecision,
    responses: impl IntoIterator<Item = Vec<u8>>,
) -> Scripted {
    let mut client = scripted(responses);
    client.session.http_auth = Some(bearer_auth("t0ken"));
    client.session.redirect_decide = decide;
    client
}

/// A redirect response to `location`, of `status`.
fn redirect(status: &str, location: &str) -> Vec<u8> {
    http_response(status, &[("Location", location)], "")
}

/// A discovery the session follows to another origin fails naming where it
/// ended: it neither goes on there nor back to its base URL, whatever it
/// decided for the credential.
#[test]
fn a_discovery_followed_to_another_origin_fails_naming_it() {
    let follow_without: fn(&_) -> _ = |_| HttpRedirectDecision::FollowWithoutAuth;
    let follow_with: fn(&_) -> _ = |_| HttpRedirectDecision::FollowWithAuth;

    for (decide, with_auth) in [(follow_without, false), (follow_with, true)] {
        let target = "https://other.example.org/dav/";
        let mut client = deciding(
            decide,
            [
                redirect("301 Moved Permanently", target),
                multistatus_response(PRINCIPAL_XML),
            ],
        );

        let err = client
            .app
            .caldav_calendar_home_set(&mut client.session)
            .unwrap_err();
        let WebdavClientError::DiscoveryRelocated(url) = &err else {
            panic!("expected DiscoveryRelocated, got {err:?}");
        };
        assert_eq!(url.as_str(), target);
        assert!(err.http_send_error().is_none());
        assert!(client.session.principal_url.is_none());

        let expected = [
            ("propfind / http/1.1".to_string(), true),
            ("propfind /dav/ http/1.1".to_string(), with_auth),
        ];
        assert_eq!(sent(&client), expected);

        let hosts: Vec<_> = client.app.modules.net.connected.iter().collect();
        assert_eq!(hosts.len(), 2);
        assert!(matches!(
            &hosts[1].endpoint,
            NetEndpoint::Tls { host, .. } if host == "other.example.org"
        ));
    }
}

/// A home set discovery followed to another origin fails the same way, the
/// principal cached before it kept.
#[test]
fn a_home_set_discovery_followed_to_another_origin_fails_naming_it() {
    let target = "https://other.example.org/principals/alice/";
    let mut client = deciding(
        |_| HttpRedirectDecision::FollowWithoutAuth,
        [
            multistatus_response(PRINCIPAL_XML),
            redirect("308 Permanent Redirect", target),
            multistatus_response(ADDRESSBOOK_HOME_XML),
        ],
    );

    let err = client
        .app
        .carddav_addressbook_home_set(&mut client.session)
        .unwrap_err();
    assert!(
        matches!(&err, WebdavClientError::DiscoveryRelocated(url) if url.as_str() == target),
        "{err:?}"
    );
    assert!(client.session.principal_url.is_some());
    assert!(client.session.addressbook_home_set.is_none());
    assert_eq!(sent(&client).len(), 3);
}

/// A discovery the session follows on the base URL's origin goes on: the
/// principal resolves against the redirect target, a relative href
/// included, and the home set is asked at its path on the base URL.
#[test]
fn a_discovery_followed_on_its_origin_goes_on() {
    let principal = PRINCIPAL_XML.replace("/principals/alice/", "principals/alice/");
    let mut client = deciding(
        |_| HttpRedirectDecision::FollowWithAuth,
        [
            redirect("301 Moved Permanently", "/dav/"),
            multistatus_response(&principal),
            multistatus_response(CALENDAR_HOME_XML),
        ],
    );

    let home = client
        .app
        .caldav_calendar_home_set(&mut client.session)
        .expect("discovery");
    assert_eq!(home.as_str(), "https://dav.example.org/dav/calendars/");

    let principal = client.session.principal_url.as_ref().unwrap();
    assert_eq!(
        principal.as_str(),
        "https://dav.example.org/dav/principals/alice/"
    );

    let lines: Vec<String> = sent(&client).into_iter().map(|(line, _)| line).collect();
    assert_eq!(
        lines,
        [
            "propfind / http/1.1",
            "propfind /dav/ http/1.1",
            "propfind /dav/principals/alice/ http/1.1",
        ]
    );
}

/// A principal the server names on another origin, as some servers name
/// their partition host, is no relocation: nothing redirected the
/// discovery, and the session asks its path on the base URL.
#[test]
fn a_principal_named_on_another_origin_is_asked_on_the_base_url() {
    let partition = "https://p52-dav.example.org/principals/alice/";
    let principal = PRINCIPAL_XML.replace("/principals/alice/", partition);
    let mut client = scripted([
        multistatus_response(&principal),
        multistatus_response(CALENDAR_HOME_XML),
    ]);

    client
        .app
        .caldav_calendar_home_set(&mut client.session)
        .expect("discovery");

    let lines: Vec<String> = sent(&client).into_iter().map(|(line, _)| line).collect();
    assert_eq!(
        lines,
        [
            "propfind / http/1.1",
            "propfind /principals/alice/ http/1.1"
        ]
    );
    assert_eq!(client.app.modules.net.connects, 1);
}

/// A relocated discovery prints the URL it ended at as io-http's
/// `HttpUrlLog` does, in its message and in its `Debug`.
#[test]
fn a_relocated_discovery_prints_its_url_redacted() {
    let url = Url::parse("https://alice:hunter2@other.example.org/dav/?token=s3cr3t").unwrap();
    let err = WebdavClientError::DiscoveryRelocated(url);

    let shown = format!("{err} {err:?}");
    assert!(!shown.contains("hunter2"), "{shown}");
    assert!(!shown.contains("s3cr3t"), "{shown}");
    assert!(shown.contains("other.example.org"), "{shown}");
    assert!(shown.contains("DiscoveryRelocated"), "{shown}");
}

/// A network failure reads as one through the command error, whatever the
/// method; a failure of WebDAV's own reads as none.
#[test]
fn io_failures_surface_as_io_errors() {
    let reset = || Read::Fail(refused("connection reset"));

    let mut client = Scripted {
        app: app([reset()]),
        session: session(),
    };
    let err = client
        .app
        .webdav_current_user_principal(&mut client.session)
        .unwrap_err();
    assert!(
        matches!(err.http_send_error(), Some(HttpSendError::Net(_))),
        "{err:?}"
    );

    let mut client = Scripted {
        app: app([reset()]),
        session: session(),
    };
    client.session.calendar_home_set = Some(base().join("/dav/calendars/").unwrap());
    let err = client
        .app
        .caldav_calendar_list(&mut client.session)
        .unwrap_err();
    assert!(err.http_send_error().is_some(), "{err:?}");

    let mut client = discovered_client(vec![b"".to_vec()]);
    let err = client
        .app
        .carddav_card_sync(&mut client.session, "contacts", None, Default::default())
        .unwrap_err();
    assert!(err.http_send_error().is_some(), "{err:?}");

    let mut client = discovered_client(vec![http_response("403 Forbidden", &[], "")]);
    let err = client
        .app
        .caldav_calendar_list(&mut client.session)
        .unwrap_err();
    assert!(err.http_send_error().is_none(), "{err:?}");
    assert!(
        WebdavClientError::MissingPrincipal
            .http_send_error()
            .is_none()
    );

    let err = WebdavClientError::Send(WebdavSendError::Send(HttpSendError::Send(
        Http11SendError::Eof,
    )));
    assert!(err.http_send_error().is_some());
}

/// No error message repeats the message of an error it wraps: each level
/// of the chain walked through `source()` says its own part once.
#[test]
fn no_error_message_repeats_its_source() {
    use std::error::Error;

    use io_webdav::{
        rfc4918::{WebdavMultistatusParseError, request::WebdavRequest, send::webdav_send},
        rfc6578::sync_collection::WebdavSyncCollectionError,
    };

    let base = base();
    let request = WebdavRequest::get(&base, None, "io-webdav/test", "/x").body(Vec::new());
    let lost = HttpSendError::Connect(NetError::Eof);
    let run = script(webdav_send(IO, request), vec![fail(lost)]);
    assert!(run.wire().starts_with("GET /x HTTP/1.1\r\n"));
    let Err(send) = run.output else {
        panic!("a lost exchange passed for a success");
    };

    let lost = || HttpSendError::Connect(NetError::Eof);
    let parse = || WebdavMultistatusParseError::Incomplete(1);

    let errors: Vec<Box<dyn Error>> = vec![
        Box::new(WebdavClientError::from(send)),
        Box::new(WebdavSendError::Multistatus(parse())),
        Box::new(WebdavClientError::from(WebdavFollowRedirectsError::Send(
            lost(),
        ))),
        Box::new(WebdavClientError::from(WebdavFollowRedirectsError::from(
            parse(),
        ))),
        Box::new(WebdavClientError::from(WebdavSyncCollectionError::Send(
            WebdavSendError::Send(lost()),
        ))),
    ];

    for err in errors {
        let top = err.to_string();
        let mut cur = err.source();

        while let Some(source) = cur {
            assert!(
                !top.contains(&source.to_string()),
                "{top:?} repeats {source}"
            );
            cur = source.source();
        }
    }
}

// --- CalDAV methods ---

#[test]
fn calendar_methods_run_their_coroutines() {
    let mut client = discovered_client(vec![
        multistatus_response(CALENDARS_XML),
        http_response("201 Created", &[], ""),
        multistatus_response(PROPPATCH_OK_XML),
        http_response("204 No Content", &[], ""),
    ]);

    let calendars = client
        .app
        .caldav_calendar_list(&mut client.session)
        .expect("list calendars");
    assert_eq!(calendars.first().unwrap().id, "personal");

    let calendar = CaldavCalendar {
        id: "work".into(),
        display_name: Some("Work".into()),
        ..Default::default()
    };
    client
        .app
        .caldav_calendar_create(&mut client.session, &calendar)
        .expect("create calendar");

    let patch = CaldavCalendarPatch {
        id: "work".into(),
        display_name: Some(Some("Work".into())),
        description: Some(None),
        ..Default::default()
    };
    client
        .app
        .caldav_calendar_update(&mut client.session, &patch)
        .expect("update calendar");
    client
        .app
        .caldav_calendar_delete(&mut client.session, "work")
        .expect("delete calendar");
}

#[test]
fn item_methods_run_their_coroutines() {
    let mut client = discovered_client(vec![
        multistatus_response(ITEMS_XML),
        multistatus_response(ITEMS_XML),
        multistatus_response(ITEMS_XML),
        multistatus_response(ITEM_SYNC_XML),
        http_response("200 OK", &[("ETag", "\"etag-1\"")], "BEGIN:VCALENDAR"),
        http_response("201 Created", &[("ETag", "\"etag-1\"")], ""),
        http_response("204 No Content", &[], ""),
        http_response("204 No Content", &[], ""),
    ]);

    let items = client
        .app
        .caldav_item_list(&mut client.session, "personal", "")
        .expect("list items")
        .items;
    assert_eq!(items.first().unwrap().id, "event-1.ics");

    let refs = client
        .app
        .caldav_item_enum(&mut client.session, "personal", "")
        .expect("enum items");
    assert_eq!(refs.refs.first().unwrap().id, "event-1.ics");

    let fetched = client
        .app
        .caldav_item_multiget(&mut client.session, "personal", &["event-1.ics"])
        .expect("multiget items");
    assert_eq!(fetched.items.len(), 1);

    let delta = client
        .app
        .caldav_item_sync(&mut client.session, "personal", None, Default::default())
        .expect("initial sync");
    assert_eq!(delta.changed.len(), 1);
    assert_eq!(
        delta.sync_token.as_deref(),
        Some("http://example.org/ns/sync/7")
    );

    let body = client
        .app
        .caldav_item_read(&mut client.session, "personal", "event-1.ics")
        .expect("read item");
    assert_eq!(body.etag.as_deref(), Some("etag-1"));

    let created = client
        .app
        .caldav_item_create(
            &mut client.session,
            "personal",
            "event-1.ics",
            b"BEGIN:VCALENDAR".to_vec(),
        )
        .expect("create item");
    assert_eq!(created.id, "event-1.ics");

    client
        .app
        .caldav_item_update(
            &mut client.session,
            "personal",
            "event-1.ics",
            b"BEGIN:VCALENDAR".to_vec(),
            Some("etag-1"),
        )
        .expect("update item");
    client
        .app
        .caldav_item_delete(&mut client.session, "personal", "event-1.ics", None)
        .expect("delete item");
}

#[test]
fn addressbook_methods_run_their_coroutines() {
    let mut client = discovered_client(vec![
        multistatus_response(ADDRESSBOOKS_XML),
        http_response("201 Created", &[], ""),
        multistatus_response(PROPPATCH_OK_XML),
        http_response("204 No Content", &[], ""),
    ]);

    let addressbooks = client
        .app
        .carddav_addressbook_list(&mut client.session)
        .expect("list addressbooks");
    assert_eq!(addressbooks.first().unwrap().id, "contacts");

    let addressbook = CarddavAddressbook {
        id: "team".into(),
        display_name: Some("Team".into()),
        ..Default::default()
    };
    client
        .app
        .carddav_addressbook_create(&mut client.session, &addressbook)
        .expect("create addressbook");

    let patch = CarddavAddressbookPatch {
        id: "team".into(),
        display_name: Some(Some("Team".into())),
        ..Default::default()
    };
    client
        .app
        .carddav_addressbook_update(&mut client.session, &patch)
        .expect("update addressbook");
    client
        .app
        .carddav_addressbook_delete(&mut client.session, "team")
        .expect("delete addressbook");
}

#[test]
fn a_refused_property_fails_the_update() {
    // NOTE: the request itself is a 207, so only the propstat says the property
    // never changed. iCloud answers this way for a collection that does not
    // exist.
    let refused = r#"<d:multistatus xmlns:d="DAV:">
      <d:response>
        <d:href>/dav/books/nope/</d:href>
        <d:propstat>
          <d:prop><d:displayname/></d:prop>
          <d:status>HTTP/1.1 403 Forbidden</d:status>
        </d:propstat>
      </d:response>
    </d:multistatus>"#;
    let mut client = discovered_client(vec![
        multistatus_response(refused),
        multistatus_response(refused),
    ]);

    let patch = CarddavAddressbookPatch {
        id: "nope".into(),
        display_name: Some(Some("Renamed".into())),
        ..Default::default()
    };
    let err = client
        .app
        .carddav_addressbook_update(&mut client.session, &patch)
        .unwrap_err();
    assert!(matches!(
        err,
        WebdavClientError::PropertiesRejected(ref failures) if failures.len() == 1
    ));
    assert!(err.to_string().contains("displayname (403)"));

    let patch = CaldavCalendarPatch {
        id: "nope".into(),
        display_name: Some(Some("Renamed".into())),
        ..Default::default()
    };
    assert!(matches!(
        client
            .app
            .caldav_calendar_update(&mut client.session, &patch)
            .unwrap_err(),
        WebdavClientError::PropertiesRejected(_)
    ));
}

#[test]
fn a_property_the_server_never_mentions_fails_the_update() {
    // NOTE: iCloud answers a PROPPATCH on a collection that does not exist with
    // a 200 propstat carrying an empty prop, naming nothing, where RFC 4918
    // §9.2.1 wants a propstat per requested property.
    let silent = r#"<multistatus xmlns="DAV:">
      <response>
        <href>/dav/books/nope/</href>
        <propstat>
          <prop></prop>
          <status>HTTP/1.1 200 OK</status>
        </propstat>
      </response>
    </multistatus>"#;
    let mut client = discovered_client(vec![
        multistatus_response(silent),
        multistatus_response(silent),
    ]);

    let patch = CarddavAddressbookPatch {
        id: "nope".into(),
        display_name: Some(Some("Renamed".into())),
        description: Some(None),
        ..Default::default()
    };
    let err = client
        .app
        .carddav_addressbook_update(&mut client.session, &patch)
        .unwrap_err();

    assert!(matches!(
        err,
        WebdavClientError::PropertiesIgnored(ref ignored) if ignored.len() == 2
    ));
    assert!(err.to_string().contains("displayname"));
    assert!(err.to_string().contains("addressbook-description"));

    let patch = CaldavCalendarPatch {
        id: "nope".into(),
        description: Some(None),
        color: Some(None),
        ..Default::default()
    };
    let err = client
        .app
        .caldav_calendar_update(&mut client.session, &patch)
        .unwrap_err();

    assert!(matches!(
        err,
        WebdavClientError::PropertiesIgnored(ref ignored) if ignored.len() == 2
    ));
    assert!(err.to_string().contains("calendar-color"));
    assert!(err.to_string().contains("calendar-description"));
}

#[test]
fn card_methods_run_their_coroutines() {
    let mut client = discovered_client(vec![
        multistatus_response(CARDS_XML),
        multistatus_response(CARDS_XML),
        multistatus_response(CARDS_XML),
        multistatus_response(SYNC_XML),
        http_response("200 OK", &[("ETag", "\"etag-1\"")], "BEGIN:VCARD"),
        http_response("201 Created", &[("ETag", "\"etag-1\"")], ""),
        http_response("204 No Content", &[], ""),
        http_response("204 No Content", &[], ""),
    ]);

    let cards = client
        .app
        .carddav_card_list(
            &mut client.session,
            "contacts",
            &CarddavCardListOptions::default(),
        )
        .expect("list cards")
        .cards;
    assert_eq!(cards.first().unwrap().id, "alice.vcf");

    let refs = client
        .app
        .carddav_card_enum(&mut client.session, "contacts")
        .expect("enum cards");
    assert_eq!(refs.refs.first().unwrap().id, "alice.vcf");

    let fetched = client
        .app
        .carddav_card_multiget(&mut client.session, "contacts", &["alice.vcf"])
        .expect("multiget cards");
    assert_eq!(fetched.cards.len(), 1);

    let delta = client
        .app
        .carddav_card_sync(&mut client.session, "contacts", None, Default::default())
        .expect("initial sync");
    assert_eq!(delta.changed.len(), 1);
    assert_eq!(
        delta.sync_token.as_deref(),
        Some("http://example.org/ns/sync/42")
    );

    let body = client
        .app
        .carddav_card_read(&mut client.session, "contacts", "alice.vcf")
        .expect("read card");
    assert_eq!(body.etag.as_deref(), Some("etag-1"));

    let created = client
        .app
        .carddav_card_create(
            &mut client.session,
            "contacts",
            "alice",
            b"BEGIN:VCARD".to_vec(),
        )
        .expect("create card");
    assert_eq!(created.id, "alice");

    client
        .app
        .carddav_card_update(
            &mut client.session,
            "contacts",
            "alice.vcf",
            b"BEGIN:VCARD".to_vec(),
            Some("etag-1"),
        )
        .expect("update card");
    client
        .app
        .carddav_card_delete(&mut client.session, "contacts", "alice.vcf", None)
        .expect("delete card");
}

#[test]
fn listing_caches_the_reports_each_collection_advertises() {
    let books = r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:carddav">
      <d:response>
        <d:href>/dav/books/contacts/</d:href>
        <d:propstat>
          <d:prop>
            <d:resourcetype><d:collection/><c:addressbook/></d:resourcetype>
            <d:supported-report-set>
              <d:supported-report><d:report><c:addressbook-query/></d:report></d:supported-report>
            </d:supported-report-set>
          </d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
    </d:multistatus>"#;
    let calendars = r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
      <d:response>
        <d:href>/dav/calendars/personal/</d:href>
        <d:propstat>
          <d:prop>
            <d:resourcetype><d:collection/><c:calendar/></d:resourcetype>
            <d:supported-report-set>
              <d:supported-report><d:report><d:sync-collection/></d:report></d:supported-report>
            </d:supported-report-set>
          </d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
    </d:multistatus>"#;
    let mut client = discovered_client(vec![
        multistatus_response(books),
        multistatus_response(calendars),
    ]);

    client
        .app
        .carddav_addressbook_list(&mut client.session)
        .expect("list addressbooks");
    client
        .app
        .caldav_calendar_list(&mut client.session)
        .expect("list calendars");

    // NOTE: this is what a consumer reads to pick its enumeration, instead of
    // paying a failed REPORT to learn the same thing.
    let books = &client.session.addressbook_reports["contacts"];
    assert!(!books.contains("sync-collection"));
    assert!(books.contains("addressbook-query"));
    assert!(client.session.calendar_reports["personal"].contains("sync-collection"));
}

#[test]
fn sync_cards_enumerates_with_the_fallback_when_asked() {
    let listing = r#"<d:multistatus xmlns:d="DAV:">
      <d:response>
        <d:href>/dav/books/contacts/alice.vcf</d:href>
        <d:propstat>
          <d:prop><d:getetag>"etag-1"</d:getetag></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
    </d:multistatus>"#;
    let mut client = discovered_client(vec![multistatus_response(listing)]);

    let delta = client
        .app
        .carddav_card_sync(
            &mut client.session,
            "contacts",
            None,
            WebdavSyncCollectionOptions { fallback: true },
        )
        .expect("fallback enumeration");

    assert_eq!(delta.changed.len(), 1);
    assert!(delta.sync_token.is_none());
}

#[test]
fn an_unimplemented_report_is_recognised_through_either_path() {
    let body = r#"<d:error xmlns:d="DAV:"><d:supported-report/></d:error>"#;
    let refusal = || http_response("403 Forbidden", &[], body);
    let mut client = discovered_client(vec![refusal(), refusal(), refusal()]);

    // NOTE: the enumeration nests its send one level deeper than the query, so
    // a consumer matching one variant alone misses half the refusals.
    let enumerated = client
        .app
        .carddav_card_sync(&mut client.session, "contacts", None, Default::default())
        .unwrap_err();
    assert!(enumerated.is_unsupported_report());

    let queried = client
        .app
        .carddav_card_enum(&mut client.session, "contacts")
        .unwrap_err();
    assert!(queried.is_unsupported_report());

    let denied = client
        .app
        .carddav_addressbook_list(&mut client.session)
        .unwrap_err();
    assert!(
        !denied.is_unsupported_report(),
        "a PROPFIND refusal is not a missing report",
    );
}

#[test]
fn a_refused_duplicate_uid_is_recognised_on_create_and_update() {
    let body = r#"<d:error xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
      <c:no-uid-conflict><d:href>/dav/calendars/personal/other.ics</d:href></c:no-uid-conflict>
    </d:error>"#;
    let refusal = || http_response("409 Conflict", &[], body);
    let mut client = discovered_client(vec![refusal(), refusal(), refusal()]);

    let created = client
        .app
        .caldav_item_create(
            &mut client.session,
            "personal",
            "event-1.ics",
            b"BEGIN:VCALENDAR".to_vec(),
        )
        .unwrap_err();
    assert!(created.is_duplicate_uid());

    let updated = client
        .app
        .carddav_card_update(
            &mut client.session,
            "contacts",
            "alice.vcf",
            b"BEGIN:VCARD".to_vec(),
            None,
        )
        .unwrap_err();
    assert!(updated.is_duplicate_uid());

    // NOTE: the same status without the precondition is any of the other
    // conflicts a write meets, and the consumer has nothing to name.
    let mut client = discovered_client(vec![http_response("409 Conflict", &[], "")]);
    let locked = client
        .app
        .carddav_card_create(
            &mut client.session,
            "contacts",
            "alice.vcf",
            b"BEGIN:VCARD".to_vec(),
        )
        .unwrap_err();
    assert!(
        !locked.is_duplicate_uid(),
        "a bare conflict is not a duplicate UID",
    );
}

// --- closed connections ---

/// A server answering a PUT with `Connection: close`: the next request, a
/// write, goes on a fresh connection.
#[test]
fn a_request_after_the_server_closed_goes_on_a_fresh_connection() {
    let mut client = recording_client(vec![
        http_response("201 Created", &[("Connection", "close")], ""),
        http_response("204 No Content", &[], ""),
    ]);

    client
        .app
        .caldav_item_create(
            &mut client.session,
            "personal",
            "task-1.ics",
            b"BEGIN:VCALENDAR".to_vec(),
        )
        .expect("create item");
    client
        .app
        .caldav_item_delete(&mut client.session, "personal", "task-1.ics", None)
        .expect("delete item on a fresh connection");

    assert_eq!(client.app.modules.net.connects, 2);

    let lines: Vec<String> = sent(&client).into_iter().map(|(line, _)| line).collect();
    assert_eq!(
        lines,
        [
            "put /dav/calendars/personal/task-1.ics http/1.1",
            "delete /dav/calendars/personal/task-1.ics http/1.1",
        ]
    );
}

/// A session whose server kept the connection alive after `first`, then
/// answers with `next`.
fn kept_alive(next: impl IntoIterator<Item = Read>) -> Scripted {
    let first = Read::Bytes(http_response("201 Created", &[], ""));
    let mut client = recording_client(Vec::new());
    client.app = app(std::iter::once(first).chain(next));
    client
}

/// Runs the request the server keeps the connection alive after, then a
/// DELETE, returning the DELETE's result.
fn delete_after_create(client: &mut Scripted) -> Result<(), WebdavClientError> {
    client
        .app
        .caldav_item_create(&mut client.session, "personal", "task-0.ics", Vec::new())
        .expect("create item");
    client
        .app
        .caldav_item_delete(&mut client.session, "personal", "task-1.ics", None)
}

/// Runs the request the server keeps the connection alive after, then an
/// enumeration, a `REPORT` io-http's layer holds safe to send again.
fn enum_after_create(client: &mut Scripted) -> Result<(), WebdavClientError> {
    client
        .app
        .caldav_item_create(&mut client.session, "personal", "task-0.ics", Vec::new())
        .expect("create item");
    client
        .app
        .caldav_item_enum(&mut client.session, "personal", "")
        .map(|_| ())
}

/// An empty multistatus, answering an enumeration.
fn enumerated() -> Read {
    Read::Bytes(multistatus_response("<d:multistatus xmlns:d=\"DAV:\"/>"))
}

/// The server closed the connection it kept alive before reading the next
/// request: the layer sends it again once, on a new connection.
#[test]
fn a_client_given_a_way_to_reconnect_resends_once() {
    let mut client = kept_alive([Read::Bytes(Vec::new()), enumerated()]);

    enum_after_create(&mut client).expect("enumerate on a fresh connection");
    assert_eq!(client.app.modules.net.connects, 2);

    let written = client.app.modules.net.written_lowercase();
    let report = "report /dav/calendars/personal/ http/1.1\r\n";
    assert_eq!(written.matches(report).count(), 2, "{written}");
}

#[test]
fn a_write_meeting_a_reset_socket_is_resent() {
    let mut client = kept_alive([enumerated()]);
    client.app.modules.net.write_fails = 0;

    client
        .app
        .caldav_item_create(&mut client.session, "personal", "task-0.ics", Vec::new())
        .expect("create item");
    client.app.modules.net.write_fails = 1;
    client
        .app
        .caldav_item_enum(&mut client.session, "personal", "")
        .expect("enumerate on a fresh connection");
    assert_eq!(client.app.modules.net.connects, 2);
}

#[test]
fn a_read_meeting_a_reset_socket_is_resent() {
    let reset = Read::Fail(refused("connection reset"));
    let mut client = kept_alive([reset, enumerated()]);

    enum_after_create(&mut client).expect("enumerate on a fresh connection");
    assert_eq!(client.app.modules.net.connects, 2);
}

#[test]
fn a_request_is_resent_once_at_most() {
    let mut client = kept_alive([Read::Bytes(Vec::new()), Read::Bytes(Vec::new())]);

    let err = enum_after_create(&mut client).unwrap_err();
    assert!(err.http_send_error().is_some(), "{err:?}");
    assert_eq!(client.app.modules.net.connects, 2);
}

#[test]
fn a_failed_reconnect_surfaces() {
    let mut client = kept_alive([Read::Bytes(Vec::new())]);
    client.app.modules.net.max_connects = Some(1);

    let err = enum_after_create(&mut client).unwrap_err();
    assert!(
        matches!(err.http_send_error(), Some(HttpSendError::Connect(_))),
        "{err:?}"
    );
}

/// A WebDAV write lost on a reused connection fails, sent once: io-http's
/// layer sends no write again, its first attempt having perhaps landed.
#[test]
fn a_write_lost_on_a_reused_connection_is_sent_once() {
    let mut client = kept_alive([Read::Bytes(Vec::new())]);

    client
        .app
        .caldav_item_create(&mut client.session, "personal", "task-0.ics", Vec::new())
        .expect("create item");

    let patch = CaldavCalendarPatch {
        id: "work".into(),
        display_name: Some(Some("Work".into())),
        ..Default::default()
    };
    let err = client
        .app
        .caldav_calendar_update(&mut client.session, &patch)
        .unwrap_err();
    assert!(err.http_send_error().is_some(), "{err:?}");
    assert_eq!(client.app.modules.net.connects, 1);

    let written = client.app.modules.net.written_lowercase();
    let proppatch = "proppatch /dav/calendars/work/ http/1.1\r\n";
    assert_eq!(written.matches(proppatch).count(), 1, "{written}");
}

/// A create lost on a reused connection fails with the network error that
/// lost it, the `PUT` written once and no new connection opened: its first
/// attempt may have landed, and a resend would read a 412 from the
/// `If-None-Match: *` it carries. The 412 scripted after the loss is never
/// read.
#[test]
fn a_create_lost_on_a_reused_connection_fails_with_the_network_error() {
    let precondition = Read::Bytes(http_response("412 Precondition Failed", &[], ""));
    let mut client = kept_alive([Read::Bytes(Vec::new()), precondition]);

    client
        .app
        .caldav_item_create(&mut client.session, "personal", "task-0.ics", Vec::new())
        .expect("create item");
    let err = client
        .app
        .caldav_item_create(
            &mut client.session,
            "personal",
            "task-1.ics",
            b"BEGIN:VCALENDAR".to_vec(),
        )
        .unwrap_err();

    let written = client.app.modules.net.written_lowercase();
    let put = "put /dav/calendars/personal/task-1.ics http/1.1\r\n";
    assert_eq!(written.matches(put).count(), 1, "{written}");
    assert!(written.contains("if-none-match: *"), "{written}");
    assert_eq!(client.app.modules.net.connects, 1);
    assert!(
        matches!(
            err.http_send_error(),
            Some(HttpSendError::Send(Http11SendError::Eof))
        ),
        "{err:?}"
    );
    assert!(!err.is_duplicate_uid());
}

/// The same for a `DELETE`, which a resend would answer with a 404.
#[test]
fn a_delete_lost_on_a_reused_connection_fails_with_the_network_error() {
    let missing = Read::Bytes(http_response("404 Not Found", &[], ""));
    let mut client = kept_alive([Read::Bytes(Vec::new()), missing]);

    let err = delete_after_create(&mut client).unwrap_err();

    let written = client.app.modules.net.written_lowercase();
    let delete = "delete /dav/calendars/personal/task-1.ics http/1.1\r\n";
    assert_eq!(written.matches(delete).count(), 1, "{written}");
    assert_eq!(client.app.modules.net.connects, 1);
    assert!(
        matches!(
            err.http_send_error(),
            Some(HttpSendError::Send(Http11SendError::Eof))
        ),
        "{err:?}"
    );
}

/// A discovery `PROPFIND` lost on a reused connection is sent again too, a
/// safe method io-http's layer resends.
#[test]
fn a_discovery_request_is_resent_too() {
    let principal = Read::Bytes(multistatus_response(PRINCIPAL_XML));
    let mut client = kept_alive([Read::Bytes(Vec::new()), principal]);
    client.session.base_url = base();

    client
        .app
        .caldav_item_create(&mut client.session, "personal", "task-0.ics", Vec::new())
        .expect("create item");
    let url = client
        .app
        .webdav_current_user_principal(&mut client.session)
        .expect("principal");
    assert_eq!(url.path(), "/principals/alice/");
}

/// A coroutine the caller runs through the session goes through the same
/// layer, a `REPORT` and a `PROPFIND` lost on a reused connection sent again.
#[test]
fn a_coroutine_the_caller_runs_is_resent_too() {
    let lost = || Read::Bytes(Vec::new());
    let answer = || Read::Bytes(multistatus_response(PRINCIPAL_XML));
    let mut client = kept_alive([lost(), answer(), lost(), answer()]);

    client
        .app
        .caldav_item_create(&mut client.session, "personal", "task-0.ics", Vec::new())
        .expect("create item");

    let session = &mut client.session;
    let multistatus = client
        .app
        .run(|io| {
            session.run(io, async |http, base, auth, ua| {
                let path = "/dav/calendars/personal/";
                let body = b"<C:calendar-query/>".to_vec();
                webdav_report::<WebdavMultistatus, _>(http, base, auth, ua, path, 1, body).await
            })
        })
        .expect("report on a fresh connection");
    assert_eq!(multistatus.responses.len(), 1);

    let session = &mut client.session;
    client
        .app
        .run(|io| {
            session.run(io, async |http, base, auth, ua| {
                let props = &[RESOURCETYPE];
                let path = "/dav/calendars/";
                webdav_propfind::<WebdavMultistatus, _>(http, base, auth, ua, path, 0, props).await
            })
        })
        .expect("propfind on a fresh connection");

    let written = client.app.modules.net.written_lowercase();
    assert_eq!(
        written
            .matches("report /dav/calendars/personal/ http/1.1\r\n")
            .count(),
        2
    );
    assert_eq!(
        written
            .matches("propfind /dav/calendars/ http/1.1\r\n")
            .count(),
        2
    );
}

/// A coroutine the caller builds runs through the session as its commands
/// do, with its base URL, credential and `User-Agent`.
#[test]
fn a_coroutine_the_caller_runs_goes_through_the_session() {
    let mut client = recording_client(vec![multistatus_response(PRINCIPAL_XML)]);
    client.session.http_auth = Some(bearer_auth("t0ken"));
    client.session.user_agent = "io-webdav/test".into();

    let session = &mut client.session;
    let multistatus = client
        .app
        .run(|io| {
            session.run(io, async |http, base, auth, ua| {
                let path = "/dav/calendars/personal/";
                let body = b"<C:calendar-query/>".to_vec();
                webdav_report::<WebdavMultistatus, _>(http, base, auth, ua, path, 1, body).await
            })
        })
        .expect("report");
    assert_eq!(multistatus.responses.len(), 1);

    let written = client.app.modules.net.written_lowercase();
    assert!(written.starts_with("report /dav/calendars/personal/ http/1.1\r\n"));
    assert!(written.contains("\r\nauthorization: bearer t0ken\r\n"));
    assert!(written.contains("\r\nuser-agent: io-webdav/test\r\n"));
}

#[test]
fn collection_requests_keep_the_trailing_slash() {
    let empty = || multistatus_response("<d:multistatus xmlns:d=\"DAV:\"/>");
    let mut client = recording_client(vec![empty(), empty()]);

    client
        .app
        .caldav_item_enum(&mut client.session, "personal", "")
        .expect("enum items");
    client
        .app
        .carddav_card_enum(&mut client.session, "contacts")
        .expect("enum cards");

    let written = String::from_utf8(client.app.modules.net.written.clone()).unwrap();
    assert!(
        written.starts_with("REPORT /dav/calendars/personal/ HTTP/1.1\r\n"),
        "{written}",
    );
    assert!(written.contains("REPORT /dav/books/contacts/ HTTP/1.1\r\n"));
}

#[test]
fn move_item_addresses_both_calendars() {
    let mut client = recording_client(vec![http_response("201 Created", &[], "")]);

    let moved = client
        .app
        .caldav_item_move(
            &mut client.session,
            "personal",
            "task-1.ics",
            "/caldav/v2/team%40g/events",
            Some("etag-1"),
        )
        .expect("move item");
    assert_eq!(moved.id, "task-1.ics");

    let written = String::from_utf8(client.app.modules.net.written.clone()).unwrap();
    assert!(written.starts_with("MOVE /dav/calendars/personal/task-1.ics HTTP/1.1\r\n"));
    assert!(written.to_lowercase().contains(
        "\r\ndestination: https://dav.example.org/caldav/v2/team%40g/events/task-1.ics\r\n"
    ));
}

#[test]
fn a_collection_id_climbing_out_of_the_home_set_sends_nothing() {
    let mut client = recording_client(Vec::new());
    let opts = CarddavCardListOptions::default();

    for &id in CLIMBING_COLLECTION_IDS {
        let calendar = CaldavCalendar {
            id: id.into(),
            ..Default::default()
        };
        let addressbook = CarddavAddressbook {
            id: id.into(),
            ..Default::default()
        };
        let patch = CarddavAddressbookPatch {
            id: id.into(),
            ..Default::default()
        };
        let calendar_patch = CaldavCalendarPatch {
            id: id.into(),
            ..Default::default()
        };

        let refusals = [
            client
                .app
                .caldav_calendar_create(&mut client.session, &calendar)
                .unwrap_err(),
            client
                .app
                .caldav_calendar_update(&mut client.session, &calendar_patch)
                .unwrap_err(),
            client
                .app
                .caldav_calendar_delete(&mut client.session, id)
                .unwrap_err(),
            client
                .app
                .caldav_item_list(&mut client.session, id, "")
                .unwrap_err(),
            client
                .app
                .caldav_item_enum(&mut client.session, id, "")
                .unwrap_err(),
            client
                .app
                .caldav_item_sync(&mut client.session, id, None, Default::default())
                .unwrap_err(),
            client
                .app
                .caldav_item_multiget(&mut client.session, id, &["e.ics"])
                .unwrap_err(),
            client
                .app
                .caldav_item_read(&mut client.session, id, "e.ics")
                .unwrap_err(),
            client
                .app
                .caldav_item_delete(&mut client.session, id, "e.ics", None)
                .unwrap_err(),
            client
                .app
                .caldav_item_move(&mut client.session, "personal", "e.ics", id, None)
                .unwrap_err(),
            client
                .app
                .carddav_addressbook_create(&mut client.session, &addressbook)
                .unwrap_err(),
            client
                .app
                .carddav_addressbook_update(&mut client.session, &patch)
                .unwrap_err(),
            client
                .app
                .carddav_addressbook_delete(&mut client.session, id)
                .unwrap_err(),
            client
                .app
                .carddav_card_list(&mut client.session, id, &opts)
                .unwrap_err(),
            client
                .app
                .carddav_card_enum(&mut client.session, id)
                .unwrap_err(),
            client
                .app
                .carddav_card_sync(&mut client.session, id, None, Default::default())
                .unwrap_err(),
            client
                .app
                .carddav_card_multiget(&mut client.session, id, &["c.vcf"])
                .unwrap_err(),
            client
                .app
                .carddav_card_read(&mut client.session, id, "c.vcf")
                .unwrap_err(),
            client
                .app
                .carddav_card_delete(&mut client.session, id, "c.vcf", None)
                .unwrap_err(),
        ];

        for err in refusals {
            assert_refused(err, id);
        }
    }

    assert!(client.app.modules.net.written.is_empty());
}

#[test]
fn a_resource_id_climbing_out_of_its_collection_sends_nothing() {
    let mut client = recording_client(Vec::new());

    for &id in CLIMBING_RESOURCE_IDS {
        let refusals = [
            client
                .app
                .caldav_item_read(&mut client.session, "personal", id)
                .unwrap_err(),
            client
                .app
                .caldav_item_create(&mut client.session, "personal", id, Vec::new())
                .unwrap_err(),
            client
                .app
                .caldav_item_update(&mut client.session, "personal", id, Vec::new(), None)
                .unwrap_err(),
            client
                .app
                .caldav_item_move(&mut client.session, "personal", id, "work", None)
                .unwrap_err(),
            client
                .app
                .caldav_item_delete(&mut client.session, "personal", id, None)
                .unwrap_err(),
            client
                .app
                .caldav_item_multiget(&mut client.session, "personal", &["e.ics", id])
                .unwrap_err(),
            client
                .app
                .carddav_card_read(&mut client.session, "contacts", id)
                .unwrap_err(),
            client
                .app
                .carddav_card_create(&mut client.session, "contacts", id, Vec::new())
                .unwrap_err(),
            client
                .app
                .carddav_card_update(&mut client.session, "contacts", id, Vec::new(), None)
                .unwrap_err(),
            client
                .app
                .carddav_card_delete(&mut client.session, "contacts", id, None)
                .unwrap_err(),
            client
                .app
                .carddav_card_multiget(&mut client.session, "contacts", &[id])
                .unwrap_err(),
        ];

        for err in refusals {
            assert_refused(err, id);
        }
    }

    assert!(client.app.modules.net.written.is_empty());
}

#[test]
fn a_clean_id_addresses_the_path_it_did_before() {
    let empty = || multistatus_response("<d:multistatus xmlns:d=\"DAV:\"/>");
    let deleted = || http_response("204 No Content", &[], "");
    let mut client = recording_client(vec![
        deleted(),
        deleted(),
        deleted(),
        multistatus_response(PROPPATCH_OK_XML),
        empty(),
        deleted(),
    ]);

    client
        .app
        .carddav_addressbook_delete(&mut client.session, "contacts")
        .expect("relative id");
    client
        .app
        .carddav_addressbook_delete(&mut client.session, "team/")
        .expect("trailing slash");
    client
        .app
        .caldav_calendar_delete(&mut client.session, "/caldav/v2/team%40g/events")
        .expect("absolute id");

    let patch = CaldavCalendarPatch {
        id: "/caldav/v2/team%40g/events/".into(),
        display_name: Some(Some("Team".into())),
        ..Default::default()
    };
    client
        .app
        .caldav_calendar_update(&mut client.session, &patch)
        .expect("absolute update");
    client
        .app
        .caldav_item_list(&mut client.session, "personal", "")
        .expect("relative listing");
    client
        .app
        .caldav_item_delete(&mut client.session, "personal", "/a...b.ics", None)
        .expect("leading slash");

    // NOTE: a body runs into the next request line, so lines are searched.
    let written = String::from_utf8(client.app.modules.net.written.clone()).unwrap();
    let mut rest = written.as_str();
    for line in [
        "DELETE /dav/books/contacts/",
        "DELETE /dav/books/team/",
        "DELETE /caldav/v2/team%40g/events/",
        "PROPPATCH /caldav/v2/team%40g/events/",
        "REPORT /dav/calendars/personal/",
        "DELETE /dav/calendars/personal/a...b.ics",
    ] {
        let at = rest
            .find(&format!("{line} HTTP/1.1\r\n"))
            .unwrap_or_else(|| panic!("{line} not sent in order: {written}"));
        rest = &rest[at + line.len()..];
    }
}

#[test]
fn an_id_holding_reserved_bytes_is_sent_percent_encoded() {
    let empty = || multistatus_response("<d:multistatus xmlns:d=\"DAV:\"/>");
    let deleted = || http_response("204 No Content", &[], "");
    let mut client = recording_client(vec![
        http_response("201 Created", &[], ""),
        deleted(),
        deleted(),
        deleted(),
        deleted(),
        deleted(),
        empty(),
    ]);

    let addressbook = CarddavAddressbook {
        id: "My Book".into(),
        ..Default::default()
    };
    client
        .app
        .carddav_addressbook_create(&mut client.session, &addressbook)
        .expect("space");
    client
        .app
        .carddav_addressbook_delete(&mut client.session, "a\\b")
        .expect("backslash");
    client
        .app
        .caldav_calendar_delete(&mut client.session, "50%off")
        .expect("bare percent");
    client
        .app
        .caldav_item_delete(&mut client.session, "personal", "a|b^[c].ics", None)
        .expect("brackets");
    // NOTE: a listed id is already encoded, and pchar stays raw.
    let listed = "Caf%C3%A9%20(1)+x@y;z=1.vcf";
    client
        .app
        .carddav_card_delete(&mut client.session, "contacts", listed, None)
        .expect("listed");
    client
        .app
        .caldav_item_delete(
            &mut client.session,
            "personal",
            &encode_id("50% off/été?.ics"),
            None,
        )
        .expect("minted");
    client
        .app
        .carddav_card_multiget(&mut client.session, "contacts", &["My Card.vcf"])
        .expect("multiget");

    // NOTE: a body runs into the next request line, so lines are searched.
    let written = String::from_utf8(client.app.modules.net.written.clone()).unwrap();
    let mut rest = written.as_str();
    for line in [
        "MKCOL /dav/books/My%20Book/ HTTP/1.1\r\n",
        "DELETE /dav/books/a%5Cb/ HTTP/1.1\r\n",
        "DELETE /dav/calendars/50%25off/ HTTP/1.1\r\n",
        "DELETE /dav/calendars/personal/a%7Cb%5E%5Bc%5D.ics HTTP/1.1\r\n",
        "DELETE /dav/books/contacts/Caf%C3%A9%20(1)+x@y;z=1.vcf HTTP/1.1\r\n",
        "DELETE /dav/calendars/personal/50%25%20off%2F%C3%A9t%C3%A9%3F.ics HTTP/1.1\r\n",
        "REPORT /dav/books/contacts/ HTTP/1.1\r\n",
        "<D:href>/dav/books/contacts/My%20Card.vcf</D:href>",
    ] {
        let at = rest
            .find(line)
            .unwrap_or_else(|| panic!("{line:?} not sent in order: {written}"));
        rest = &rest[at + line.len()..];
    }
}

#[test]
fn an_id_round_trips_through_create_list_and_address() {
    let books = r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:carddav">
      <d:response>
        <d:href>/dav/books/My%20Book/</d:href>
        <d:propstat>
          <d:prop><d:resourcetype><d:collection/><c:addressbook/></d:resourcetype></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
      <d:response>
        <d:href>/dav/books/a%2Fb/</d:href>
        <d:propstat>
          <d:prop><d:resourcetype><d:collection/><c:addressbook/></d:resourcetype></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
    </d:multistatus>"#;
    let cards = r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:carddav">
      <d:response>
        <d:href>/dav/books/My%20Book/Caf%C3%A9%201.vcf</d:href>
        <d:propstat>
          <d:prop>
            <d:getetag>"1"</d:getetag>
            <c:address-data>BEGIN:VCARD</c:address-data>
          </d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
    </d:multistatus>"#;

    let mut client = recording_client(vec![
        http_response("201 Created", &[], ""),
        multistatus_response(books),
        http_response("201 Created", &[], ""),
        multistatus_response(cards),
        http_response("204 No Content", &[], ""),
        http_response("204 No Content", &[], ""),
    ]);

    let addressbook = CarddavAddressbook {
        id: "My Book".into(),
        ..Default::default()
    };
    client
        .app
        .carddav_addressbook_create(&mut client.session, &addressbook)
        .expect("create");

    let ids: Vec<String> = client
        .app
        .carddav_addressbook_list(&mut client.session)
        .expect("list")
        .into_iter()
        .map(|book| book.id)
        .collect();
    // NOTE: a decoded slash would name another path: that id stays as served.
    assert_eq!(ids, ["My Book", "a%2Fb"]);

    let created = client
        .app
        .carddav_card_create(
            &mut client.session,
            "My Book",
            "Café 1.vcf",
            b"BEGIN:VCARD".to_vec(),
        )
        .expect("create card");
    assert_eq!(created.id, "Café 1.vcf");

    let listed = client
        .app
        .carddav_card_list(
            &mut client.session,
            "My Book",
            &CarddavCardListOptions::default(),
        )
        .expect("list cards");
    let card = listed.cards.first().unwrap();
    assert_eq!(card.id, "Café 1.vcf");

    client
        .app
        .carddav_card_delete(&mut client.session, "My Book", &card.id, None)
        .expect("delete card");
    client
        .app
        .carddav_addressbook_delete(&mut client.session, &ids[0])
        .expect("delete");

    let written = String::from_utf8(client.app.modules.net.written.clone()).unwrap();
    let mut rest = written.as_str();
    for line in [
        "MKCOL /dav/books/My%20Book/ HTTP/1.1\r\n",
        "PROPFIND /dav/books/ HTTP/1.1\r\n",
        "PUT /dav/books/My%20Book/Caf%C3%A9%201.vcf HTTP/1.1\r\n",
        "REPORT /dav/books/My%20Book/ HTTP/1.1\r\n",
        "DELETE /dav/books/My%20Book/Caf%C3%A9%201.vcf HTTP/1.1\r\n",
        "DELETE /dav/books/My%20Book/ HTTP/1.1\r\n",
    ] {
        let at = rest
            .find(line)
            .unwrap_or_else(|| panic!("{line:?} not sent in order: {written}"));
        rest = &rest[at + line.len()..];
    }
}

/// Asserts `err` is the refusal of `id`.
fn assert_refused(err: WebdavClientError, id: &str) {
    let WebdavClientError::InvalidId(refused) = err else {
        panic!("expected the refusal of {id:?}, got {err:?}");
    };
    assert_eq!(refused, WebdavIdError(id.to_string()));
}

fn assert_send<T: Send>(_: T) {}

/// An asynchronous catalogue over the wire net module handing `responses`.
fn async_app(responses: impl IntoIterator<Item = Vec<u8>>) -> futures::App<'static> {
    let mut app = futures::App::new(&());
    let reads = responses.into_iter().map(Read::Bytes);
    app.modules.net.reads.extend(reads);
    app
}

/// The futures of the async commands move onto a spawned task.
#[test]
fn async_commands_are_send() {
    let mut app = async_app([]);
    let mut session = WebdavSession::new(base(), Some(SecretString::from("Bearer t")));
    let opts = CarddavCardListOptions::default();

    assert_send(app.webdav_current_user_principal(&mut session));
    assert_send(app.caldav_calendar_home_set(&mut session));
    assert_send(app.caldav_calendar_list(&mut session));
    assert_send(app.caldav_item_create(&mut session, "personal", "e.ics", Vec::new()));
    assert_send(app.caldav_item_multiget(&mut session, "personal", &["e.ics"]));
    assert_send(app.carddav_card_list(&mut session, "contacts", &opts));
    assert_send(app.carddav_card_sync(&mut session, "contacts", None, Default::default()));
}

/// The async commands check what the blocking ones check, before running
/// anything.
#[test]
fn async_commands_refuse_what_the_blocking_ones_refuse() {
    let mut app = async_app([]);
    let mut session = session();
    session.calendar_home_set = Some(base().join("/dav/calendars/").unwrap());

    let err = block_on(app.caldav_item_delete(&mut session, "personal", "..", None)).unwrap_err();
    assert_refused(err, "..");

    let err = block_on(app.carddav_addressbook_list(&mut session)).unwrap_err();
    assert!(matches!(err, WebdavClientError::MissingAddressbookHomeSet));
    assert!(app.modules.net.written.is_empty());
}

/// Polls `future` to completion on this thread; the wire net module never
/// waits.
fn block_on<F: std::future::Future>(future: F) -> F::Output {
    use std::{
        pin::pin,
        task::{Context, Poll, Waker},
    };

    let mut future = pin!(future);
    let mut cx = Context::from_waker(Waker::noop());

    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut cx) {
            return output;
        }
    }
}

/// The async commands discover as the blocking ones do, step by step, then
/// answer from the session's cache.
#[test]
fn async_discovery_runs_then_caches() {
    let mut app = async_app([
        multistatus_response(PRINCIPAL_XML),
        multistatus_response(CALENDAR_HOME_XML),
        multistatus_response(ADDRESSBOOK_HOME_XML),
    ]);
    let mut session = session();

    let home = block_on(app.caldav_calendar_home_set(&mut session)).expect("calendar home set");
    assert_eq!(home.as_str(), "https://dav.example.org/dav/calendars/");

    let home = block_on(app.carddav_addressbook_home_set(&mut session)).expect("book home set");
    assert_eq!(home.as_str(), "https://dav.example.org/dav/books/");

    let principal = block_on(app.webdav_current_user_principal(&mut session)).expect("principal");
    assert_eq!(principal.path(), "/principals/alice/");
    assert_eq!(
        block_on(app.caldav_calendar_home_set(&mut session)).unwrap(),
        home_calendars()
    );
    assert!(app.modules.net.reads.is_empty());

    let mut app = async_app([multistatus_response("<d:multistatus xmlns:d=\"DAV:\"/>")]);
    let mut session = self::session();
    let err = block_on(app.caldav_calendar_home_set(&mut session)).unwrap_err();
    assert!(
        matches!(err, WebdavClientError::MissingPrincipal),
        "{err:?}"
    );
}

fn home_calendars() -> Url {
    Url::parse("https://dav.example.org/dav/calendars/").unwrap()
}
