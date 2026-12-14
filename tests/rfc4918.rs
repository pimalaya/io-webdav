//! # WebDAV core
//!
//! The generic coroutines of the WebDAV core layer (RFC 4918), each driven
//! by hand, every HTTP request answered in process with a canned response.

#![cfg(feature = "client")]

mod common;

use std::sync::OnceLock;

use io_http::{
    coroutine::{HttpRedirectDecision, HttpSendError},
    rfc9110::request::HttpRequest,
    rfc9112::send::Http11SendError,
};
use io_webdav::rfc4918::{
    DISPLAYNAME, GETETAG, WebdavMemberFailure, WebdavMultistatus, WebdavMultistatusParseError,
    WebdavNamespace, WebdavPropValue, WebdavProperty,
    copy::webdav_copy,
    delete::webdav_delete,
    follow_redirects::{WebdavFollowRedirectsError, webdav_follow_redirects},
    get::webdav_get,
    mkcol::webdav_mkcol,
    r#move::webdav_move,
    options::webdav_options,
    propfind::webdav_propfind,
    proppatch::webdav_proppatch,
    put::{WebdavPutArgs, webdav_put},
    read_etag,
    report::webdav_report,
    report_query_body,
    request::WebdavRequest,
    send::{WebdavSendError, webdav_send},
};
use url::Url;

use crate::common::*;

const UA: &str = "io-webdav/test";

const CALDAV: WebdavNamespace = WebdavNamespace {
    uri: "urn:ietf:params:xml:ns:caldav",
    prefix: "C",
};
const CALENDAR: WebdavProperty = WebdavProperty {
    ns: CALDAV,
    local: "calendar",
};

/// The answer to a request that failed on a member (RFC 4918 §9.6.1).
const LOCKED_MEMBER: &str = r#"<d:multistatus xmlns:d="DAV:">
  <d:response>
    <d:href>/dav/personal/locked.ics</d:href>
    <d:status>HTTP/1.1 423 Locked</d:status>
  </d:response>
</d:multistatus>"#;

/// The base URL the suite addresses, living as long as the coroutines
/// borrowing it.
fn base() -> &'static Url {
    static BASE: OnceLock<Url> = OnceLock::new();
    BASE.get_or_init(|| Url::parse("https://dav.example.org/dav/").unwrap())
}

// --- send coroutines ---

#[test]
fn send_raw_returns_the_response_body() {
    let request = WebdavRequest::get(base(), None, UA, "file.txt").body(Vec::new());
    let send = webdav_send(IO, request);

    let (request, ok) = exchange(send, &http_response("200 OK", &[], "hello"));
    let ok = ok.unwrap();
    assert!(request.starts_with("get /dav/file.txt http/1.1\r\n"));
    assert_eq!(ok.body, b"hello");
    assert!(ok.response.body.is_empty());
    assert_eq!(*ok.response.status, 200);
}

#[test]
fn send_raw_maps_failure_statuses_to_http_status() {
    let request = WebdavRequest::get(base(), None, UA, "x").body(Vec::new());
    let send = webdav_send(IO, request);

    let (_, ret) = exchange(send, &http_response("404 Not Found", &[], "nope"));
    let err = ret.unwrap_err();
    let WebdavSendError::HttpStatus { status, body } = err else {
        panic!("expected HttpStatus, got {err:?}");
    };
    assert_eq!(status, 404);
    assert_eq!(body, "nope");
}

#[test]
fn send_raw_rejects_redirects() {
    let request = WebdavRequest::get(base(), None, UA, "x").body(Vec::new());
    let send = webdav_send(IO, request);

    let reply = http_response("301 Moved Permanently", &[("Location", "/new")], "");
    let (_, ret) = exchange(send, &reply);
    let WebdavSendError::UnexpectedRedirect(url) = ret.unwrap_err() else {
        panic!("expected an unexpected redirect");
    };
    assert_eq!(url.as_str(), "https://dav.example.org/new");
}

#[test]
fn send_raw_surfaces_transport_errors() {
    let request = WebdavRequest::get(base(), None, UA, "x").body(Vec::new());
    let send = webdav_send(IO, request);

    let ret = script(send, vec![fail(HttpSendError::Send(Http11SendError::Eof))]).output;
    assert!(matches!(ret.unwrap_err(), WebdavSendError::Send(_)));
}

