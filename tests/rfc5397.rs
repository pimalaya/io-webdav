//! # Current user principal
//!
//! The current-user-principal discovery (RFC 5397), driven by hand, every
//! HTTP request answered in process with a canned response.

#![cfg(feature = "client")]

mod common;

use std::sync::OnceLock;

use io_http::coroutine::HttpRedirectDecision;
use io_webdav::{
    rfc4918::follow_redirects::WebdavFollowRedirectsError,
    rfc5397::current_user_principal::webdav_current_user_principal,
};
use url::Url;

use crate::common::*;

const UA: &str = "io-webdav/test";

/// The base URL the suite addresses, living as long as the coroutines
/// borrowing it.
fn base() -> &'static Url {
    static BASE: OnceLock<Url> = OnceLock::new();
    BASE.get_or_init(|| Url::parse("https://dav.example.org/").unwrap())
}

#[test]
fn discovery_resolves_the_principal_href() {
    let discovery = webdav_current_user_principal(IO, base(), None, UA);
    let xml = r#"<d:multistatus xmlns:d="DAV:">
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

    let (request, ret) = exchange(discovery, &multistatus_response(xml));
    assert!(request.starts_with("propfind / http/1.1\r\n"));
    assert!(request.contains("depth: 0\r\n"));
    assert!(request.contains("<d:current-user-principal/>"));

    let principal = ret.unwrap().body.expect("principal discovered");
    assert_eq!(
        principal.as_str(),
        "https://dav.example.org/principals/alice/"
    );
}

#[test]
fn discovery_yields_none_on_an_empty_multistatus() {
    let discovery = webdav_current_user_principal(IO, base(), None, UA);
    let reply = multistatus_response("<d:multistatus xmlns:d=\"DAV:\"/>");
    let (_, ret) = exchange(discovery, &reply);
    assert!(ret.unwrap().body.is_none());
}

#[test]
fn discovery_surfaces_redirects() {
    let discovery = webdav_current_user_principal(IO, base(), None, UA);
    let reply = http_response(
        "301 Moved Permanently",
        &[("Location", "https://dav2.example.org/dav/")],
        "",
    );

    let (_, ret) = exchange(discovery, &reply);
    let err = ret.unwrap_err();
    let WebdavFollowRedirectsError::UnexpectedRedirect(url) = err else {
        panic!("expected an unexpected redirect, got {err:?}");
    };
    assert_eq!(url.as_str(), "https://dav2.example.org/dav/");
}

#[test]
fn discovery_maps_failure_statuses() {
    let discovery = webdav_current_user_principal(IO, base(), None, UA);
    let (_, ret) = exchange(discovery, &http_response("401 Unauthorized", &[], ""));
    assert!(matches!(
        ret.unwrap_err(),
        WebdavFollowRedirectsError::HttpStatus { status: 401, .. }
    ));
}

/// A host following the discovery to another origin gets the principal
/// resolved against the target, not against the base URL, and the output
/// names where the discovery ended.
#[test]
fn a_followed_redirect_resolves_the_principal_against_its_target() {
    let discovery = webdav_current_user_principal(IO, base(), None, UA);
    let replies = vec![
        send_with(301, &[("Location", "https://other.example.org/dav/")]),
        decide(HttpRedirectDecision::FollowWithoutAuth),
        send(207, principal_xml("/principals/alice/").as_bytes()),
    ];

    let run = script(discovery, replies);
    let requests = run.requests();
    assert_eq!(requests[1].url.as_str(), "https://other.example.org/dav/");

    let ok = run.output.as_ref().unwrap();
    assert_eq!(ok.url.as_str(), "https://other.example.org/dav/");
    let principal = ok.body.as_ref().expect("principal discovered");
    assert_eq!(
        principal.as_str(),
        "https://other.example.org/principals/alice/"
    );
}

/// A relative href not starting with a slash resolves against the URL the
/// discovery ended at too (RFC 4918 §8.3).
#[test]
fn a_relative_principal_resolves_against_the_redirect_target() {
    let discovery = webdav_current_user_principal(IO, base(), None, UA);
    let replies = vec![
        send_with(308, &[("Location", "/dav/")]),
        decide(HttpRedirectDecision::FollowWithAuth),
        send(207, principal_xml("principals/alice/").as_bytes()),
    ];

    let run = script(discovery, replies);
    let ok = run.output.unwrap();
    assert_eq!(ok.url.as_str(), "https://dav.example.org/dav/");
    assert_eq!(
        ok.body.expect("principal discovered").as_str(),
        "https://dav.example.org/dav/principals/alice/"
    );
}

/// A multistatus naming `href` as the current user principal.
fn principal_xml(href: &str) -> String {
    format!(
        r#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>/</d:href><d:propstat><d:prop><d:current-user-principal><d:href>{href}</d:href></d:current-user-principal></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>"#
    )
}
