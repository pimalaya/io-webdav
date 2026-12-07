//! # Client surfaces
//!
//! Offline coverage of the client surfaces: every method of the trait pair is
//! run against canned HTTP responses, through io-http's layer over a scripted
//! network host, plus local TCP listeners for the std client.

#![cfg(feature = "client")]

mod common;

use std::{collections::VecDeque, future::Future};

use io_free::net::NetError;
use io_http::{
    client::HttpClientError,
    coroutine::{HttpOutput, HttpRedirectDecision, HttpSendError, HttpYield},
    rfc9112::send::Http11SendError,
};
use io_webdav::{
    client::{WebdavClient, WebdavClientAsync, WebdavContext, error::WebdavClientError},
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

/// A client answering its requests through io-http's layer over a scripted
/// network host, keeping the bytes written.
struct Scripted {
    wire: Wire,
    context: WebdavContext,
}

impl WebdavClient for Scripted {
    fn run<F, T, E>(&mut self, coroutine: F) -> Result<T, WebdavClientError>
    where
        F: Future<Output = Result<T, E>>,
        WebdavClientError: From<E>,
    {
        Ok(self.wire.run(coroutine)?)
    }

    fn context(&self) -> &WebdavContext {
        &self.context
    }

    fn context_mut(&mut self) -> &mut WebdavContext {
        &mut self.context
    }
}

fn base() -> Url {
    Url::parse("https://dav.example.org/").unwrap()
}

/// Client with nothing discovered, answering with `responses`.
fn scripted(responses: impl IntoIterator<Item = Vec<u8>>) -> Scripted {
    Scripted {
        wire: Wire::new(responses),
        context: WebdavContext::new(base(), None),
    }
}

/// Client with the whole discovery state pre-cached, so each method consumes
/// exactly one scripted response.
fn discovered_client(responses: Vec<Vec<u8>>) -> Scripted {
    let mut client = recording_client(responses);
    let principal = Url::parse("https://dav.example.org/principals/alice/").unwrap();
    client.context.principal_url = Some(principal);
    client
}

/// Client with both home sets cached, answering with `responses`.
fn recording_client(responses: Vec<Vec<u8>>) -> Scripted {
    let mut client = scripted(responses);
    let calendars = Url::parse("https://dav.example.org/dav/calendars/").unwrap();
    let books = Url::parse("https://dav.example.org/dav/books/").unwrap();
    client.context.calendar_home_set = Some(calendars);
    client.context.addressbook_home_set = Some(books);
    client
}

// --- construction and options ---

#[cfg(feature = "std")]
#[test]
fn new_applies_the_default_options() {
    use io_webdav::client::std::WebdavClientStd;

    let client = WebdavClientStd::new(base(), None, Default::default());
    assert!(client.context.user_agent.starts_with("io-webdav/"));
    assert!(client.context.principal_url.is_none());
    assert!(client.context.calendar_home_set.is_none());
    assert!(client.context.addressbook_home_set.is_none());

    let debug = format!("{client:?}");
    assert!(debug.contains("https://dav.example.org/"));
    assert!(debug.contains("user_agent"));
}

#[test]
fn auth_returns_the_active_scheme() {
    let mut client = scripted([]);
    assert!(client.http_auth().is_none());

    client.context.http_auth = Some(basic_auth("alice", "secret"));
    let auth = client.http_auth().map(secrecy::ExposeSecret::expose_secret);
    assert_eq!(auth, Some("Basic YWxpY2U6c2VjcmV0"));
}

/// Every request carries the credential, discovery included.
#[test]
fn every_request_carries_the_credential() {
    let mut client = scripted([
        multistatus_response(PRINCIPAL_XML),
        multistatus_response(CALENDAR_HOME_XML),
        multistatus_response(CALENDARS_XML),
    ]);
    client.context.http_auth = Some(bearer_auth("t0ken"));

    client.calendar_home_set().expect("discovery");
    client.calendar_list().expect("list calendars");

    let written = client.wire.written_lowercase();
    assert_eq!(
        written
            .matches("\r\nauthorization: bearer t0ken\r\n")
            .count(),
        3
    );
}

/// A client giving its credential through an `http_auth` of its own, the
/// context holding none.
struct Overriding {
    inner: Scripted,
    http_auth: SecretString,
}

impl WebdavClient for Overriding {
    fn run<F, T, E>(&mut self, coroutine: F) -> Result<T, WebdavClientError>
    where
        F: Future<Output = Result<T, E>>,
        WebdavClientError: From<E>,
    {
        self.inner.run(coroutine)
    }

    fn context(&self) -> &WebdavContext {
        &self.inner.context
    }

    fn context_mut(&mut self) -> &mut WebdavContext {
        &mut self.inner.context
    }

    fn http_auth(&self) -> Option<&SecretString> {
        Some(&self.http_auth)
    }
}

/// Every request carries what `http_auth` gives, an implementor overriding
/// it included: the discovery and the methods read the accessor, not the
/// context.
#[test]
fn every_request_carries_what_http_auth_gives() {
    let mut client = Overriding {
        inner: scripted([
            multistatus_response(PRINCIPAL_XML),
            multistatus_response(CALENDAR_HOME_XML),
            multistatus_response(CALENDARS_XML),
        ]),
        http_auth: bearer_auth("xyz"),
    };

    client.calendar_home_set().expect("discovery");
    client.calendar_list().expect("list calendars");

    let written = client.inner.wire.written_lowercase();
    let auth = "\r\nauthorization: bearer xyz\r\n";
    assert_eq!(written.matches(auth).count(), 3, "{written}");
}

/// The context and the std client show their URLs redacted, and never the
/// credential.
#[test]
fn the_context_debug_redacts_urls_and_the_credential() {
    let base = Url::parse("https://alice:hunter2@dav.example.org/dav/?token=s3cr3t").unwrap();
    let mut context = WebdavContext::new(base, Some(basic_auth("alice", "secret")));
    context.principal_url = Some(Url::parse("https://dav.example.org/p/?key=abc123").unwrap());

    let debug = format!("{context:?}");
    for secret in ["hunter2", "s3cr3t", "abc123", "YWxpY2U6c2VjcmV0"] {
        assert!(!debug.contains(secret), "{debug}");
    }
    assert!(debug.contains("dav.example.org"), "{debug}");

    #[cfg(feature = "std")]
    {
        use io_webdav::client::std::WebdavClientStd;

        let client = WebdavClientStd::from_parts(context, Default::default());
        let debug = format!("{client:?}");
        for secret in ["hunter2", "s3cr3t", "abc123", "YWxpY2U6c2VjcmV0"] {
            assert!(!debug.contains(secret), "{debug}");
        }
    }
}

/// The std client offers `http/1.1` through ALPN unless the options name
/// protocols of their own, which replace it.
#[cfg(feature = "std")]
#[test]
fn std_client_offers_http11_unless_the_options_name_protocols() {
    use io_webdav::client::std::{WebdavClientOptions, WebdavClientStd};

    let mut client = WebdavClientStd::new(base(), None, Default::default());
    assert_eq!(client.http().layer().alpn, ["http/1.1"]);
    assert_eq!(WebdavClientStd::default_alpn(), ["http/1.1"]);

    let mut opts = WebdavClientOptions::default();
    opts.tls.rustls.alpn = vec!["h2".to_string()];
    let mut client = WebdavClientStd::new(base(), None, opts);
    assert_eq!(client.http().layer().alpn, ["h2"]);
}

/// The std client waits 60 s for a read by default, as the family does.
#[cfg(feature = "std")]
#[test]
fn std_client_reads_with_a_deadline() {
    use std::time::Duration;

    use io_webdav::client::std::{WebdavClientOptions, WebdavClientStd};

    let opts = WebdavClientOptions::default();
    assert_eq!(opts.read_timeout, Some(Duration::from_secs(60)));

    let opts = WebdavClientOptions {
        read_timeout: Some(Duration::from_secs(5)),
        ..Default::default()
    };
    let mut client = WebdavClientStd::new(base(), None, opts);
    assert_eq!(client.http().read_timeout, Some(Duration::from_secs(5)));
}

/// A base URL with no host (no `http` URL lacks one, the URL parser refusing
/// it) is refused at the first request, no connection asked, and reads as no
/// network failure.
#[test]
fn connect_rejects_hostless_urls() {
    let mut client = scripted([]);
    client.context.base_url = Url::parse("data:,x").unwrap();

    let err = client.current_user_principal().unwrap_err();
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
    assert_eq!(client.wire.connects, 0);
}

#[test]
fn connect_rejects_unsupported_schemes() {
    let mut client = scripted([]);
    client.context.base_url = Url::parse("ftp://dav.example.org/").unwrap();

    let err = client.current_user_principal().unwrap_err();
    let WebdavClientError::WebdavFollowRedirects(WebdavFollowRedirectsError::Send(
        HttpSendError::UrlUnsupportedScheme(scheme),
    )) = err
    else {
        panic!("expected UrlUnsupportedScheme, got {err:?}");
    };
    assert_eq!(scheme, "ftp");
    assert_eq!(client.wire.connects, 0);
}

/// The std client opens plain TCP for an `http` base URL.
#[cfg(feature = "std")]
#[test]
fn connect_opens_plain_tcp_for_http() {
    use std::{io::Write, net::TcpListener};

    use io_webdav::client::std::WebdavClientStd;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind local listener");
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let line = read_request(&mut stream);
        let reply = multistatus_response(PRINCIPAL_XML);
        stream.write_all(&reply).unwrap();
        line
    });

    let url = Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();
    let mut client = WebdavClientStd::new(url, None, Default::default());
    let principal = client.current_user_principal().expect("discovery over TCP");

    assert_eq!(principal.path(), "/principals/alice/");
    assert_eq!(server.join().unwrap(), "propfind / http/1.1");
}