/// The success body comes back raw, beside the URL the request ended at, its
/// own when nothing redirected it.
#[test]
fn follow_redirects_returns_the_success_body() {
    let request = WebdavRequest::propfind(base(), None, UA, "").body(Vec::new());
    let send = webdav_follow_redirects(IO, request);

    let (_, ret) = exchange(send, &http_response("200 OK", &[], "body"));
    let ok = ret.unwrap();
    assert_eq!(ok.body, b"body");
    assert!(ok.response.body.is_empty());
    assert_eq!(ok.url.as_str(), "https://dav.example.org/dav/");
}

#[test]
fn follow_redirects_surfaces_the_redirect() {
    let request = WebdavRequest::propfind(base(), None, UA, "").body(Vec::new());
    let send = webdav_follow_redirects(IO, request);

    let reply = http_response("301 Moved Permanently", &[("Location", "/dav2/")], "");
    let (_, ret) = exchange(send, &reply);
    let WebdavFollowRedirectsError::UnexpectedRedirect(url) = ret.unwrap_err() else {
        panic!("expected an unexpected redirect");
    };
    assert_eq!(url.as_str(), "https://dav.example.org/dav2/");
}

/// A discovery is a `PROPFIND`, a safe method io-http asks its host about:
/// the coroutine proposes to stop, and a host leaving it there fails the
/// coroutine with the target, nothing more sent.
#[test]
fn follow_redirects_asks_a_decision_for_a_propfind() {
    let request = WebdavRequest::propfind(base(), None, UA, "").body(Vec::new());
    let send = webdav_follow_redirects(IO, request);

    let run = script(send, vec![send_with(301, &[("Location", "/dav2/")])]);
    assert_eq!(run.requests().len(), 1);

    let decides = run.decides();
    assert_eq!(decides.len(), 1);
    assert_eq!(decides[0].method, "PROPFIND");
    assert_eq!(decides[0].to.as_str(), "https://dav.example.org/dav2/");
    assert_eq!(decides[0].proposed, HttpRedirectDecision::Stop);

    let Err(WebdavFollowRedirectsError::UnexpectedRedirect(url)) = run.output else {
        panic!("expected an unexpected redirect");
    };
    assert_eq!(url.as_str(), "https://dav.example.org/dav2/");
}

/// A host deciding to follow a discovery redirect gets the same `PROPFIND`,
/// body included, at the target: the credential goes along on
/// `FollowWithAuth` and is dropped on `FollowWithoutAuth`. The output names
/// the last target, where the response came from.
#[test]
fn follow_redirects_on_a_propfind_follows_as_the_host_decides() {
    let auth = bearer_auth("t0ken");
    let body = b"<d:propfind xmlns:d=\"DAV:\"/>".to_vec();
    let request = WebdavRequest::propfind(base(), Some(&auth), UA, "").body(body.clone());
    let replies = vec![
        send_with(301, &[("Location", "/dav2/")]),
        decide(HttpRedirectDecision::FollowWithAuth),
        send_with(308, &[("Location", "https://other.example.org/dav/")]),
        decide(HttpRedirectDecision::FollowWithoutAuth),
        ok(b"found"),
    ];

    let run = script(webdav_follow_redirects(IO, request), replies);
    let ok = run.output.as_ref().unwrap();
    assert_eq!(ok.body, b"found");
    assert_eq!(ok.url.as_str(), "https://other.example.org/dav/");

    let decides = run.decides();
    assert_eq!(decides.len(), 2);
    assert!(decides[0].same_origin);
    assert!(!decides[1].same_origin);
    for decide in &decides {
        assert_eq!(decide.method, "PROPFIND");
        assert_eq!(decide.proposed, HttpRedirectDecision::Stop);
    }

    let requests = run.requests();
    let urls: Vec<&str> = requests.iter().map(|r| r.url.as_str()).collect();
    assert_eq!(
        urls,
        [
            "https://dav.example.org/dav/",
            "https://dav.example.org/dav2/",
            "https://other.example.org/dav/",
        ]
    );

    for request in &requests {
        assert_eq!(request.method, "PROPFIND");
        assert_eq!(request.body, body);
    }

    let auth = |request: &HttpRequest| request.headers.iter().any(|(n, _)| n == "Authorization");
    assert!(auth(requests[0]));
    assert!(auth(requests[1]));
    assert!(!auth(requests[2]));
}

