//! # Log redaction
//!
//! Offline log test: a capturing logger records every line the coroutines
//! log at trace level while they read hrefs carrying a userinfo and query
//! values. It is alone in its binary so that the global logger sees no
//! other test.

mod common;

use std::sync::Mutex;

use io_webdav::{
    rfc4791::calendar::list::caldav_calendar_list,
    rfc6352::addressbook::list::carddav_addressbook_list,
    rfc6578::sync_collection::{WebdavSyncCollectionOptions, webdav_sync_collection},
};
use log::{LevelFilter, Log, Metadata, Record};
use url::Url;

use crate::common::*;

const UA: &str = "io-webdav/test";

/// The secrets every href carries, never to be logged.
const SECRETS: [&str; 2] = ["hunter2", "s3cr3t"];

/// The start of the line tracing a whole response body, which the spec
/// shows as the server sent it.
const BODY_TRACE: &str = "received multistatus body";

static LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());

static LOGGER: Capturing = Capturing;

/// A logger keeping every line it is given.
struct Capturing;

impl Log for Capturing {
    fn enabled(&self, _: &Metadata) -> bool {
        true
    }

    fn log(&self, record: &Record) {
        LINES.lock().unwrap().push(record.args().to_string());
    }

    fn flush(&self) {}
}

/// An absolute href on the server, carrying a userinfo and a query value.
fn href(path: &str) -> String {
    format!("https://alice:hunter2@dav.example.org{path}?token=s3cr3t")
}

/// A `<response>` naming `href`, its resource type `types`, answered
/// `status`.
fn response(href: &str, types: &str, status: &str) -> String {
    format!(
        "<d:response><d:href>{href}</d:href><d:propstat><d:prop>\
         <d:resourcetype>{types}</d:resourcetype><d:getetag>\"e\"</d:getetag>\
         </d:prop><d:status>HTTP/1.1 {status}</d:status></d:propstat>\
         </d:response>"
    )
}

/// A `<response>` naming `href`, refused whole with a 403.
fn refused(href: &str) -> String {
    format!(
        "<d:response><d:href>{href}</d:href>\
         <d:status>HTTP/1.1 403 Forbidden</d:status></d:response>"
    )
}

fn multistatus(responses: &[String]) -> Vec<u8> {
    let responses = responses.concat();
    let xml = format!(
        "<d:multistatus xmlns:d=\"DAV:\" \
         xmlns:c=\"urn:ietf:params:xml:ns:caldav\" \
         xmlns:a=\"urn:ietf:params:xml:ns:carddav\">{responses}\
         <d:sync-token>t1</d:sync-token></d:multistatus>"
    );
    xml.into_bytes()
}

/// The hrefs a server answers are logged through io-http's `HttpUrlLog`:
/// a collection a listing skips, the self-entry and the unreadable row of
/// an enumeration show no userinfo and no query value. Only the trace of
/// the whole response body shows them, as the server sent them.
#[test]
fn hrefs_are_logged_redacted() {
    log::set_logger(&LOGGER).unwrap();
    log::set_max_level(LevelFilter::Trace);

    let base = Url::parse("https://dav.example.org/").unwrap();
    let skipped = response(&href("/dav/plain/"), "<d:collection/>", "200 OK");

    let list = caldav_calendar_list(IO, &base, None, UA, "/dav/");
    let reply = send(207, &multistatus(std::slice::from_ref(&skipped)));
    script(list, vec![reply]).output.unwrap();

    let list = carddav_addressbook_list(IO, &base, None, UA, "/dav/");
    let reply = send(207, &multistatus(std::slice::from_ref(&skipped)));
    script(list, vec![reply]).output.unwrap();

    let path = "/dav/contacts/";
    let rows = [
        response(&href(path), "<d:collection/>", "200 OK"),
        refused(&href("/dav/contacts/a.vcf")),
    ];
    let opts = WebdavSyncCollectionOptions::default();
    let sync = webdav_sync_collection(IO, &base, None, UA, path, None, &[], opts);
    let reply = send(207, &multistatus(&rows));
    let delta = script(sync, vec![reply]).output.unwrap();
    assert_eq!(delta.unreadable.len(), 1, "{delta:?}");

    let lines = LINES.lock().unwrap();
    let lines: Vec<&String> = lines
        .iter()
        .filter(|line| !line.starts_with(BODY_TRACE))
        .collect();

    for start in [
        "skip non-calendar response",
        "skip non-addressbook response",
        "skip enumeration self-entry",
        "enumeration row",
    ] {
        let line = lines.iter().find(|line| line.starts_with(start));
        let line = line.unwrap_or_else(|| panic!("no {start:?} line in {lines:#?}"));
        assert!(line.contains("[REDACTED]"), "{line}");
    }

    for line in lines {
        for secret in SECRETS {
            assert!(!line.contains(secret), "{line}");
        }
    }
}