/// The std client fails an `https` request whose connection is refused as
/// `HttpSendError::Connect`, a network failure to retry later, no byte of
/// it written. The name is master's, whose test bound the refused port for
/// its TLS connect to fail fast: no TLS handshake is reached, so the test
/// covers the refused connection, not a TLS failure.
#[cfg(feature = "std")]
#[test]
fn connect_surfaces_tls_failures() {
    use std::net::TcpListener;

    use io_webdav::client::std::WebdavClientStd;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind local listener");
    let port = listener.local_addr().unwrap().port();
    drop(listener);

    let url = Url::parse(&format!("https://127.0.0.1:{port}/")).unwrap();
    let mut client = WebdavClientStd::new(url, None, Default::default());
    let err = client.current_user_principal().unwrap_err();
    assert!(
        matches!(err.http_send_error(), Some(HttpSendError::Connect(_))),
        "{err:?}"
    );
}

// --- discovery ---

#[test]
fn current_user_principal_discovers_then_caches() {
    let mut client = scripted([multistatus_response(PRINCIPAL_XML)]);

    let principal = client.current_user_principal().expect("discovery");
    assert_eq!(
        principal.as_str(),
        "https://dav.example.org/principals/alice/"
    );

    // NOTE: no scripted response left; a second call must hit the cache.
    let cached = client.current_user_principal().expect("cached");
    assert_eq!(cached, principal);
}

#[test]
fn current_user_principal_fails_on_an_empty_multistatus() {
    let empty = multistatus_response("<d:multistatus xmlns:d=\"DAV:\"/>");
    let mut client = scripted([empty]);
    let err = client.current_user_principal().unwrap_err();
    assert!(matches!(err, WebdavClientError::MissingPrincipal));
}

#[test]
fn calendar_home_set_runs_the_full_discovery_then_caches() {
    let mut client = scripted([
        multistatus_response(PRINCIPAL_XML),
        multistatus_response(CALENDAR_HOME_XML),
    ]);

    let home = client.calendar_home_set().expect("discovery");
    assert_eq!(home.as_str(), "https://dav.example.org/dav/calendars/");
    assert_eq!(client.calendar_home_set().expect("cached"), home);
}