/// A `GET` asks the host, proposing to stop even on the same origin; a host
/// deciding to follow gets the next request, the credential going along only
/// when it says so.
#[test]
fn follow_redirects_proposes_to_stop_and_follows_as_the_host_decides() {
    let auth = bearer_auth("t0ken");
    let request = WebdavRequest::get(base(), Some(&auth), UA, "a").body(Vec::new());
    let replies = vec![
        send_with(302, &[("Location", "/dav/b")]),
        decide(HttpRedirectDecision::FollowWithAuth),
        send_with(307, &[("Location", "https://other.example.org/c")]),
        decide(HttpRedirectDecision::FollowWithoutAuth),
        ok(b"found"),
    ];

    let run = script(webdav_follow_redirects(IO, request), replies);
    assert_eq!(run.output.as_ref().unwrap().body, b"found");

    let decides = run.decides();
    assert_eq!(decides.len(), 2);
    assert!(decides[0].same_origin);
    assert!(!decides[1].same_origin);
    for decide in &decides {
        assert_eq!(decide.proposed, HttpRedirectDecision::Stop);
    }

    let requests = run.requests();
    let urls: Vec<&str> = requests.iter().map(|r| r.url.as_str()).collect();
    assert_eq!(
        urls,
        [
            "https://dav.example.org/dav/a",
            "https://dav.example.org/dav/b",
            "https://other.example.org/c",
        ]
    );

    let auth = |request: &HttpRequest| request.headers.iter().any(|(n, _)| n == "Authorization");
    assert!(auth(requests[1]));
    assert!(!auth(requests[2]));
}

/// Whatever the host decides, the coroutine follows five redirects at most,
/// a `GET` as a discovery `PROPFIND`.
#[test]
fn follow_redirects_stops_after_five_redirects() {
    let get = WebdavRequest::get(base(), None, UA, "a").body(Vec::new());
    let propfind = WebdavRequest::propfind(base(), None, UA, "a").body(Vec::new());

    for request in [get, propfind] {
        let mut replies = Vec::new();

        for _ in 0..5 {
            replies.push(send_with(302, &[("Location", "/dav/a")]));
            replies.push(decide(HttpRedirectDecision::FollowWithAuth));
        }

        replies.push(send_with(302, &[("Location", "/dav/a")]));

        let run = script(webdav_follow_redirects(IO, request), replies);
        assert_eq!(run.requests().len(), 6);
        assert_eq!(run.decides().len(), 5);
        assert!(matches!(
            run.output,
            Err(WebdavFollowRedirectsError::UnexpectedRedirect(_))
        ));
    }
}

#[test]
fn follow_redirects_maps_failure_statuses_and_transport_errors() {
    let request = WebdavRequest::propfind(base(), None, UA, "").body(Vec::new());
    let send = webdav_follow_redirects(IO, request);
    let (_, ret) = exchange(send, &http_response("403 Forbidden", &[], "no"));
    let err = ret.unwrap_err();
    let WebdavFollowRedirectsError::HttpStatus { status, body } = err else {
        panic!("expected HttpStatus, got {err:?}");
    };
    assert_eq!(status, 403);
    assert_eq!(body, "no");

    let request = WebdavRequest::propfind(base(), None, UA, "").body(Vec::new());
    let send = webdav_follow_redirects(IO, request);
    let ret = script(send, vec![fail(HttpSendError::Send(Http11SendError::Eof))]).output;
    assert!(matches!(
        ret.unwrap_err(),
        WebdavFollowRedirectsError::Send(_)
    ));
}

// --- generic method coroutines ---

#[test]
fn get_returns_the_raw_body() {
    let get = webdav_get(IO, base(), None, UA, "calendars/personal/e.ics");
    let (request, ret) = exchange(get, &http_response("200 OK", &[], "ICS"));
    assert!(request.starts_with("get /dav/calendars/personal/e.ics http/1.1\r\n"));
    assert_eq!(ret.unwrap().body, b"ICS");
}

