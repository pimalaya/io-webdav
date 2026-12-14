//! # Test helpers
//!
//! Shared helpers for the integration tests.
//!
//! The scripted hosts of [`script`] run the I/O-free coroutines of the
//! offline suites (rfc4918, rfc4791, rfc5397, rfc6352, rfc6578, client)
//! against canned HTTP responses, through io-http's layer on a test
//! catalogue over the [`net`] module when a test scripts the bytes a server
//! sends ([`script::exchange`], [`script::Wire`]). The live provider
//! helpers live in [`live`], on a catalogue over io-net-std and io-env-std.
//!
//! Each integration test compiles this module on its own and only exercises a
//! subset of these helpers, so the rest end up flagged as dead code; suppress
//! the noise at the module level.

#![allow(dead_code)]

pub mod net;
pub mod script;

use std::collections::BTreeSet;

use io_free::io::Io;
use io_http::{coroutine::Http, rfc6750::bearer::HttpAuthBearer, rfc7617::basic::HttpAuthBasic};
use secrecy::SecretString;

#[allow(unused_imports)]
pub use self::{net::*, script::*};

/// The vocabulary token the tests run the coroutines with.
pub const IO: Io<Http> = Io::new();

/// A segment as servers serve it: an escaped space, a raw space, raw non-ASCII
/// and an escaped slash.
pub const SERVED_SEGMENTS: [&str; 4] = ["My%20Cal", "My Cal", "Réunion", "a%2Fb"];

/// The ids of [`SERVED_SEGMENTS`], both spaces giving the same one.
pub const SERVED_IDS: [&str; 4] = ["My Cal", "My Cal", "Réunion", "a%2Fb"];

/// A blocking catalogue over the wire net module.
pub mod blocking {
    io_free::app! {
        net: crate::common::net;
    }
}

/// An asynchronous catalogue over the wire net module.
pub mod futures {
    io_free::app_async! {
        net: crate::common::net;
    }
}

/// Serializes an HTTP/1.1 response: the given status line, the extra headers, a
/// correct `Content-Length` and the body.
pub fn http_response(status: &str, extra: &[(&str, &str)], body: &str) -> Vec<u8> {
    let mut out = format!("HTTP/1.1 {status}\r\n");
    for (name, value) in extra {
        out.push_str(&format!("{name}: {value}\r\n"));
    }
    out.push_str(&format!("Content-Length: {}\r\n\r\n{body}", body.len()));
    out.into_bytes()
}

/// Shortcut for a 207 Multi-Status [`http_response`] carrying `xml`.
pub fn multistatus_response(xml: &str) -> Vec<u8> {
    http_response("207 Multi-Status", &[], xml)
}

/// One `<response>` per [`SERVED_SEGMENTS`] entry, its href
/// `{parent}{segment}{suffix}`, holding `body`.
pub fn served_responses(parent: &str, suffix: &str, body: &str) -> String {
    SERVED_SEGMENTS
        .iter()
        .map(|segment| {
            format!("<d:response><d:href>{parent}{segment}{suffix}</d:href>{body}</d:response>")
        })
        .collect()
}

/// The `(id, href)` pairs of [`served_responses`], the id ending in `suffix`
/// without its trailing slash.
pub fn served_pairs(parent: &str, suffix: &str) -> BTreeSet<(String, String)> {
    let id_suffix = suffix.trim_end_matches('/');
    SERVED_SEGMENTS
        .iter()
        .zip(SERVED_IDS)
        .map(|(segment, id)| {
            let href = format!("{parent}{segment}{suffix}");
            (format!("{id}{id_suffix}"), href)
        })
        .collect()
}

/// Builds the HTTP Basic `Authorization` value (RFC 7617).
pub fn basic_auth(username: &str, password: &str) -> SecretString {
    let password = SecretString::from(password);
    let basic = HttpAuthBasic::new(username, password).expect("no colon in username");
    SecretString::from(basic.to_authorization())
}

/// Builds the HTTP Bearer `Authorization` value (RFC 6750), e.g. of an OAuth2
/// access token.
pub fn bearer_auth(token: &str) -> SecretString {
    SecretString::from(HttpAuthBearer::new(token).to_authorization())
}

pub mod live;