#[test]
fn calendar_home_set_fails_on_an_empty_multistatus() {
    let mut client = scripted([
        multistatus_response(PRINCIPAL_XML),
        multistatus_response("<d:multistatus xmlns:d=\"DAV:\"/>"),
    ]);
    let err = client.calendar_home_set().unwrap_err();
    assert!(matches!(err, WebdavClientError::MissingCalendarHomeSet));
}

#[test]
fn addressbook_home_set_runs_the_full_discovery_then_caches() {
    let mut client = scripted([
        multistatus_response(PRINCIPAL_XML),
        multistatus_response(ADDRESSBOOK_HOME_XML),
    ]);

    let home = client.addressbook_home_set().expect("discovery");
    assert_eq!(home.as_str(), "https://dav.example.org/dav/books/");
    assert_eq!(client.addressbook_home_set().expect("cached"), home);
}

#[test]
fn addressbook_home_set_fails_on_an_empty_multistatus() {
    let mut client = scripted([
        multistatus_response(PRINCIPAL_XML),
        multistatus_response("<d:multistatus xmlns:d=\"DAV:\"/>"),
    ]);
    let err = client.addressbook_home_set().unwrap_err();
    assert!(matches!(err, WebdavClientError::MissingAddressbookHomeSet));
}

#[test]
fn methods_require_the_home_set_cache() {
    let mut client = scripted([]);

    let calendar = CaldavCalendar::default();
    assert!(matches!(
        client.calendar_list().unwrap_err(),
        WebdavClientError::MissingCalendarHomeSet
    ));
    assert!(matches!(
        client.calendar_create(&calendar).unwrap_err(),
        WebdavClientError::MissingCalendarHomeSet
    ));
    assert!(matches!(
        client
            .calendar_update(&CaldavCalendarPatch::default())
            .unwrap_err(),
        WebdavClientError::MissingCalendarHomeSet
    ));
    assert!(matches!(
        client.calendar_delete("personal").unwrap_err(),
        WebdavClientError::MissingCalendarHomeSet
    ));
    assert!(matches!(
        client.item_list("personal", "").unwrap_err(),
        WebdavClientError::MissingCalendarHomeSet
    ));

    let addressbook = CarddavAddressbook::default();
    assert!(matches!(
        client.addressbook_list().unwrap_err(),
        WebdavClientError::MissingAddressbookHomeSet
    ));
    assert!(matches!(
        client.addressbook_create(&addressbook).unwrap_err(),
        WebdavClientError::MissingAddressbookHomeSet
    ));
    assert!(matches!(
        client
            .addressbook_update(&CarddavAddressbookPatch::default())
            .unwrap_err(),
        WebdavClientError::MissingAddressbookHomeSet
    ));
    assert!(matches!(
        client.addressbook_delete("contacts").unwrap_err(),
        WebdavClientError::MissingAddressbookHomeSet
    ));
    assert!(matches!(
        client
            .card_list("contacts", &CarddavCardListOptions::default())
            .unwrap_err(),
        WebdavClientError::MissingAddressbookHomeSet
    ));
}

#[test]
fn http_failures_surface_as_send_errors() {
    let mut client = discovered_client(vec![http_response("403 Forbidden", &[], "denied")]);
    let err = client.calendar_list().unwrap_err();
    assert!(matches!(
        err,
        WebdavClientError::Send(WebdavSendError::HttpStatus { status: 403, .. })
    ));
}

#[test]
fn discovery_http_failures_surface_as_follow_redirects_errors() {
    let forbidden = http_response("403 Forbidden", &[], "denied");
    let mut client = scripted([forbidden]);
    let err = client.current_user_principal().unwrap_err();
    assert!(matches!(err, WebdavClientError::WebdavFollowRedirects(_)));
}

#[test]
fn discovery_redirects_surface_as_unexpected_with_the_target() {
    let redirect = http_response("301 Moved Permanently", &[("Location", "/dav/")], "");
    let mut client = scripted([redirect]);
    let err = client.current_user_principal().unwrap_err();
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
    assert!(unexpected(client.calendar_home_set().unwrap_err()));

    let mut client = scripted([multistatus_response(PRINCIPAL_XML), redirect()]);
    assert!(unexpected(client.addressbook_home_set().unwrap_err()));
}

/// A client whose host decides redirects as its script says: each run answers
/// with the next replies (io-http's layer left out), every request asked kept.
struct Deciding {
    runs: VecDeque<Vec<HttpOutput<'static>>>,
    asked: Vec<HttpYield>,
    context: WebdavContext,
}

impl Deciding {
    /// A client sending `t0ken`, answering its runs with `runs`.
    fn new(runs: impl IntoIterator<Item = Vec<HttpOutput<'static>>>) -> Self {
        Self {
            runs: runs.into_iter().collect(),
            asked: Vec::new(),
            context: WebdavContext::new(base(), Some(bearer_auth("t0ken"))),
        }
    }

    /// Each request sent, its URL and whether it carried the credential.
    fn sent(&self) -> Vec<(String, bool)> {
        self.asked
            .iter()
            .filter_map(|ask| match ask {
                HttpYield::Send(params) => Some(&params.request),
                _ => None,
            })
            .map(|request| {
                let auth = request
                    .headers
                    .iter()
                    .any(|(name, _)| name == "Authorization");
                (request.url.to_string(), auth)
            })
            .collect()
    }
}

impl WebdavClient for Deciding {
    fn run<F, T, E>(&mut self, coroutine: F) -> Result<T, WebdavClientError>
    where
        F: Future<Output = Result<T, E>>,
        WebdavClientError: From<E>,
    {
        let replies = self.runs.pop_front().unwrap_or_default();
        let run = script(coroutine, replies);
        self.asked.extend(run.asked);
        Ok(run.output?)
    }

    fn context(&self) -> &WebdavContext {
        &self.context
    }

    fn context_mut(&mut self) -> &mut WebdavContext {
        &mut self.context
    }
}