#[test]
fn put_carries_preconditions_and_content_type() {
    let put = webdav_put(
        IO,
        WebdavPutArgs {
            base_url: base(),
            http_auth: None,
            user_agent: UA,
            path: "calendars/personal/e.ics",
            content_type: "text/calendar; charset=utf-8",
            body: b"BEGIN:VCALENDAR".to_vec(),
            if_match: Some("etag-1"),
            if_none_match: Some("*"),
        },
    );

    let reply = http_response("201 Created", &[("ETag", "\"etag-2\"")], "");
    let (request, ret) = exchange(put, &reply);
    assert!(request.starts_with("put /dav/calendars/personal/e.ics http/1.1\r\n"));
    assert!(request.contains("content-type: text/calendar; charset=utf-8\r\n"));
    assert!(request.contains("if-match: \"etag-1\"\r\n"));
    assert!(request.contains("if-none-match: *\r\n"));
    assert!(request.ends_with("begin:vcalendar"));

    let ok = ret.unwrap();
    assert_eq!(read_etag(&ok.response).as_deref(), Some("etag-2"));
}

#[test]
fn delete_carries_the_optional_if_match() {
    let delete = webdav_delete(IO, base(), None, UA, "x.ics", Some("etag-1"));
    let (request, ret) = exchange(delete, &http_response("204 No Content", &[], ""));
    assert!(request.starts_with("delete /dav/x.ics http/1.1\r\n"));
    assert!(request.contains("if-match: \"etag-1\"\r\n"));
    ret.unwrap();

    let delete = webdav_delete(IO, base(), None, UA, "x.ics", None);
    let (request, ret) = exchange(delete, &http_response("204 No Content", &[], ""));
    assert!(!request.contains("if-match"));
    ret.unwrap();
}

#[test]
fn a_weak_etag_is_read_whole_and_sent_back_whole() {
    let request = WebdavRequest::get(base(), None, UA, "x.ics").body(Vec::new());
    let get = webdav_send(IO, request);
    let reply = http_response("200 OK", &[("ETag", "W/\"etag-2\"")], "");
    let (_, ret) = exchange(get, &reply);

    let etag = read_etag(&ret.unwrap().response).unwrap();
    assert_eq!(etag, "W/\"etag-2\"");

    let delete = webdav_delete(IO, base(), None, UA, "x.ics", Some(&etag));
    let (request, _) = exchange(delete, &http_response("204 No Content", &[], ""));
    assert!(request.contains("if-match: w/\"etag-2\"\r\n"));
}

#[test]
fn a_strong_etag_starting_like_a_weak_one_is_quoted() {
    let delete = webdav_delete(IO, base(), None, UA, "x.ics", Some("W/abc"));
    let (request, _) = exchange(delete, &http_response("204 No Content", &[], ""));
    assert!(request.contains("if-match: \"w/abc\"\r\n"));
}

#[test]
fn delete_copy_and_move_fail_on_a_multistatus_naming_a_failed_member() {
    let reply = multistatus_response(LOCKED_MEMBER);
    let locked = [WebdavMemberFailure {
        href: "/dav/personal/locked.ics".into(),
        status: Some(423),
    }];

    let delete = webdav_delete(IO, base(), None, UA, "personal/", None);
    let (_, ret) = exchange(delete, &reply);
    let err = ret.expect_err("DELETE answered 207 passed for a success");
    assert!(matches!(&err, WebdavSendError::MemberFailures(failures) if *failures == locked));
    assert_eq!(
        err.to_string(),
        "WebDAV server failed on /dav/personal/locked.ics (423)"
    );

    let copy = webdav_copy(IO, base(), None, UA, "personal/", "/dav/copy/", true, 0);
    let (_, ret) = exchange(copy, &reply);
    let err = ret.expect_err("COPY answered 207 passed for a success");
    assert!(matches!(err, WebdavSendError::MemberFailures(failures) if failures == locked));

    let mv = webdav_move(IO, base(), None, UA, "personal/", "/dav/moved/", false);
    let (_, ret) = exchange(mv, &reply);
    let err = ret.expect_err("MOVE answered 207 passed for a success");
    assert!(matches!(err, WebdavSendError::MemberFailures(failures) if failures == locked));
}

