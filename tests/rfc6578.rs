//! # Collection enumerations
//!
//! The collection enumerations (RFC 6578), the `sync-collection` REPORT
//! and its `PROPFIND` fallback, each driven by hand, every HTTP request
//! answered in process with a canned response.

#![cfg(feature = "client")]

mod common;

use std::{future::Future, sync::OnceLock};

use io_webdav::{
    rfc4918::{GETETAG, send::WebdavSendError},
    rfc6578::sync_collection::{
        WebdavSyncCollectionError, WebdavSyncCollectionOptions, WebdavSyncDelta,
        webdav_sync_collection,
    },
};
use url::Url;

use crate::common::*;

const UA: &str = "io-webdav/test";

/// The body a server implementing no `sync-collection` answers with: the RFC
/// 3253 §3.6 precondition, wrapped in a 403, which is also the status of a
/// genuine permission refusal.
const REPORT_NOT_SUPPORTED: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<d:error xmlns:d="DAV:" xmlns:s="http://sabredav.org/ns">
  <s:exception>Sabre\DAV\Exception\ReportNotSupported</s:exception>
  <s:message/>
  <d:supported-report/>
</d:error>"#;

/// The base URL the suite addresses, living as long as the coroutines
/// borrowing it.
fn base() -> &'static Url {
    static BASE: OnceLock<Url> = OnceLock::new();
    BASE.get_or_init(|| Url::parse("https://dav.example.org/").unwrap())
}

#[test]
fn initial_sync_sorts_the_delta_rows() {
    let sync = webdav_sync_collection(
        IO,
        base(),
        None,
        UA,
        "/dav/books/contacts/",
        None,
        &[GETETAG],
        Default::default(),
    );

    let xml = r#"<d:multistatus xmlns:d="DAV:">
      <d:response>
        <d:href>/dav/books/contacts/changed.vcf</d:href>
        <d:propstat>
          <d:prop><d:getetag>"etag-1"</d:getetag></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
      <d:response>
        <d:href>/dav/books/contacts/removed.vcf</d:href>
        <d:status>HTTP/1.1 404 Not Found</d:status>
      </d:response>
      <d:response>
        <d:href>/dav/books/contacts/error.vcf</d:href>
        <d:status>HTTP/1.1 500 Internal Server Error</d:status>
      </d:response>
      <d:response>
        <d:href>/dav/books/contacts/</d:href>
        <d:status>HTTP/1.1 507 Insufficient Storage</d:status>
      </d:response>
      <d:sync-token>http://example.org/ns/sync/42</d:sync-token>
    </d:multistatus>"#;

    let (request, ret) = exchange(sync, &multistatus_response(xml));
    assert!(request.starts_with("report /dav/books/contacts/ http/1.1\r\n"));
    assert!(request.contains("depth: 0\r\n"));
    assert!(request.contains("<d:sync-token/><d:sync-level>1</d:sync-level>"));

    let delta = ret.unwrap();
    assert_eq!(delta.changed.len(), 1);
    assert_eq!(delta.changed[0].href, "/dav/books/contacts/changed.vcf");
    assert_eq!(delta.changed[0].etag.as_deref(), Some("etag-1"));
    assert_eq!(delta.vanished, ["/dav/books/contacts/removed.vcf"]);
    assert_eq!(
        delta.sync_token.as_deref(),
        Some("http://example.org/ns/sync/42")
    );
    assert!(delta.truncated);
    assert_eq!(delta.unreadable.len(), 1);
    assert_eq!(delta.unreadable[0].href, "/dav/books/contacts/error.vcf");
    assert_eq!(delta.unreadable[0].status, Some(500));
}

#[test]
fn incremental_sync_carries_the_request_token() {
    let sync = webdav_sync_collection(
        IO,
        base(),
        None,
        UA,
        "/dav/books/contacts/",
        Some("http://example.org/ns/sync/42"),
        &[GETETAG],
        Default::default(),
    );

    let reply = multistatus_response("<d:multistatus xmlns:d=\"DAV:\"/>");
    let (request, ret) = exchange(sync, &reply);
    assert!(request.contains("<d:sync-token>http://example.org/ns/sync/42</d:sync-token>"));

    let delta = ret.unwrap();
    assert!(delta.changed.is_empty());
    assert!(delta.vanished.is_empty());
    assert!(!delta.truncated);
}