/// A discovery the host follows to another origin fails naming where it
/// ended: the client neither goes on there nor back to its base URL, whatever
/// the host decided for the credential.
#[test]
fn a_discovery_followed_to_another_origin_fails_naming_it() {
    for decision in [
        HttpRedirectDecision::FollowWithoutAuth,
        HttpRedirectDecision::FollowWithAuth,
    ] {
        let target = "https://other.example.org/dav/";
        let mut client = Deciding::new([vec![
            send_with(301, &[("Location", target)]),
            decide(decision),
            send(207, PRINCIPAL_XML.as_bytes()),
        ]]);

        let err = client.calendar_home_set().unwrap_err();
        let WebdavClientError::DiscoveryRelocated(url) = &err else {
            panic!("expected DiscoveryRelocated, got {err:?}");
        };
        assert_eq!(url.as_str(), target);
        assert!(err.http_send_error().is_none());
        assert!(client.context.principal_url.is_none());

        let with_auth = decision == HttpRedirectDecision::FollowWithAuth;
        let sent = client.sent();
        let expected = [
            ("https://dav.example.org/".to_string(), true),
            (target.to_string(), with_auth),
        ];
        assert_eq!(sent, expected);
    }
}

/// A home set discovery followed to another origin fails the same way, the
/// principal cached before it kept.
#[test]
fn a_home_set_discovery_followed_to_another_origin_fails_naming_it() {
    let target = "https://other.example.org/principals/alice/";
    let mut client = Deciding::new([
        vec![send(207, PRINCIPAL_XML.as_bytes())],
        vec![
            send_with(308, &[("Location", target)]),
            decide(HttpRedirectDecision::FollowWithoutAuth),
            send(207, ADDRESSBOOK_HOME_XML.as_bytes()),
        ],
    ]);

    let err = client.addressbook_home_set().unwrap_err();
    assert!(
        matches!(&err, WebdavClientError::DiscoveryRelocated(url) if url.as_str() == target),
        "{err:?}"
    );
    assert!(client.context.principal_url.is_some());
    assert!(client.context.addressbook_home_set.is_none());
    assert_eq!(client.sent().len(), 3);
}

/// A discovery the host follows on the base URL's origin goes on: the
/// principal resolves against the redirect target, a relative href included,
/// and the home set is asked at its path on the base URL.
#[test]
fn a_discovery_followed_on_its_origin_goes_on() {
    let principal = PRINCIPAL_XML.replace("/principals/alice/", "principals/alice/");
    let mut client = Deciding::new([
        vec![
            send_with(301, &[("Location", "/dav/")]),
            decide(HttpRedirectDecision::FollowWithAuth),
            send(207, principal.as_bytes()),
        ],
        vec![send(207, CALENDAR_HOME_XML.as_bytes())],
    ]);

    let home = client.calendar_home_set().expect("discovery");
    assert_eq!(home.as_str(), "https://dav.example.org/dav/calendars/");

    let principal = client.context.principal_url.as_ref().unwrap();
    assert_eq!(
        principal.as_str(),
        "https://dav.example.org/dav/principals/alice/"
    );

    let urls: Vec<String> = client.sent().into_iter().map(|(url, _)| url).collect();
    assert_eq!(
        urls,
        [
            "https://dav.example.org/",
            "https://dav.example.org/dav/",
            "https://dav.example.org/dav/principals/alice/",
        ]
    );
}