/// A failed member and a response whose properties do not read name their
/// href through io-http's `HttpUrlLog`, in the message and in the `Debug`:
/// an absolute href shows no userinfo and no query value.
#[test]
fn server_hrefs_in_errors_show_redacted() {
    let href = "https://alice:hunter2@dav.example.org/dav/x.ics?token=s3cr3t";
    let shown = "https://[REDACTED]@dav.example.org/dav/x.ics?token=[REDACTED]";
    let xml = format!(
        r#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>{href}</d:href><d:status>HTTP/1.1 423 Locked</d:status></d:response></d:multistatus>"#
    );

    let delete = webdav_delete(IO, base(), None, UA, "personal/", None);
    let (_, ret) = exchange(delete, &multistatus_response(&xml));
    let member = ret.expect_err("DELETE answered 207 passed for a success");
    let props = WebdavMultistatusParseError::InvalidProps {
        href: href.into(),
        reason: "invalid type".into(),
    };

    let views = [
        member.to_string(),
        format!("{member:?}"),
        props.to_string(),
        format!("{props:?}"),
    ];

    for view in views {
        assert!(!view.contains("hunter2"), "{view}");
        assert!(!view.contains("s3cr3t"), "{view}");
        assert!(view.contains(shown), "{view}");
    }
}

#[test]
fn delete_tells_a_multistatus_it_cannot_read_from_a_success() {
    let delete = webdav_delete(IO, base(), None, UA, "personal/", None);
    let (_, ret) = exchange(delete, &multistatus_response(""));
    assert!(matches!(
        ret.unwrap_err(),
        WebdavSendError::Multistatus(WebdavMultistatusParseError::Incomplete(0))
    ));

    let done = r#"<d:multistatus xmlns:d="DAV:">
      <d:response>
        <d:href>/dav/personal/</d:href>
        <d:status>HTTP/1.1 204 No Content</d:status>
      </d:response>
    </d:multistatus>"#;
    let delete = webdav_delete(IO, base(), None, UA, "personal/", None);
    let (_, ret) = exchange(delete, &multistatus_response(done));
    ret.unwrap();
}

#[test]
fn a_header_value_carrying_a_control_byte_is_never_sent() {
    let injected = "x\r\nDepth: infinity";

    let delete = WebdavRequest::delete(base(), None, UA, "x")
        .if_match(injected)
        .body(Vec::new());
    let put = WebdavRequest::put(base(), None, UA, "x")
        .if_none_match(injected)
        .body(Vec::new());
    let mv = WebdavRequest::r#move(base(), None, UA, "x")
        .destination("/dav/y\n")
        .body(Vec::new());
    let typed = WebdavRequest::put(base(), None, UA, "x")
        .content_type("text/calendar\u{7f}")
        .body(Vec::new());
    let agent = WebdavRequest::get(base(), None, "ua\0", "x").body(Vec::new());

    for (request, header) in [
        (delete, "If-Match"),
        (put, "If-None-Match"),
        (mv, "Destination"),
        (typed, "Content-Type"),
        (agent, "User-Agent"),
    ] {
        match script(webdav_send(IO, request), Vec::new()).output {
            Err(WebdavSendError::InvalidHeader(name)) => assert_eq!(name, header),
            output => panic!("expected a refusal, got {output:?}"),
        }
    }
}

#[test]
fn a_discovery_request_carrying_a_control_byte_is_never_sent() {
    let request = WebdavRequest::propfind(base(), None, "ua\r\nX: y", "").body(Vec::new());

    match script(webdav_follow_redirects(IO, request), Vec::new()).output {
        Err(WebdavFollowRedirectsError::InvalidHeader(name)) => assert_eq!(name, "User-Agent"),
        output => panic!("expected a refusal, got {output:?}"),
    }
}

#[test]
fn options_exposes_the_dav_header() {
    let options = webdav_options(IO, base(), None, UA, "");
    let reply = http_response("200 OK", &[("DAV", "1, 3, calendar-access")], "");
    let (request, ret) = exchange(options, &reply);
    assert!(request.starts_with("options /dav/ http/1.1\r\n"));
    let ok = ret.unwrap();
    assert_eq!(ok.response.header("dav"), Some("1, 3, calendar-access"));
}

#[test]
fn mkcol_sends_the_extended_body() {
    let mkcol = webdav_mkcol(
        IO,
        base(),
        None,
        UA,
        "books/contacts/",
        &[CALENDAR],
        &[(DISPLAYNAME, WebdavPropValue::Text("Contacts"))],
    );
    let (request, ret) = exchange(mkcol, &http_response("201 Created", &[], ""));
    assert!(request.starts_with("mkcol /dav/books/contacts/ http/1.1\r\n"));
    assert!(request.contains("<d:resourcetype><d:collection/><c:calendar/></d:resourcetype>"));
    assert!(request.contains("<d:displayname>contacts</d:displayname>"));
    ret.unwrap();
}