#[test]
fn rejected_token_maps_to_invalid_sync_token() {
    let sync = webdav_sync_collection(
        IO,
        base(),
        None,
        UA,
        "/dav/books/contacts/",
        Some("stale"),
        &[GETETAG],
        Default::default(),
    );

    let body = r#"<d:error xmlns:d="DAV:"><d:valid-sync-token/></d:error>"#;
    let (_, ret) = exchange(sync, &http_response("403 Forbidden", &[], body));
    assert!(matches!(
        ret.unwrap_err(),
        WebdavSyncCollectionError::InvalidSyncToken
    ));
}

#[test]
fn a_rejected_token_is_matched_whatever_the_status() {
    let sync = enumerate(Some("stale"), false);

    let body = r#"<d:error xmlns:d="DAV:"><d:valid-sync-token/></d:error>"#;
    let (_, ret) = exchange(sync, &http_response("409 Conflict", &[], body));

    let err = ret.unwrap_err();
    assert!(
        matches!(err, WebdavSyncCollectionError::InvalidSyncToken),
        "unexpected error {err:?}",
    );
}

#[test]
fn a_refusal_quoting_the_token_precondition_is_not_a_rejected_token() {
    let sync = enumerate(Some("token"), false);

    let body = r#"<d:error xmlns:d="DAV:">
      <d:need-privileges/>
      <d:responsedescription>no valid-sync-token for you</d:responsedescription>
    </d:error>"#;
    let (_, ret) = exchange(sync, &http_response("403 Forbidden", &[], body));

    let err = ret.unwrap_err();
    assert!(
        matches!(
            err,
            WebdavSyncCollectionError::Send(WebdavSendError::HttpStatus { status: 403, .. })
        ),
        "unexpected error {err:?}",
    );
}

#[test]
fn other_failures_pass_through_as_send_errors() {
    let sync = webdav_sync_collection(
        IO,
        base(),
        None,
        UA,
        "/dav/books/contacts/",
        Some("token"),
        &[GETETAG],
        Default::default(),
    );

    let (_, ret) = exchange(sync, &http_response("403 Forbidden", &[], "denied"));
    assert!(matches!(
        ret.unwrap_err(),
        WebdavSyncCollectionError::Send(WebdavSendError::HttpStatus { status: 403, .. })
    ));
}

fn enumerate(
    token: Option<&str>,
    fallback: bool,
) -> impl Future<Output = Result<WebdavSyncDelta, WebdavSyncCollectionError>> {
    webdav_sync_collection(
        IO,
        base(),
        None,
        UA,
        "/dav/books/contacts/",
        token,
        &[GETETAG],
        WebdavSyncCollectionOptions { fallback },
    )
}

#[test]
fn an_unimplemented_report_is_told_apart_from_a_refused_request() {
    // NOTE: the precondition is what says the server has no such report, since
    // the status it arrives under is the server's own choice.
    for reply in [
        http_response("403 Forbidden", &[], REPORT_NOT_SUPPORTED),
        http_response("405 Method Not Allowed", &[], ""),
        http_response("501 Not Implemented", &[], ""),
    ] {
        let sync = enumerate(None, false);
        let (_, ret) = exchange(sync, &reply);
        assert!(matches!(
            ret.unwrap_err(),
            WebdavSyncCollectionError::UnsupportedReport
        ));
    }

    for reply in [
        http_response(
            "403 Forbidden",
            &[],
            r#"<d:error xmlns:d="DAV:"><d:need-privileges/></d:error>"#,
        ),
        http_response("401 Unauthorized", &[], ""),
        http_response("500 Internal Server Error", &[], ""),
    ] {
        let sync = enumerate(None, false);
        let (_, ret) = exchange(sync, &reply);
        assert!(
            matches!(
                ret.unwrap_err(),
                WebdavSyncCollectionError::Send(WebdavSendError::HttpStatus { .. })
            ),
            "a permission, credential or server failure must surface as itself",
        );
    }
}