/// A principal the server names on another origin, as iCloud names its
/// partition host, is no relocation: nothing redirected the discovery, and
/// the client asks its path on the base URL.
#[test]
fn a_principal_named_on_another_origin_is_asked_on_the_base_url() {
    let partition = "https://p52-dav.example.org/principals/alice/";
    let principal = PRINCIPAL_XML.replace("/principals/alice/", partition);
    let mut client = Deciding::new([
        vec![send(207, principal.as_bytes())],
        vec![send(207, CALENDAR_HOME_XML.as_bytes())],
    ]);

    client.calendar_home_set().expect("discovery");
    let urls: Vec<String> = client.sent().into_iter().map(|(url, _)| url).collect();
    assert_eq!(
        urls,
        [
            "https://dav.example.org/",
            "https://dav.example.org/principals/alice/",
        ]
    );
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

/// A network failure reads as one through the client error, whatever the
/// method; a failure of WebDAV's own reads as none.
#[test]
fn io_failures_surface_as_io_errors() {
    let reset = || Read::Fail(refused("connection reset"));

    let mut client = Scripted {
        wire: Wire::steps([reset()]),
        context: WebdavContext::new(base(), None),
    };
    let err = client.current_user_principal().unwrap_err();
    assert!(
        matches!(err.http_send_error(), Some(HttpSendError::Net(_))),
        "{err:?}"
    );

    let mut client = Scripted {
        wire: Wire::steps([reset()]),
        context: WebdavContext::new(base(), None),
    };
    client.context.calendar_home_set = Some(base().join("/dav/calendars/").unwrap());
    let err = client.calendar_list().unwrap_err();
    assert!(err.http_send_error().is_some(), "{err:?}");

    let mut client = discovered_client(vec![b"".to_vec()]);
    let err = client
        .card_sync("contacts", None, Default::default())
        .unwrap_err();
    assert!(err.http_send_error().is_some(), "{err:?}");

    let mut client = discovered_client(vec![http_response("403 Forbidden", &[], "")]);
    let err = client.calendar_list().unwrap_err();
    assert!(err.http_send_error().is_none(), "{err:?}");
    assert!(
        WebdavClientError::MissingPrincipal
            .http_send_error()
            .is_none()
    );

    let transport = HttpClientError::Send(HttpSendError::Net(NetError::Interrupted));
    let err = WebdavClientError::Transport(Box::new(transport));
    assert!(matches!(
        err.http_send_error(),
        Some(HttpSendError::Net(NetError::Interrupted))
    ));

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
    let transport = HttpClientError::Send(HttpSendError::Net(NetError::Interrupted));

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
        Box::new(WebdavClientError::Transport(Box::new(transport))),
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

    let calendars = client.calendar_list().expect("list calendars");
    assert_eq!(calendars.first().unwrap().id, "personal");

    let calendar = CaldavCalendar {
        id: "work".into(),
        display_name: Some("Work".into()),
        ..Default::default()
    };
    client.calendar_create(&calendar).expect("create calendar");

    let patch = CaldavCalendarPatch {
        id: "work".into(),
        display_name: Some(Some("Work".into())),
        description: Some(None),
        ..Default::default()
    };
    client.calendar_update(&patch).expect("update calendar");
    client.calendar_delete("work").expect("delete calendar");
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

    let items = client.item_list("personal", "").expect("list items").items;
    assert_eq!(items.first().unwrap().id, "event-1.ics");

    let refs = client.item_enum("personal", "").expect("enum items");
    assert_eq!(refs.refs.first().unwrap().id, "event-1.ics");

    let fetched = client
        .item_multiget("personal", &["event-1.ics"])
        .expect("multiget items");
    assert_eq!(fetched.items.len(), 1);

    let delta = client
        .item_sync("personal", None, Default::default())
        .expect("initial sync");
    assert_eq!(delta.changed.len(), 1);
    assert_eq!(
        delta.sync_token.as_deref(),
        Some("http://example.org/ns/sync/7")
    );

    let body = client
        .item_read("personal", "event-1.ics")
        .expect("read item");
    assert_eq!(body.etag.as_deref(), Some("etag-1"));

    let created = client
        .item_create("personal", "event-1.ics", b"BEGIN:VCALENDAR".to_vec())
        .expect("create item");
    assert_eq!(created.id, "event-1.ics");

    client
        .item_update(
            "personal",
            "event-1.ics",
            b"BEGIN:VCALENDAR".to_vec(),
            Some("etag-1"),
        )
        .expect("update item");
    client
        .item_delete("personal", "event-1.ics", None)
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

    let addressbooks = client.addressbook_list().expect("list addressbooks");
    assert_eq!(addressbooks.first().unwrap().id, "contacts");

    let addressbook = CarddavAddressbook {
        id: "team".into(),
        display_name: Some("Team".into()),
        ..Default::default()
    };
    client
        .addressbook_create(&addressbook)
        .expect("create addressbook");

    let patch = CarddavAddressbookPatch {
        id: "team".into(),
        display_name: Some(Some("Team".into())),
        ..Default::default()
    };
    client
        .addressbook_update(&patch)
        .expect("update addressbook");
    client
        .addressbook_delete("team")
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
    let err = client.addressbook_update(&patch).unwrap_err();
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
        client.calendar_update(&patch).unwrap_err(),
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
    let err = client.addressbook_update(&patch).unwrap_err();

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
    let err = client.calendar_update(&patch).unwrap_err();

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
        .card_list("contacts", &CarddavCardListOptions::default())
        .expect("list cards")
        .cards;
    assert_eq!(cards.first().unwrap().id, "alice.vcf");

    let refs = client.card_enum("contacts").expect("enum cards");
    assert_eq!(refs.refs.first().unwrap().id, "alice.vcf");

    let fetched = client
        .card_multiget("contacts", &["alice.vcf"])
        .expect("multiget cards");
    assert_eq!(fetched.cards.len(), 1);

    let delta = client
        .card_sync("contacts", None, Default::default())
        .expect("initial sync");
    assert_eq!(delta.changed.len(), 1);
    assert_eq!(
        delta.sync_token.as_deref(),
        Some("http://example.org/ns/sync/42")
    );

    let body = client
        .card_read("contacts", "alice.vcf")
        .expect("read card");
    assert_eq!(body.etag.as_deref(), Some("etag-1"));

    let created = client
        .card_create("contacts", "alice", b"BEGIN:VCARD".to_vec())
        .expect("create card");
    assert_eq!(created.id, "alice");

    client
        .card_update(
            "contacts",
            "alice.vcf",
            b"BEGIN:VCARD".to_vec(),
            Some("etag-1"),
        )
        .expect("update card");
    client
        .card_delete("contacts", "alice.vcf", None)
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

    client.addressbook_list().expect("list addressbooks");
    client.calendar_list().expect("list calendars");

    // NOTE: this is what a consumer reads to pick its enumeration, instead of
    // paying a failed REPORT to learn the same thing.
    let books = &client.context.addressbook_reports["contacts"];
    assert!(!books.contains("sync-collection"));
    assert!(books.contains("addressbook-query"));
    assert!(client.context.calendar_reports["personal"].contains("sync-collection"));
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
        .card_sync(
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
        .card_sync("contacts", None, Default::default())
        .unwrap_err();
    assert!(enumerated.is_unsupported_report());

    let queried = client.card_enum("contacts").unwrap_err();
    assert!(queried.is_unsupported_report());

    let denied = client.addressbook_list().unwrap_err();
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
        .item_create("personal", "event-1.ics", b"BEGIN:VCALENDAR".to_vec())
        .unwrap_err();
    assert!(created.is_duplicate_uid());

    let updated = client
        .card_update("contacts", "alice.vcf", b"BEGIN:VCARD".to_vec(), None)
        .unwrap_err();
    assert!(updated.is_duplicate_uid());

    // NOTE: the same status without the precondition is any of the other
    // conflicts a write meets, and the consumer has nothing to name.
    let mut client = discovered_client(vec![http_response("409 Conflict", &[], "")]);
    let locked = client
        .card_create("contacts", "alice.vcf", b"BEGIN:VCARD".to_vec())
        .unwrap_err();
    assert!(
        !locked.is_duplicate_uid(),
        "a bare conflict is not a duplicate UID",
    );
}

// --- closed connections ---

/// Reads one HTTP request off `stream`: its head, then the body its
/// `Content-Length` announces. Returns the request line, lowercased.
#[cfg(feature = "std")]
fn read_request(stream: &mut std::net::TcpStream) -> String {
    use std::io::Read;

    let mut raw = Vec::new();
    let mut byte = [0u8; 1];
    while !raw.ends_with(b"\r\n\r\n") {
        if stream.read(&mut byte).unwrap() == 0 {
            return String::new();
        }
        raw.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&raw).to_lowercase();
    let length = head
        .lines()
        .find_map(|line| line.strip_prefix("content-length: "))
        .map_or(0, |n| n.trim().parse().unwrap());
    let mut body = vec![0u8; length];
    stream.read_exact(&mut body).unwrap();
    head.lines().next().unwrap_or_default().to_string()
}

/// Radicale's shape: a PUT answered with `Connection: close`, the next
/// request going on a fresh connection.
#[cfg(feature = "std")]
#[test]
fn a_connected_client_resends_a_request_after_the_server_closed() {
    use std::{io::Write, net::TcpListener};

    use io_webdav::client::std::WebdavClientStd;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind local listener");
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut first, _) = listener.accept().unwrap();
        let line = read_request(&mut first);
        let closed = http_response("201 Created", &[("Connection", "close")], "");
        first.write_all(&closed).unwrap();
        drop(first);

        let (mut second, _) = listener.accept().unwrap();
        let resent = read_request(&mut second);
        let deleted = http_response("204 No Content", &[], "");
        second.write_all(&deleted).unwrap();
        (line, resent)
    });

    let url = Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();
    let mut client = WebdavClientStd::new(url.clone(), None, Default::default());
    client.context.calendar_home_set = Some(url.join("/dav/calendars/").unwrap());

    client
        .item_create("personal", "task-1.ics", b"BEGIN:VCALENDAR".to_vec())
        .expect("create item");
    client
        .item_delete("personal", "task-1.ics", None)
        .expect("delete item on a fresh connection");

    let (line, resent) = server.join().unwrap();
    assert_eq!(line, "put /dav/calendars/personal/task-1.ics http/1.1");
    assert_eq!(resent, "delete /dav/calendars/personal/task-1.ics http/1.1");
}