#[test]
fn propfind_parses_the_multistatus() {
    let propfind =
        webdav_propfind::<WebdavMultistatus, _>(IO, base(), None, UA, "", 1, &[DISPLAYNAME]);
    let xml = r#"<d:multistatus xmlns:d="DAV:">
      <d:response>
        <d:href>/dav/personal/</d:href>
        <d:propstat>
          <d:prop><d:displayname>Personal</d:displayname></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
    </d:multistatus>"#;

    let (request, ret) = exchange(propfind, &multistatus_response(xml));
    assert!(request.starts_with("propfind /dav/ http/1.1\r\n"));
    assert!(request.contains("depth: 1\r\n"));
    assert!(request.contains("<d:displayname/>"));

    let ms = ret.unwrap();
    assert_eq!(ms.responses[0].text(DISPLAYNAME), Some("Personal"));
}

#[test]
fn proppatch_sends_the_propertyupdate_body() {
    let proppatch = webdav_proppatch(
        IO,
        base(),
        None,
        UA,
        "personal/",
        &[(DISPLAYNAME, WebdavPropValue::Text("Renamed"))],
        &[GETETAG],
    );
    let (request, ret) = exchange(
        proppatch,
        &multistatus_response("<d:multistatus xmlns:d=\"DAV:\"/>"),
    );
    assert!(request.starts_with("proppatch /dav/personal/ http/1.1\r\n"));
    assert!(request.contains("<d:propertyupdate"));
    assert!(request.contains("<d:displayname>renamed</d:displayname>"));
    assert!(request.contains("<d:remove><d:prop><d:getetag/></d:prop></d:remove>"));
    ret.unwrap();
}

#[test]
fn report_sends_the_query_body_and_parses_the_multistatus() {
    let body = report_query_body(CALENDAR, &[], &[GETETAG], "");
    let report = webdav_report::<WebdavMultistatus, _>(IO, base(), None, UA, "personal/", 1, body);
    let (request, ret) = exchange(
        report,
        &multistatus_response("<d:multistatus xmlns:d=\"DAV:\"/>"),
    );
    assert!(request.starts_with("report /dav/personal/ http/1.1\r\n"));
    assert!(request.contains("depth: 1\r\n"));
    assert!(request.contains("<c:calendar"));
    assert!(ret.unwrap().responses.is_empty());
}

#[test]
fn report_names_an_unimplemented_report_and_leaves_the_rest_alone() {
    let body = report_query_body(CALENDAR, &[], &[GETETAG], "");
    let report = webdav_report::<WebdavMultistatus, _>(IO, base(), None, UA, "personal/", 1, body);
    let refusal = r#"<d:error xmlns:d="DAV:" xmlns:s="http://sabredav.org/ns">
      <s:exception>Sabre\DAV\Exception\ReportNotSupported</s:exception>
      <d:supported-report/>
    </d:error>"#;
    let (_, ret) = exchange(report, &http_response("403 Forbidden", &[], refusal));

    let err = ret.unwrap_err();
    assert!(matches!(
        err,
        WebdavSendError::UnsupportedReport { status: 403, .. }
    ));
    let message = err.to_string();
    assert!(message.contains("does not implement the report"));
    assert!(message.contains("ReportNotSupported"));

    let body = report_query_body(CALENDAR, &[], &[GETETAG], "");
    let report = webdav_report::<WebdavMultistatus, _>(IO, base(), None, UA, "personal/", 1, body);
    let (_, ret) = exchange(report, &http_response("405 Method Not Allowed", &[], ""));
    assert!(ret.unwrap_err().to_string().ends_with("(HTTP 405)"));

    let body = report_query_body(CALENDAR, &[], &[GETETAG], "");
    let report = webdav_report::<WebdavMultistatus, _>(IO, base(), None, UA, "personal/", 1, body);
    let redirect = http_response(
        "302 Found",
        &[("Location", "https://elsewhere.example.org/")],
        "",
    );
    let (_, ret) = exchange(report, &redirect);

    assert!(matches!(
        ret.unwrap_err(),
        WebdavSendError::UnexpectedRedirect { .. }
    ));
}