#[test]
fn the_fallback_enumerates_with_a_propfind_and_no_token() {
    let sync = enumerate(Some("http://example.org/ns/sync/42"), true);

    // NOTE: the malformed card is listed like any other member: a PROPFIND
    // reads names and ETags out of the store and parses nothing, where the
    // query REPORT the server evaluates dies on it and enumerates nothing.
    let xml = r#"<d:multistatus xmlns:d="DAV:">
      <d:response>
        <d:href>/dav/books/contacts/</d:href>
        <d:propstat>
          <d:prop><d:getetag>"coll-etag"</d:getetag></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
      <d:response>
        <d:href>/dav/books/contacts/alice.vcf</d:href>
        <d:propstat>
          <d:prop><d:getetag>"etag-1"</d:getetag></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
      <d:response>
        <d:href>/dav/books/contacts/unparseable.vcf</d:href>
        <d:propstat>
          <d:prop><d:getetag>"etag-2"</d:getetag></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
    </d:multistatus>"#;

    let (request, ret) = exchange(sync, &multistatus_response(xml));
    assert!(request.starts_with("propfind /dav/books/contacts/ http/1.1\r\n"));
    assert!(request.contains("depth: 1\r\n"));
    assert!(request.contains("<d:getetag/>"));
    assert!(!request.contains("sync-collection"));

    let delta = ret.unwrap();
    assert_eq!(delta.changed.len(), 2);
    assert_eq!(delta.changed[0].href, "/dav/books/contacts/alice.vcf");
    assert_eq!(delta.changed[1].href, "/dav/books/contacts/unparseable.vcf");
    assert!(delta.vanished.is_empty());
    // NOTE: no token means the consumer holds a full listing, not a delta.
    assert!(delta.sync_token.is_none());
    assert!(!delta.truncated);
}

#[test]
fn the_fallback_flags_a_truncated_listing() {
    // NOTE: without the flag, a truncated listing read as a full snapshot makes
    // every member the server left out look deleted.
    let sync = enumerate(None, true);

    let xml = r#"<d:multistatus xmlns:d="DAV:">
      <d:response>
        <d:href>/dav/books/contacts/alice.vcf</d:href>
        <d:propstat>
          <d:prop><d:getetag>"etag-1"</d:getetag></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
      <d:response>
        <d:href>/dav/books/contacts/</d:href>
        <d:status>HTTP/1.1 507 Insufficient Storage</d:status>
      </d:response>
    </d:multistatus>"#;

    let (_, ret) = exchange(sync, &multistatus_response(xml));

    let delta = ret.unwrap();
    assert_eq!(delta.changed.len(), 1);
    assert!(delta.truncated);
}

#[test]
fn the_self_entry_is_skipped_however_the_server_spells_it() {
    // NOTE: RFC 4918 §14.7 allows an absolute href, and a PROPFIND always
    // answers with the collection itself, so a comparison against the raw href
    // would let the collection into the spine as a member named after itself.
    let sync = enumerate(None, true);

    let xml = r#"<d:multistatus xmlns:d="DAV:">
      <d:response>
        <d:href>https://dav.example.org/dav/books/contacts/</d:href>
        <d:propstat>
          <d:prop><d:getetag>"coll-etag"</d:getetag></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
      <d:response>
        <d:href>https://dav.example.org/dav/books/contacts/alice.vcf</d:href>
        <d:propstat>
          <d:prop><d:getetag>"etag-1"</d:getetag></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
    </d:multistatus>"#;

    let (_, ret) = exchange(sync, &multistatus_response(xml));

    let delta = ret.unwrap();
    assert_eq!(delta.changed.len(), 1);
    assert_eq!(
        delta.changed[0].href,
        "https://dav.example.org/dav/books/contacts/alice.vcf"
    );
}

#[test]
fn the_self_entry_is_skipped_however_the_server_encodes_it() {
    let sync = webdav_sync_collection(
        IO,
        base(),
        None,
        UA,
        "/dav/user@example.org/work/",
        None,
        &[GETETAG],
        WebdavSyncCollectionOptions { fallback: true },
    );

    let xml = r#"<d:multistatus xmlns:d="DAV:">
      <d:response>
        <d:href>/dav/user%40example.org/work/</d:href>
        <d:propstat>
          <d:prop><d:getetag>"coll-etag"</d:getetag></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
      <d:response>
        <d:href>/dav/user%40example.org/work/alice.vcf</d:href>
        <d:propstat>
          <d:prop><d:getetag>"etag-1"</d:getetag></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
    </d:multistatus>"#;

    let (_, ret) = exchange(sync, &multistatus_response(xml));

    let hrefs: Vec<String> = ret
        .unwrap()
        .changed
        .into_iter()
        .map(|change| change.href)
        .collect();
    assert_eq!(hrefs, ["/dav/user%40example.org/work/alice.vcf"]);
}

