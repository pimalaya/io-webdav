//! # Test helpers
//!
//! Shared helpers for the tests in tests/.
//!
//! The hand driver of [`script`] runs the I/O-free coroutines of the public
//! API by hand (rfc4918, rfc4791, rfc5397, rfc6352, rfc6578, server, logs),
//! each HTTP request answered in process with a canned response. The
//! integration flows live in [`live`], on a catalogue over io-net-std and
//! io-env-std.
//!
//! Each test binary compiles this module on its own and only exercises a
//! subset of these helpers, so the rest end up flagged as dead code; suppress
//! the noise at the module level.

#![allow(dead_code)]

pub mod script;

use std::collections::BTreeSet;

use io_free::io::Io;
use io_http::{
    coroutine::Http, rfc6750::bearer::HttpAuthBearer, rfc7617::basic::HttpAuthBasic,
    rfc9110::response::HttpResponse,
};
use secrecy::SecretString;

#[allow(unused_imports)]
pub use self::script::*;

/// The vocabulary token the tests run the coroutines with.
pub const IO: Io<Http> = Io::new();

/// A segment as servers serve it: an escaped space, a raw space, raw non-ASCII
/// and an escaped slash.
pub const SERVED_SEGMENTS: [&str; 4] = ["My%20Cal", "My Cal", "Réunion", "a%2Fb"];

/// The ids of [`SERVED_SEGMENTS`], both spaces giving the same one.
pub const SERVED_IDS: [&str; 4] = ["My Cal", "My Cal", "Réunion", "a%2Fb"];

/// A response of `status` (its code first, as in `"207 Multi-Status"`)
/// carrying the extra headers and the body.
pub fn http_response(status: &str, extra: &[(&str, &str)], body: &str) -> HttpResponse {
    let code = status.split(' ').next().unwrap_or_default();
    let code = code.parse().expect("a status code");
    response(code, extra, body.as_bytes())
}

/// Shortcut for a 207 Multi-Status [`http_response`] carrying `xml`.
pub fn multistatus_response(xml: &str) -> HttpResponse {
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
#[cfg(feature = "pim")]
pub mod pim;