/// A client whose server kept the connection alive after `first`, then
/// answers with `next`.
fn kept_alive(next: impl IntoIterator<Item = Read>) -> Scripted {
    let first = Read::Bytes(http_response("201 Created", &[], ""));
    let mut client = recording_client(Vec::new());
    client.wire = Wire::steps(std::iter::once(first).chain(next));
    client
}

/// Runs the request the server keeps the connection alive after, then a
/// DELETE, returning the DELETE's result.
fn delete_after_create(client: &mut Scripted) -> Result<(), WebdavClientError> {
    client
        .item_create("personal", "task-0.ics", Vec::new())
        .expect("create item");
    client.item_delete("personal", "task-1.ics", None)
}

/// Runs the request the server keeps the connection alive after, then an
/// enumeration, a `REPORT` io-http's layer holds safe to send again.
fn enum_after_create(client: &mut Scripted) -> Result<(), WebdavClientError> {
    client
        .item_create("personal", "task-0.ics", Vec::new())
        .expect("create item");
    client.item_enum("personal", "").map(|_| ())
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
    assert_eq!(client.wire.connects, 2);

    let written = client.wire.written_lowercase();
    let report = "report /dav/calendars/personal/ http/1.1\r\n";
    assert_eq!(written.matches(report).count(), 2, "{written}");
}

#[test]
fn a_write_meeting_a_reset_socket_is_resent() {
    let mut client = kept_alive([enumerated()]);
    client.wire.write_fails = 0;

    client
        .item_create("personal", "task-0.ics", Vec::new())
        .expect("create item");
    client.wire.write_fails = 1;
    client
        .item_enum("personal", "")
        .expect("enumerate on a fresh connection");
    assert_eq!(client.wire.connects, 2);
}

#[test]
fn a_read_meeting_a_reset_socket_is_resent() {
    let reset = Read::Fail(refused("connection reset"));
    let mut client = kept_alive([reset, enumerated()]);

    enum_after_create(&mut client).expect("enumerate on a fresh connection");
    assert_eq!(client.wire.connects, 2);
}

#[test]
fn a_request_is_resent_once_at_most() {
    let mut client = kept_alive([Read::Bytes(Vec::new()), Read::Bytes(Vec::new())]);

    let err = enum_after_create(&mut client).unwrap_err();
    assert!(err.http_send_error().is_some(), "{err:?}");
    assert_eq!(client.wire.connects, 2);
}

#[test]
fn a_failed_reconnect_surfaces() {
    let mut client = kept_alive([Read::Bytes(Vec::new())]);
    client.wire.max_connects = Some(1);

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
        .item_create("personal", "task-0.ics", Vec::new())
        .expect("create item");

    let patch = CaldavCalendarPatch {
        id: "work".into(),
        display_name: Some(Some("Work".into())),
        ..Default::default()
    };
    let err = client.calendar_update(&patch).unwrap_err();
    assert!(err.http_send_error().is_some(), "{err:?}");
    assert_eq!(client.wire.connects, 1);

    let written = client.wire.written_lowercase();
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
        .item_create("personal", "task-0.ics", Vec::new())
        .expect("create item");
    let err = client
        .item_create("personal", "task-1.ics", b"BEGIN:VCALENDAR".to_vec())
        .unwrap_err();

    let written = client.wire.written_lowercase();
    let put = "put /dav/calendars/personal/task-1.ics http/1.1\r\n";
    assert_eq!(written.matches(put).count(), 1, "{written}");
    assert!(written.contains("if-none-match: *"), "{written}");
    assert_eq!(client.wire.connects, 1);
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

    let written = client.wire.written_lowercase();
    let delete = "delete /dav/calendars/personal/task-1.ics http/1.1\r\n";
    assert_eq!(written.matches(delete).count(), 1, "{written}");
    assert_eq!(client.wire.connects, 1);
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
    client.context.base_url = base();

    client
        .item_create("personal", "task-0.ics", Vec::new())
        .expect("create item");
    let url = client.current_user_principal().expect("principal");
    assert_eq!(url.path(), "/principals/alice/");
}