#[test]
fn an_enumeration_returns_the_member_rows_it_could_not_read() {
    let xml = r#"<d:multistatus xmlns:d="DAV:">
      <d:response>
        <d:href>/dav/books/contacts/</d:href>
        <d:status>HTTP/1.1 403 Forbidden</d:status>
      </d:response>
      <d:response>
        <d:href>/dav/books/contacts/alice.vcf</d:href>
        <d:propstat>
          <d:prop><d:getetag>"etag-1"</d:getetag></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
      <d:response>
        <d:href>/dav/books/contacts/bob.vcf</d:href>
        <d:status>HTTP/1.1 403 Forbidden</d:status>
      </d:response>
      <d:response>
        <d:href>/dav/books/contacts/carol%20c.vcf</d:href>
        <d:status>HTTP/1.1 503 Service Unavailable</d:status>
      </d:response>
      <d:response>
        <d:href>/dav/books/contacts/dave.vcf</d:href>
        <d:propstat>
          <d:prop><d:getetag/></d:prop>
          <d:status>HTTP/1.1 403 Forbidden</d:status>
        </d:propstat>
      </d:response>
      <d:response>
        <d:href>/dav/books/contacts/removed.vcf</d:href>
        <d:status>HTTP/1.1 404 Not Found</d:status>
      </d:response>
      <d:response>
        <d:href>/dav/books/contacts</d:href>
        <d:status>HTTP/1.1 507 Insufficient Storage</d:status>
      </d:response>
    </d:multistatus>"#;

    for fallback in [false, true] {
        let sync = enumerate(None, fallback);
        let (_, ret) = exchange(sync, &multistatus_response(xml));
        let delta = ret.unwrap();

        let changed: Vec<(&str, Option<&str>)> = delta
            .changed
            .iter()
            .map(|change| (change.href.as_str(), change.etag.as_deref()))
            .collect();
        assert_eq!(
            changed,
            [
                ("/dav/books/contacts/alice.vcf", Some("etag-1")),
                ("/dav/books/contacts/dave.vcf", None),
            ],
            "fallback {fallback}"
        );
        assert_eq!(delta.vanished, ["/dav/books/contacts/removed.vcf"]);
        assert!(delta.truncated);

        let unreadable: Vec<(&str, &str, Option<u16>)> = delta
            .unreadable
            .iter()
            .map(|entry| (entry.id.as_str(), entry.href.as_str(), entry.status))
            .collect();
        assert_eq!(
            unreadable,
            [
                ("bob.vcf", "/dav/books/contacts/bob.vcf", Some(403)),
                (
                    "carol c.vcf",
                    "/dav/books/contacts/carol%20c.vcf",
                    Some(503)
                ),
            ],
            "fallback {fallback}"
        );
    }
}

#[test]
fn a_weak_getetag_is_kept_whole() {
    let sync = enumerate(None, true);

    let xml = r#"<d:multistatus xmlns:d="DAV:">
      <d:response>
        <d:href>/dav/books/contacts/alice.vcf</d:href>
        <d:propstat>
          <d:prop><d:getetag>W/"etag-1"</d:getetag></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
    </d:multistatus>"#;

    let (_, ret) = exchange(sync, &multistatus_response(xml));
    assert_eq!(
        ret.unwrap().changed[0].etag.as_deref(),
        Some("W/\"etag-1\"")
    );
}

#[test]
fn a_cut_listing_fails_rather_than_list_fewer_members() {
    let sync = enumerate(None, true);

    let xml = r#"<d:multistatus xmlns:d="DAV:">
      <d:response>
        <d:href>/dav/books/contacts/alice.vcf</d:href>
        <d:propstat>
          <d:prop><d:getetag>"etag-1"</d:getetag></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
      <d:response>
        <d:href>/dav/books/contacts/bob.vcf</d:hr"#;

    let (_, ret) = exchange(sync, &multistatus_response(xml));

    match ret {
        Ok(delta) => panic!("listed {} of 2 members", delta.changed.len()),
        Err(err) => assert!(matches!(
            err,
            WebdavSyncCollectionError::Send(WebdavSendError::Multistatus(_))
        )),
    }
}