#[test]
fn report_leaves_a_refusal_quoting_the_precondition_alone() {
    let body = report_query_body(CALENDAR, &[], &[GETETAG], "");
    let report = webdav_report::<WebdavMultistatus, _>(IO, base(), None, UA, "personal/", 1, body);
    let refusal = r#"<d:error xmlns:d="DAV:">
      <d:need-privileges/>
      <d:responsedescription>supported-report-set is protected</d:responsedescription>
    </d:error>"#;
    let (_, ret) = exchange(report, &http_response("403 Forbidden", &[], refusal));

    let err = ret.unwrap_err();
    assert!(
        matches!(err, WebdavSendError::HttpStatus { status: 403, .. }),
        "unexpected error {err:?}",
    );
}

#[test]
fn copy_and_move_carry_destination_overwrite_and_depth() {
    let copy = webdav_copy(IO, base(), None, UA, "a.ics", "/dav/b.ics", true, 0);
    let (request, ret) = exchange(copy, &http_response("201 Created", &[], ""));
    assert!(request.starts_with("copy /dav/a.ics http/1.1\r\n"));
    assert!(request.contains("destination: /dav/b.ics\r\n"));
    assert!(request.contains("overwrite: t\r\n"));
    assert!(request.contains("depth: 0\r\n"));
    ret.unwrap();

    let mv = webdav_move(IO, base(), None, UA, "a.ics", "/dav/c.ics", false);
    let (request, ret) = exchange(mv, &http_response("201 Created", &[], ""));
    assert!(request.starts_with("move /dav/a.ics http/1.1\r\n"));
    assert!(request.contains("destination: /dav/c.ics\r\n"));
    assert!(request.contains("overwrite: f\r\n"));
    ret.unwrap();
}

/// A redirect target holding a password and a token prints neither, in the
/// message or in the `Debug` of either send's error, its field keeping it
/// whole.
#[test]
fn redirect_error_keeps_no_userinfo_nor_query() {
    let location = "https://alice:hunter2@other.example.org/dav/?token=s3cr3t";
    let reply = || http_response("301 Moved Permanently", &[("Location", location)], "");

    let request = WebdavRequest::get(base(), None, UA, "x").body(Vec::new());
    let (_, ret) = exchange(webdav_send(IO, request), &reply());
    let err = ret.unwrap_err();
    let shown = format!("{err} {err:?}");
    assert!(matches!(&err, WebdavSendError::UnexpectedRedirect(url) if url.as_str() == location));

    let request = WebdavRequest::propfind(base(), None, UA, "").body(Vec::new());
    let (_, ret) = exchange(webdav_follow_redirects(IO, request), &reply());
    let err = ret.unwrap_err();
    let shown = format!("{shown} {err} {err:?}");
    assert!(matches!(
        &err,
        WebdavFollowRedirectsError::UnexpectedRedirect(url) if url.as_str() == location
    ));

    assert!(!shown.contains("hunter2"), "{shown}");
    assert!(!shown.contains("s3cr3t"), "{shown}");
    assert!(shown.contains("other.example.org"), "{shown}");
}

/// A 300, a 304 or a 305 is no redirect, whatever `Location` it carries
/// (io-http's `HttpRedirect` reads 301, 302, 303, 307 and 308 alone): it fails
/// a request with its status, and a discovery asks the host nothing.
#[test]
fn a_300_304_or_305_with_a_location_fails_with_its_status() {
    for status in [300, 304, 305] {
        let location = [("Location", "/dav/b")];

        let request = WebdavRequest::get(base(), None, UA, "a").body(Vec::new());
        let run = script(webdav_send(IO, request), vec![send_with(status, &location)]);
        let err = run.output.unwrap_err();
        assert!(
            matches!(err, WebdavSendError::HttpStatus { status: got, .. } if got == status),
            "{err:?}"
        );

        let request = WebdavRequest::propfind(base(), None, UA, "").body(Vec::new());
        let run = script(
            webdav_follow_redirects(IO, request),
            vec![send_with(status, &location)],
        );
        assert!(run.decides().is_empty());
        let err = run.output.unwrap_err();
        assert!(
            matches!(err, WebdavFollowRedirectsError::HttpStatus { status: got, .. } if got == status),
            "{err:?}"
        );
    }
}