/// A coroutine the caller runs through the client goes through the same
/// layer, a `REPORT` and a `PROPFIND` lost on a reused connection sent again.
#[test]
fn a_coroutine_the_caller_runs_is_resent_too() {
    let lost = || Read::Bytes(Vec::new());
    let answer = || Read::Bytes(multistatus_response(PRINCIPAL_XML));
    let mut client = kept_alive([lost(), answer(), lost(), answer()]);

    client
        .item_create("personal", "task-0.ics", Vec::new())
        .expect("create item");

    let base = client.context.base_url.clone();
    let report = webdav_report::<WebdavMultistatus, _>(
        IO,
        &base,
        None,
        "io-webdav/test",
        "/dav/calendars/personal/",
        1,
        b"<C:calendar-query/>".to_vec(),
    );
    let multistatus = client.run(report).expect("report on a fresh connection");
    assert_eq!(multistatus.responses.len(), 1);

    let propfind = webdav_propfind::<WebdavMultistatus, _>(
        IO,
        &base,
        None,
        "io-webdav/test",
        "/dav/calendars/",
        0,
        &[RESOURCETYPE],
    );
    client
        .run(propfind)
        .expect("propfind on a fresh connection");

    let written = client.wire.written_lowercase();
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

/// A coroutine the caller builds runs through the client as its methods do.
#[test]
fn a_coroutine_the_caller_runs_goes_through_the_client() {
    let mut client = recording_client(vec![multistatus_response(PRINCIPAL_XML)]);

    let base = client.context.base_url.clone();
    let report = webdav_report::<WebdavMultistatus, _>(
        IO,
        &base,
        None,
        "io-webdav/test",
        "/dav/calendars/personal/",
        1,
        b"<C:calendar-query/>".to_vec(),
    );
    let multistatus = client.run(report).expect("report");
    assert_eq!(multistatus.responses.len(), 1);

    let written = client.wire.written_lowercase();
    assert!(written.starts_with("report /dav/calendars/personal/ http/1.1\r\n"));
}

#[test]
fn collection_requests_keep_the_trailing_slash() {
    let empty = || multistatus_response("<d:multistatus xmlns:d=\"DAV:\"/>");
    let mut client = recording_client(vec![empty(), empty()]);

    client.item_enum("personal", "").expect("enum items");
    client.card_enum("contacts").expect("enum cards");

    let written = String::from_utf8(client.wire.written.clone()).unwrap();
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
        .item_move(
            "personal",
            "task-1.ics",
            "/caldav/v2/team%40g/events",
            Some("etag-1"),
        )
        .expect("move item");
    assert_eq!(moved.id, "task-1.ics");

    let written = String::from_utf8(client.wire.written.clone()).unwrap();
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
            client.calendar_create(&calendar).unwrap_err(),
            client.calendar_update(&calendar_patch).unwrap_err(),
            client.calendar_delete(id).unwrap_err(),
            client.item_list(id, "").unwrap_err(),
            client.item_enum(id, "").unwrap_err(),
            client.item_sync(id, None, Default::default()).unwrap_err(),
            client.item_multiget(id, &["e.ics"]).unwrap_err(),
            client.item_read(id, "e.ics").unwrap_err(),
            client.item_delete(id, "e.ics", None).unwrap_err(),
            client.item_move("personal", "e.ics", id, None).unwrap_err(),
            client.addressbook_create(&addressbook).unwrap_err(),
            client.addressbook_update(&patch).unwrap_err(),
            client.addressbook_delete(id).unwrap_err(),
            client.card_list(id, &opts).unwrap_err(),
            client.card_enum(id).unwrap_err(),
            client.card_sync(id, None, Default::default()).unwrap_err(),
            client.card_multiget(id, &["c.vcf"]).unwrap_err(),
            client.card_read(id, "c.vcf").unwrap_err(),
            client.card_delete(id, "c.vcf", None).unwrap_err(),
        ];

        for err in refusals {
            assert_refused(err, id);
        }
    }

    assert!(client.wire.written.is_empty());
}

#[test]
fn a_resource_id_climbing_out_of_its_collection_sends_nothing() {
    let mut client = recording_client(Vec::new());

    for &id in CLIMBING_RESOURCE_IDS {
        let refusals = [
            client.item_read("personal", id).unwrap_err(),
            client.item_create("personal", id, Vec::new()).unwrap_err(),
            client
                .item_update("personal", id, Vec::new(), None)
                .unwrap_err(),
            client.item_move("personal", id, "work", None).unwrap_err(),
            client.item_delete("personal", id, None).unwrap_err(),
            client
                .item_multiget("personal", &["e.ics", id])
                .unwrap_err(),
            client.card_read("contacts", id).unwrap_err(),
            client.card_create("contacts", id, Vec::new()).unwrap_err(),
            client
                .card_update("contacts", id, Vec::new(), None)
                .unwrap_err(),
            client.card_delete("contacts", id, None).unwrap_err(),
            client.card_multiget("contacts", &[id]).unwrap_err(),
        ];

        for err in refusals {
            assert_refused(err, id);
        }
    }

    assert!(client.wire.written.is_empty());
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

    client.addressbook_delete("contacts").expect("relative id");
    client.addressbook_delete("team/").expect("trailing slash");
    client
        .calendar_delete("/caldav/v2/team%40g/events")
        .expect("absolute id");

    let patch = CaldavCalendarPatch {
        id: "/caldav/v2/team%40g/events/".into(),
        display_name: Some(Some("Team".into())),
        ..Default::default()
    };
    client.calendar_update(&patch).expect("absolute update");
    client.item_list("personal", "").expect("relative listing");
    client
        .item_delete("personal", "/a...b.ics", None)
        .expect("leading slash");

    // NOTE: a body runs into the next request line, so lines are searched.
    let written = String::from_utf8(client.wire.written.clone()).unwrap();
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
    client.addressbook_create(&addressbook).expect("space");
    client.addressbook_delete("a\\b").expect("backslash");
    client.calendar_delete("50%off").expect("bare percent");
    client
        .item_delete("personal", "a|b^[c].ics", None)
        .expect("brackets");
    // NOTE: a listed id is already encoded, and pchar stays raw.
    let listed = "Caf%C3%A9%20(1)+x@y;z=1.vcf";
    client
        .card_delete("contacts", listed, None)
        .expect("listed");
    client
        .item_delete("personal", &encode_id("50% off/été?.ics"), None)
        .expect("minted");
    client
        .card_multiget("contacts", &["My Card.vcf"])
        .expect("multiget");

    // NOTE: a body runs into the next request line, so lines are searched.
    let written = String::from_utf8(client.wire.written.clone()).unwrap();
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
    client.addressbook_create(&addressbook).expect("create");

    let ids: Vec<String> = client
        .addressbook_list()
        .expect("list")
        .into_iter()
        .map(|book| book.id)
        .collect();
    // NOTE: a decoded slash would name another path: that id stays as served.
    assert_eq!(ids, ["My Book", "a%2Fb"]);

    let created = client
        .card_create("My Book", "Café 1.vcf", b"BEGIN:VCARD".to_vec())
        .expect("create card");
    assert_eq!(created.id, "Café 1.vcf");

    let listed = client
        .card_list("My Book", &CarddavCardListOptions::default())
        .expect("list cards");
    let card = listed.cards.first().unwrap();
    assert_eq!(card.id, "Café 1.vcf");

    client
        .card_delete("My Book", &card.id, None)
        .expect("delete card");
    client.addressbook_delete(&ids[0]).expect("delete");

    let written = String::from_utf8(client.wire.written.clone()).unwrap();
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

/// An async client whose transport is never reached.
struct Detached {
    context: WebdavContext,
}

impl WebdavClientAsync for Detached {
    async fn run<F, T, E>(&mut self, coroutine: F) -> Result<T, WebdavClientError>
    where
        F: Future<Output = Result<T, E>> + Send,
        T: Send,
        E: Send,
        WebdavClientError: From<E>,
    {
        drop(coroutine);
        Err(WebdavClientError::MissingPrincipal)
    }

    fn context(&self) -> &WebdavContext {
        &self.context
    }

    fn context_mut(&mut self) -> &mut WebdavContext {
        &mut self.context
    }
}

fn assert_send<T: Send>(_: T) {}

/// The futures of the async twin move onto a spawned task.
#[test]
fn async_methods_are_send() {
    let mut client = Detached {
        context: WebdavContext::new(base(), Some(SecretString::from("Bearer t"))),
    };
    let opts = CarddavCardListOptions::default();

    assert_send(client.current_user_principal());
    assert_send(client.calendar_home_set());
    assert_send(client.calendar_list());
    assert_send(client.item_create("personal", "e.ics", Vec::new()));
    assert_send(client.item_multiget("personal", &["e.ics"]));
    assert_send(client.card_list("contacts", &opts));
    assert_send(client.card_sync("contacts", None, Default::default()));
}

/// The async twin checks what its blocking twin checks, before running
/// anything.
#[test]
fn async_methods_refuse_what_the_blocking_ones_refuse() {
    let mut client = Detached {
        context: WebdavContext::new(base(), None),
    };
    client.context.calendar_home_set = Some(base().join("/dav/calendars/").unwrap());

    let err = block_on(client.item_delete("personal", "..", None)).unwrap_err();
    assert_refused(err, "..");

    let err = block_on(client.addressbook_list()).unwrap_err();
    assert!(matches!(err, WebdavClientError::MissingAddressbookHomeSet));
}

/// Polls `future` to completion on this thread; the futures of [`Detached`]
/// never wait.
fn block_on<F: Future>(future: F) -> F::Output {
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

/// An async client answering its requests through io-http's layer over a
/// scripted network host.
struct AsyncScripted {
    wire: Wire,
    context: WebdavContext,
}

impl WebdavClientAsync for AsyncScripted {
    async fn run<F, T, E>(&mut self, coroutine: F) -> Result<T, WebdavClientError>
    where
        F: Future<Output = Result<T, E>> + Send,
        T: Send,
        E: Send,
        WebdavClientError: From<E>,
    {
        Ok(self.wire.run(coroutine)?)
    }

    fn context(&self) -> &WebdavContext {
        &self.context
    }

    fn context_mut(&mut self) -> &mut WebdavContext {
        &mut self.context
    }
}

/// The async twin discovers as its blocking twin does, step by step, then
/// answers from its cache.
#[test]
fn async_discovery_runs_then_caches() {
    let mut client = AsyncScripted {
        wire: Wire::new([
            multistatus_response(PRINCIPAL_XML),
            multistatus_response(CALENDAR_HOME_XML),
            multistatus_response(ADDRESSBOOK_HOME_XML),
        ]),
        context: WebdavContext::new(base(), None),
    };

    let home = block_on(client.calendar_home_set()).expect("calendar home set");
    assert_eq!(home.as_str(), "https://dav.example.org/dav/calendars/");

    let home = block_on(client.addressbook_home_set()).expect("addressbook home set");
    assert_eq!(home.as_str(), "https://dav.example.org/dav/books/");

    let principal = block_on(client.current_user_principal()).expect("cached principal");
    assert_eq!(principal.path(), "/principals/alice/");
    assert_eq!(
        block_on(client.calendar_home_set()).unwrap(),
        home_calendars()
    );
    assert!(client.wire.reads.is_empty());

    let mut client = AsyncScripted {
        wire: Wire::new([multistatus_response("<d:multistatus xmlns:d=\"DAV:\"/>")]),
        context: WebdavContext::new(base(), None),
    };
    let err = block_on(client.calendar_home_set()).unwrap_err();
    assert!(
        matches!(err, WebdavClientError::MissingPrincipal),
        "{err:?}"
    );
}

fn home_calendars() -> Url {
    Url::parse("https://dav.example.org/dav/calendars/").unwrap()
}
