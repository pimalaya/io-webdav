//! # RFC 4918: HTTP Extensions for Web Distributed Authoring and Versioning
//!
//! <https://www.rfc-editor.org/rfc/rfc4918>
//!
//! This module carries the WebDAV vocabulary shared across every RFC layer:
//! the namespace and property model, the parsed multistatus body and the
//! `DAV:` property constants.
//!
//! Next to them live the helpers every coroutine reuses: the XML
//! request-body generators, the multistatus parser, request-path resolution
//! and `ETag` extraction. Each WebDAV method is its own submodule (`client`
//! feature), an `async fn` asking io-http's `HttpSend` of its host.
//!
//! Bodies are generated from [`WebdavProperty`] selectors rather than
//! hard-coded templates, each selector carrying its [`WebdavNamespace`], so the
//! generators need no central namespace table: every RFC layer owns the
//! namespaces and constants it speaks.

#[cfg(feature = "client")]
pub mod copy;
#[cfg(feature = "client")]
pub mod delete;
#[cfg(feature = "client")]
pub mod follow_redirects;
#[cfg(feature = "client")]
pub mod get;
#[cfg(feature = "client")]
pub mod mkcol;
#[cfg(feature = "client")]
pub mod r#move;
#[cfg(feature = "client")]
pub mod options;
#[cfg(feature = "client")]
pub mod propfind;
#[cfg(feature = "client")]
pub mod proppatch;
#[cfg(feature = "client")]
pub mod put;
#[cfg(feature = "client")]
pub mod report;
#[cfg(feature = "client")]
pub mod request;
#[cfg(feature = "client")]
pub mod send;
pub mod typed;
pub(crate) mod xml;

use core::{fmt, iter, mem, str};

#[cfg(feature = "client")]
use alloc::collections::BTreeMap;
use alloc::{
    borrow::Cow,
    collections::BTreeSet,
    format,
    string::{String, ToString},
    vec::{self, Vec},
};

#[cfg(feature = "client")]
use io_http::rfc9110::response::HttpResponse;
use log::trace;
#[cfg(feature = "client")]
use serde::{
    Deserialize, Deserializer,
    de::{IgnoredAny, MapAccess, Visitor},
};
use url::Url;

use crate::rfc4918::xml::{
    XmlEvent, XmlScanner, attr, decode_attr, decode_text, is_char, same_name,
};

/// WebDAV namespace (RFC 4918), emitted with the `D` prefix the RFC examples
/// use and assumed by the literal `D:` of the body generators.
///
/// Never the default namespace: strict servers (iCloud, Google) answer HTTP 400
/// to a body mixing a prefixed CardDAV root with default-namespace DAV
/// children, while the all-prefixed form passes everywhere.
pub const DAV: WebdavNamespace = WebdavNamespace {
    uri: "DAV:",
    prefix: "D",
};
/// CalendarServer extension namespace (ctag), spoken by both CalDAV and CardDAV
/// servers.
pub const CALENDARSERVER: WebdavNamespace = WebdavNamespace {
    uri: "http://calendarserver.org/ns/",
    prefix: "CS",
};

/// Standard XML declaration prepended to every request body.
pub const XML_DECL: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>";

/// `DAV:displayname` (RFC 4918 §15.2).
pub const DISPLAYNAME: WebdavProperty = WebdavProperty {
    ns: DAV,
    local: "displayname",
};
/// `DAV:resourcetype` (RFC 4918 §15.9).
pub const RESOURCETYPE: WebdavProperty = WebdavProperty {
    ns: DAV,
    local: "resourcetype",
};
/// `DAV:getetag` (RFC 4918 §15.6).
pub const GETETAG: WebdavProperty = WebdavProperty {
    ns: DAV,
    local: "getetag",
};
/// `DAV:sync-token` (RFC 6578 §4), the collection checkpoint property.
pub const SYNC_TOKEN: WebdavProperty = WebdavProperty {
    ns: DAV,
    local: "sync-token",
};
/// `DAV:supported-report-set` (RFC 3253 §3.1.5), the reports a collection
/// advertises.
pub const SUPPORTED_REPORT_SET: WebdavProperty = WebdavProperty {
    ns: DAV,
    local: "supported-report-set",
};
/// `DAV:owner` (RFC 3744 §5.1), the principal owning a resource.
pub const OWNER: WebdavProperty = WebdavProperty {
    ns: DAV,
    local: "owner",
};
/// `DAV:current-user-privilege-set` (RFC 3744 §5.4), what the signed-in user
/// may do on a resource.
pub const CURRENT_USER_PRIVILEGE_SET: WebdavProperty = WebdavProperty {
    ns: DAV,
    local: "current-user-privilege-set",
};
/// `CS:getctag` (CalendarServer extension), bumped on every collection change.
pub const GETCTAG: WebdavProperty = WebdavProperty {
    ns: CALENDARSERVER,
    local: "getctag",
};

/// Deepest element nesting [`parse_multistatus`] accepts.
///
/// RFC 4918 bodies nest about eight levels at most, the property values
/// included; the bound keeps the parse linear and the recursive drop of
/// [`WebdavPropChild`] off the end of the stack.
pub const MULTISTATUS_MAX_DEPTH: usize = 64;

/// `DAV:propertyupdate` PROPPATCH request root (RFC 4918 §9.2).
const PROPERTYUPDATE: WebdavProperty = WebdavProperty {
    ns: DAV,
    local: "propertyupdate",
};

/// Maximum length of a summarised error body, in characters.
const SUMMARY_LEN: usize = 200;

/// A collection, item or card id refused before any request is built.
///
/// An empty id, or one holding an empty, `.` or `..` segment, would address
/// the server root, the home set or a parent of either. Segments are split on
/// `/` and `\` and compared percent-decoded, as URL parsers and servers do.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WebdavIdError(
    /// The id as the caller gave it.
    pub String,
);

impl fmt::Display for WebdavIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let id = &self.0;
        write!(
            f,
            "WebDAV id {id:?} is empty or holds an empty, . or .. segment"
        )
    }
}

impl core::error::Error for WebdavIdError {}

/// Failure causes while parsing a multistatus body.
///
/// Its [`Display`](fmt::Display) and its [`Debug`](fmt::Debug) show the href
/// of [`InvalidProps`](Self::InvalidProps) as [`WebdavMemberFailure`] does.
#[derive(Clone, Eq, PartialEq)]
pub enum WebdavMultistatusParseError {
    /// The body nests elements deeper than the given depth.
    TooDeep(usize),
    /// The body is rooted at the given element, not at `multistatus`.
    UnexpectedRoot(String),
    /// The body is not one whole `multistatus` document: cut, malformed or
    /// carrying on past its root, after the given count of responses.
    Incomplete(usize),
    /// The properties of a response do not fit the requested type.
    InvalidProps {
        /// The href of the response.
        href: String,
        /// Why the properties did not deserialize.
        reason: String,
    },
}

impl fmt::Debug for WebdavMultistatusParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooDeep(depth) => f.debug_tuple("TooDeep").field(depth).finish(),
            Self::UnexpectedRoot(root) => f.debug_tuple("UnexpectedRoot").field(root).finish(),
            Self::Incomplete(count) => f.debug_tuple("Incomplete").field(count).finish(),
            Self::InvalidProps { href, reason } => f
                .debug_struct("InvalidProps")
                .field("href", &href_log(href))
                .field("reason", reason)
                .finish(),
        }
    }
}

impl fmt::Display for WebdavMultistatusParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooDeep(depth) => {
                write!(f, "WebDAV multistatus nests elements deeper than {depth}")
            }
            Self::UnexpectedRoot(root) => {
                write!(f, "WebDAV multistatus body is rooted at {root}")
            }
            Self::Incomplete(count) => {
                write!(
                    f,
                    "WebDAV multistatus body is incomplete after {count} responses"
                )
            }
            Self::InvalidProps { href, reason } => {
                let href = href_log(href);
                write!(
                    f,
                    "WebDAV multistatus response {href} has unreadable properties: {reason}"
                )
            }
        }
    }
}

impl core::error::Error for WebdavMultistatusParseError {}

/// An XML namespace: its URI plus the prefix used when serializing request
/// bodies.
///
/// Each RFC layer owns the namespaces it speaks (`DAV:` in
/// [`crate::rfc4918`], CalDAV in [`crate::rfc4791`], CardDAV in
/// [`crate::rfc6352`]), so the body generators read these fields alone.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WebdavNamespace {
    /// Namespace URI (e.g. `DAV:`).
    pub uri: &'static str,
    /// Preferred XML prefix (`""` for the default namespace).
    pub prefix: &'static str,
}

/// A WebDAV property identifier: an XML [`WebdavNamespace`] plus a local name
/// (RFC 4918 §15).
///
/// Each RFC layer owns its vocabulary as `const` values rather than a central
/// enum. Construct an ad-hoc value for any property the constants do not cover.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WebdavProperty {
    /// XML namespace.
    pub ns: WebdavNamespace,
    /// Local element name (e.g. `displayname`).
    pub local: &'static str,
}

/// Parsed `multistatus` body returned by `PROPFIND` / `REPORT` (RFC 4918
/// §14.16).
#[derive(Clone, Debug, Default)]
pub struct WebdavMultistatus {
    /// The parsed `<response>` entries.
    pub responses: Vec<WebdavResponseEntry>,
    /// The top-level `DAV:sync-token` of a `sync-collection` REPORT (RFC 6578
    /// §6.2); [`None`] outside sync responses.
    pub sync_token: Option<String>,
}

impl IntoIterator for WebdavMultistatus {
    type Item = WebdavResponseEntry;
    type IntoIter = vec::IntoIter<WebdavResponseEntry>;

    fn into_iter(self) -> Self::IntoIter {
        self.responses.into_iter()
    }
}

impl sealed::Sealed for WebdavMultistatus {}

impl WebdavMultistatusParse for WebdavMultistatus {
    fn parse(xml: &str) -> Result<Self, WebdavMultistatusParseError> {
        parse_multistatus(xml)
    }
}

/// A single `<response>` inside a [`WebdavMultistatus`]: its `href` plus the
/// properties returned under 2xx `propstat`s.
#[derive(Clone, Debug, Default)]
pub struct WebdavResponseEntry {
    /// The `<href>` text, as returned by the server.
    pub href: String,
    /// The response-level `<status>` code, when present: the 404 of a
    /// `sync-collection` removal row (RFC 6578 §3.4) or the 507 of a
    /// truncation row (§3.6); [`None`] on propstat-only responses.
    pub status: Option<u16>,
    /// Properties gathered from every 2xx `<propstat>` of this response.
    pub props: Vec<WebdavPropItem>,
    /// Properties the server refused, each with the status of the `<propstat>`
    /// that carried it. A `PROPPATCH` answers this way (RFC 4918 §9.2): the
    /// request itself is a 207, and only the propstat says whether the property
    /// actually changed.
    pub failures: Vec<WebdavPropFailure>,
}

impl WebdavResponseEntry {
    /// Returns the property matching `prop` (by local name), if present.
    pub fn prop(&self, prop: WebdavProperty) -> Option<&WebdavPropItem> {
        self.props.iter().find(|item| item.local == prop.local)
    }

    /// Returns `prop`'s trimmed text content when present and non-empty.
    pub fn text(&self, prop: WebdavProperty) -> Option<&str> {
        self.prop(prop)
            .map(|item| item.text.trim())
            .filter(|text| !text.is_empty())
    }

    /// Returns `true` when `<resourcetype>` lists `ty` as a child (e.g.
    /// `<C:calendar/>`).
    pub fn has_resource_type(&self, resourcetype: WebdavProperty, ty: WebdavProperty) -> bool {
        self.prop(resourcetype)
            .is_some_and(|item| item.children.iter().any(|child| child.local == ty.local))
    }

    /// Returns the local names of the reports the server advertises under
    /// `<supported-report-set>` (RFC 3253 §3.1.5), e.g. `sync-collection`.
    ///
    /// The property nests each name three levels down: one `<supported-report>`
    /// per report, each holding a `<report>` holding the report element itself.
    pub fn supported_reports(&self) -> BTreeSet<String> {
        let Some(item) = self.prop(SUPPORTED_REPORT_SET) else {
            return BTreeSet::new();
        };

        item.children
            .iter()
            .flat_map(|supported| &supported.children)
            .filter(|child| child.local == "report")
            .flat_map(|report| &report.children)
            .map(|report| report.local.clone())
            .collect()
    }

    /// Returns the resource identifier: the last non-empty path segment of
    /// [`href`](Self::href), read as [`id_from_location`] reads one.
    pub fn id(&self) -> Cow<'_, str> {
        let segment = self.href.trim_end_matches('/').rsplit('/').next();
        segment_id(segment.unwrap_or(""))
    }

    /// Returns the id of the collection this entry lists under the home set
    /// `home` (see [`collection_id`]).
    pub fn collection_id(&self, home: &str) -> String {
        collection_id(home, &self.href)
    }
}

/// A property a server refused, and the status it refused it with.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WebdavPropFailure {
    /// Status of the `<propstat>` that carried the property.
    pub status: u16,
    /// Local name of the refused property, e.g. `displayname`.
    pub property: String,
}

impl fmt::Display for WebdavPropFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.property, self.status)
    }
}

/// A member a `DELETE`, `COPY` or `MOVE` failed on, named by a row of the
/// 207 answering it (RFC 4918 §9.6.1, §9.8.5, §9.9.4).
///
/// Its [`Display`](fmt::Display) and its [`Debug`](fmt::Debug) show the href
/// through io-http's `HttpUrlLog` under the `client` feature: its userinfo
/// marked, its query values redacted, no fragment.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct WebdavMemberFailure {
    /// The `<href>` of the member, as returned by the server.
    pub href: String,
    /// The response-level `<status>` code, when the row carries one.
    pub status: Option<u16>,
}

impl fmt::Display for WebdavMemberFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let href = href_log(&self.href);

        match self.status {
            Some(status) => write!(f, "{href} ({status})"),
            None => write!(f, "{href}"),
        }
    }
}

impl fmt::Debug for WebdavMemberFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebdavMemberFailure")
            .field("href", &href_log(&self.href))
            .field("status", &self.status)
            .finish()
    }
}

/// Shows an `href` a server answered through io-http's
/// [`HttpUrlLog`](io_http::rfc3986::redact::HttpUrlLog): its userinfo
/// marked, its query values redacted, no fragment.
#[cfg(feature = "client")]
pub(crate) fn href_log(href: &str) -> impl fmt::Display + fmt::Debug + '_ {
    io_http::rfc3986::redact::HttpUrlLog(href)
}

/// Shows an `href` a server answered as it came: without the `client`
/// feature, io-http is not in the build.
#[cfg(not(feature = "client"))]
pub(crate) fn href_log(href: &str) -> impl fmt::Display + fmt::Debug + '_ {
    href
}

/// Returns the id of the collection at `href` listed under the home set path
/// `home`: the last path segment when the collection is a direct child of
/// `home`, read as [`id_from_location`] reads one, the href's path otherwise,
/// starting with a slash and kept as the server served it.
///
/// RFC 4791 and RFC 6352 make a collection URL opaque: Google lists every
/// calendar as `/caldav/v2/<calendar>/events/`, outside the home set, where a
/// last segment alone would name them all `events`. Both paths are compared
/// percent-decoded, a server being free to encode either differently.
pub fn collection_id(home: &str, href: &str) -> String {
    let path = href_path(href).trim_end_matches('/');
    let (parent, last) = path.rsplit_once('/').unwrap_or(("", path));

    // NOTE: a relative href names no parent to compare; it keeps the last
    // segment, as every id did before.
    if !path.starts_with('/') || same_path(parent, home.trim_end_matches('/')) {
        return segment_id(last).into_owned();
    }

    path.to_string()
}

/// Returns the path a collection id addresses, trailing slash included: the
/// id itself when it starts with a slash (a collection outside the home set,
/// see [`collection_id`]), the home set path `home` joined with it otherwise.
///
/// A relative id has each byte a path segment cannot hold raw percent-encoded
/// (RFC 3986 §3.3), an escape already there kept, so an id read from a listing
/// addresses the segment it came from; an id starting with a slash is taken
/// as the server gave it. [`check_collection_id`] refuses an id addressing
/// another collection.
pub fn collection_path(home: &str, id: &str) -> String {
    if id.starts_with('/') {
        return format!("{}/", id.trim_end_matches('/'));
    }

    let home = home.trim_end_matches('/');
    let id = encode_segments(id.trim_matches('/'));
    format!("{home}/{id}/")
}

/// Percent-encodes the segments of a relative path (RFC 3986 §3.3): every
/// byte a segment cannot hold raw is escaped, `/` and an escape already there
/// (`%` and two hex digits) kept.
///
/// An id read from an href comes back unchanged, and the id decodes as it did
/// before, so [`check_collection_id`] and [`check_resource_id`] judge the path
/// sent.
pub(crate) fn encode_segments(path: &str) -> Cow<'_, str> {
    let bytes = path.as_bytes();
    let kept = |i: usize| match bytes[i] {
        b'/' => true,
        b'%' => bytes
            .get(i + 1..i + 3)
            .is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit)),
        byte => is_pchar(byte),
    };

    let Some(first) = (0..bytes.len()).find(|&i| !kept(i)) else {
        return Cow::Borrowed(path);
    };

    let mut out = String::with_capacity(path.len() + 8);
    out.push_str(&path[..first]);
    for (i, &byte) in bytes.iter().enumerate().skip(first) {
        if kept(i) {
            out.push(char::from(byte));
        } else {
            push_escape(&mut out, byte);
        }
    }

    Cow::Owned(out)
}

/// Returns the id a path segment gives: the segment percent-decoded when the
/// decoding is UTF-8, passes [`check_resource_id`] and encodes back to the
/// very segment (see [`encode_segments`]), the segment as it stands otherwise.
///
/// A decoded id is thus sent as the server served it, and one that would not
/// be (a decoded `/`, an escape left in the decoding, an escape the encoder
/// would not write) stays as served, which addresses the resource too.
pub(crate) fn segment_id(segment: &str) -> Cow<'_, str> {
    if !segment.contains('%') {
        return Cow::Borrowed(segment);
    }

    let Ok(id) = String::from_utf8(decoded(segment).collect()) else {
        return Cow::Borrowed(segment);
    };

    if check_resource_id(&id).is_err() || encode_segments(&id) != segment {
        return Cow::Borrowed(segment);
    }

    Cow::Owned(id)
}

/// Whether a path segment holds `byte` raw: an unreserved character, a
/// sub-delimiter, `:` or `@` (RFC 3986 §3.3 `pchar`, escapes aside).
fn is_pchar(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@".contains(&byte)
}

/// Pushes `byte` percent-encoded (RFC 3986 §2.1), hex digits uppercase.
fn push_escape(out: &mut String, byte: u8) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";

    out.push('%');
    out.push(char::from(HEX[usize::from(byte >> 4)]));
    out.push(char::from(HEX[usize::from(byte & 15)]));
}

/// Refuses a collection id that would make [`collection_path`] address another
/// collection, trailing slashes aside (see [`WebdavIdError`]).
pub fn check_collection_id(id: &str) -> Result<(), WebdavIdError> {
    let path = id.trim_end_matches('/');
    check_segments(id, path.strip_prefix('/').unwrap_or(path))
}

/// Refuses an item or card id that would address another resource than one
/// inside its collection, leading slashes aside (see [`WebdavIdError`]).
pub fn check_resource_id(id: &str) -> Result<(), WebdavIdError> {
    check_segments(id, id.trim_start_matches('/'))
}

/// Refuses `id` when `path`, its part to check, is empty or holds an empty,
/// `.` or `..` segment once percent-decoded and split on `/` or `\`.
fn check_segments(id: &str, path: &str) -> Result<(), WebdavIdError> {
    let path: Vec<u8> = decoded(path).collect();
    let mut segments = path.split(|byte| matches!(byte, b'/' | b'\\'));

    if segments.any(|segment| matches!(segment, b"" | b"." | b"..")) {
        return Err(WebdavIdError(id.to_string()));
    }

    Ok(())
}

/// Returns the path of `href`, an absolute URL or a reference, without its
/// query or fragment.
pub(crate) fn href_path(href: &str) -> &str {
    let href = href.split(['?', '#']).next().unwrap_or(href);
    match href.split_once("://") {
        Some((_, rest)) => rest.find('/').map_or("/", |start| &rest[start..]),
        None => href,
    }
}

/// Whether two paths are equal once percent-decoded.
pub(crate) fn same_path(a: &str, b: &str) -> bool {
    decoded(a).eq(decoded(b))
}

/// Percent-decodes `path` (RFC 3986 §2.1), leaving a malformed escape as it
/// stands.
pub(crate) fn decoded(path: &str) -> impl Iterator<Item = u8> {
    let bytes = path.as_bytes();
    let mut i = 0;

    iter::from_fn(move || {
        let byte = *bytes.get(i)?;
        let hex = bytes
            .get(i + 1..i + 3)
            .filter(|hex| byte == b'%' && hex.iter().all(u8::is_ascii_hexdigit))
            .and_then(|hex| u8::from_str_radix(str::from_utf8(hex).ok()?, 16).ok());

        i += if hex.is_some() { 3 } else { 1 };
        Some(hex.unwrap_or(byte))
    })
}

/// A single property returned inside a `<prop>` element.
#[derive(Clone, Debug, Default)]
pub struct WebdavPropItem {
    /// Property local name (e.g. `displayname`, `resourcetype`).
    pub local: String,
    /// Concatenated descendant text, covering text properties as well as the
    /// `<href>` payload of principal and home-set properties.
    pub text: String,
    /// The direct child elements (e.g. `collection` and `calendar` under
    /// `<resourcetype>`).
    pub children: Vec<WebdavPropChild>,
}

/// A direct child element of a property, for the properties whose value is
/// markup rather than text.
#[derive(Clone, Debug, Default)]
pub struct WebdavPropChild {
    /// Child element local name (e.g. `collection`, `comp`).
    pub local: String,
    /// The child's `name` attribute, when it carries one: RFC 4791 §5.2.3
    /// spells a component type as `<C:comp name="VEVENT"/>`, putting the value
    /// in the attribute rather than in a text node.
    pub name: Option<String>,
    /// The child's own children, a few property values being nested markup
    /// rather than a flat list: RFC 3253 §3.1.5 spells `supported-report-set`
    /// as one `<supported-report>` per report, each holding a `<report>`
    /// holding the report element itself.
    pub children: Vec<WebdavPropChild>,
}

/// The value a property is set to in a `PROPPATCH`, `MKCOL` or `MKCALENDAR`
/// body.
///
/// Most WebDAV properties carry text, but a few carry markup, which would not
/// survive text escaping: `supported-calendar-component-set` (RFC 4791 §5.2.3)
/// is a list of `<C:comp/>` children.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WebdavPropValue<'a> {
    /// Text content, XML-escaped on the way out.
    Text(&'a str),
    /// A raw XML fragment, emitted verbatim; the caller owns its
    /// well-formedness and its escaping.
    Raw(String),
}

/// Emits the `xmlns` declarations of the given namespaces, deduped by URI and
/// in order. The empty-prefix namespace becomes the default namespace.
pub fn xmlns_decls(namespaces: &[WebdavNamespace]) -> String {
    let mut seen: Vec<&str> = Vec::new();
    let mut out = String::new();

    for ns in namespaces {
        if seen.contains(&ns.uri) {
            continue;
        }
        seen.push(ns.uri);

        if ns.prefix.is_empty() {
            out.push_str(&format!(" xmlns=\"{}\"", ns.uri));
        } else {
            out.push_str(&format!(" xmlns:{}=\"{}\"", ns.prefix, ns.uri));
        }
    }

    out
}

/// Escapes XML text content (`&`, `<`, `>`), a character XML 1.0 forbids
/// even escaped, such as a control one, becoming U+FFFD.
pub fn escape_text(text: &str) -> String {
    text.replace(|c| !is_char(c), "\u{FFFD}")
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Escapes a double-quoted XML attribute value (`&`, `<`, `>`, `"`).
pub fn escape_attr(value: &str) -> String {
    escape_text(value).replace('"', "&quot;")
}

/// Whether `body` holds an element named one of `locals`, whatever its
/// namespace prefix.
///
/// Read as XML rather than searched for as a substring, so a body merely
/// quoting the name is not one. Preconditions are matched this way, the RFCs
/// naming the element and only recommending the status that wraps it.
#[cfg(feature = "client")]
pub(crate) fn has_element(body: &str, locals: &[&str]) -> bool {
    XmlScanner::new(body)
        .any(|event| matches!(event, XmlEvent::Start { local, .. } if locals.contains(&local)))
}

/// Emits a `D:prop` block listing each property as an empty element.
pub fn prop_block(props: &[WebdavProperty]) -> String {
    let mut out = String::from("<D:prop>");
    for prop in props {
        out.push_str(&empty_element(*prop));
    }
    out.push_str("</D:prop>");
    out
}

/// Builds a `PROPFIND` request body (RFC 4918 §9.1) requesting `props`.
pub fn propfind_body(props: &[WebdavProperty]) -> Vec<u8> {
    let decls = xmlns_decls(&namespaces(&[], props));
    let mut body = format!("{XML_DECL}<D:propfind{decls}>");
    body.push_str(&prop_block(props));
    body.push_str("</D:propfind>");
    body.into_bytes()
}

/// Builds a `PROPPATCH` request body (RFC 4918 §9.2) setting each `(property,
/// value)` pair and removing each property in `remove`.
///
/// A `DAV:propertyupdate` carries both instruction kinds, applied in document
/// order, and only a `DAV:remove` deletes a property: omitting a property from
/// `set` leaves it as it was. An empty instruction block is left out entirely.
pub fn proppatch_body(
    set: &[(WebdavProperty, WebdavPropValue<'_>)],
    remove: &[WebdavProperty],
) -> Vec<u8> {
    let mut props: Vec<WebdavProperty> = set.iter().map(|(prop, _)| *prop).collect();
    props.extend_from_slice(remove);
    let mut nss = namespaces(&[], &props);
    nss.push(PROPERTYUPDATE.ns);
    let decls = xmlns_decls(&nss);
    let open = qualified(PROPERTYUPDATE.ns, PROPERTYUPDATE.local);

    let mut body = format!("{XML_DECL}<{open}{decls}>");
    if !set.is_empty() {
        body.push_str("<D:set><D:prop>");
        for (prop, value) in set {
            body.push_str(&value_element(*prop, value));
        }
        body.push_str("</D:prop></D:set>");
    }
    if !remove.is_empty() {
        body.push_str("<D:remove>");
        body.push_str(&prop_block(remove));
        body.push_str("</D:remove>");
    }
    body.push_str(&format!("</{open}>"));
    body.into_bytes()
}

/// Builds a `<root><set><prop>...</prop></set></root>` body setting each
/// `(property, value)` pair, rooted at `root`.
///
/// Backs the creation requests, which have nothing to remove: extended
/// `MKCOL` (RFC 5689 §3) and CalDAV `MKCALENDAR` (RFC 4791 §5.3.1).
/// [`proppatch_body`] is the update counterpart, carrying `DAV:remove`.
pub fn prop_set_body(
    root: WebdavProperty,
    set: &[(WebdavProperty, WebdavPropValue<'_>)],
) -> Vec<u8> {
    let props: Vec<WebdavProperty> = set.iter().map(|(prop, _)| *prop).collect();
    let mut nss = namespaces(&[], &props);
    nss.push(root.ns);
    let decls = xmlns_decls(&nss);
    let open = qualified(root.ns, root.local);

    let mut body = format!("{XML_DECL}<{open}{decls}><D:set><D:prop>");
    for (prop, value) in set {
        body.push_str(&value_element(*prop, value));
    }
    body.push_str(&format!("</D:prop></D:set></{open}>"));
    body.into_bytes()
}

/// Extracts a resource id from a `Location` header or an href: its last path
/// segment, query and fragment dropped, or [`None`] when that segment is empty.
///
/// The segment is percent-decoded when the decoding encodes back to it, as
/// [`collection_path`] and the item and card `join_path` encode an id, so the
/// id round-trips; it is kept as served otherwise (a decoded `/`, an escape
/// left in the decoding, an escape the encoder would not write).
///
/// A server may store a created resource under a name of its own and report it
/// here (Google does), in which case that name, not the one the caller sent, is
/// what addresses the resource afterwards.
pub fn id_from_location(location: &str) -> Option<String> {
    let path = location
        .split(['?', '#'])
        .next()
        .unwrap_or(location)
        .trim_end_matches('/');
    let segment = path.rsplit('/').next().unwrap_or_default();
    (!segment.is_empty()).then(|| segment_id(segment).into_owned())
}

/// Returns the path of the URL a request to `path` sends, as sent.
#[cfg(feature = "client")]
pub(crate) fn sent_href(base_url: &Url, path: &str) -> String {
    resolve(base_url, path).path().to_string()
}

/// Percent-encodes a resource name into one path segment (RFC 3986 §2.1),
/// every byte but the unreserved ones escaped.
///
/// A name the caller mints goes through here: the result is sent as it
/// stands, and a create returns the id a listing gives for it.
pub fn encode_id(name: &str) -> String {
    let mut id = String::with_capacity(name.len());
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            id.push(char::from(byte));
        } else {
            push_escape(&mut id, byte);
        }
    }
    id
}

/// Builds an extended `MKCOL` request body (RFC 5689 §3): a
/// `<resourcetype>` of `<collection/>` plus `resource_types`, and each
/// `set` property value.
pub fn mkcol_body(
    resource_types: &[WebdavProperty],
    set: &[(WebdavProperty, WebdavPropValue<'_>)],
) -> Vec<u8> {
    let mut props: Vec<WebdavProperty> = resource_types.to_vec();
    props.extend(set.iter().map(|(prop, _)| *prop));
    let decls = xmlns_decls(&namespaces(&[], &props));

    let mut body =
        format!("{XML_DECL}<D:mkcol{decls}><D:set><D:prop><D:resourcetype><D:collection/>");
    for resource_type in resource_types {
        body.push_str(&empty_element(*resource_type));
    }
    body.push_str("</D:resourcetype>");
    for (prop, value) in set {
        body.push_str(&value_element(*prop, value));
    }
    body.push_str("</D:prop></D:set></D:mkcol>");
    body.into_bytes()
}

/// Builds a `REPORT` query body (RFC 3253 §3.6) rooted at `root` (e.g.
/// `calendar-query`), requesting `props` and appending the raw `filter`
/// fragment.
///
/// `extra_ns` declares the namespaces the filter needs beyond those of `root`
/// and `props`.
pub fn report_query_body(
    root: WebdavProperty,
    extra_ns: &[WebdavNamespace],
    props: &[WebdavProperty],
    filter: &str,
) -> Vec<u8> {
    let mut nss = namespaces(extra_ns, props);
    nss.push(root.ns);
    let decls = xmlns_decls(&nss);

    let open = qualified(root.ns, root.local);

    let mut body = format!("{XML_DECL}<{open}{decls}>");
    body.push_str(&prop_block(props));
    body.push_str(filter);
    body.push_str(&format!("</{open}>"));
    body.into_bytes()
}

/// A representation [`webdav_propfind`](propfind::webdav_propfind) and
/// [`webdav_report`](report::webdav_report) parse a multistatus body into.
///
/// Implemented by [`WebdavMultistatus`], vocabulary-agnostic, and by
/// [`WebdavMultistatusOf`](typed::WebdavMultistatusOf), typed by the caller.
pub trait WebdavMultistatusParse: Sized + sealed::Sealed {
    /// Parses a `multistatus` body.
    fn parse(xml: &str) -> Result<Self, WebdavMultistatusParseError>;
}

pub(crate) mod sealed {
    pub trait Sealed {}
}

/// The `getetag` of a response, the one property enumerations read.
#[cfg(feature = "client")]
#[derive(Debug, Default, Deserialize)]
pub(crate) struct WebdavEtagProps {
    pub getetag: Option<String>,
}

/// Returns an entity tag without its surrounding quotes, when non-empty.
#[cfg(feature = "client")]
pub(crate) fn unquoted_etag(etag: Option<String>) -> Option<String> {
    etag.filter(|etag| !etag.is_empty())
        .map(|etag| unquoted(&etag).to_string())
}

/// Returns the opaque value of a strong entity tag (RFC 9110 §8.8.3), its
/// quotes dropped; a weak tag (`W/"..."`) is kept whole.
#[cfg(feature = "client")]
fn unquoted(etag: &str) -> &str {
    let value = etag.strip_prefix('"');
    value
        .and_then(|value| value.strip_suffix('"'))
        .unwrap_or(etag)
}

/// The local names of a property's children, e.g. the types a
/// `resourcetype` lists.
#[cfg(feature = "client")]
#[derive(Debug, Default, Deserialize)]
pub(crate) struct WebdavChildNames(pub BTreeMap<String, ()>);

/// The hrefs a property names, e.g. the home sets of a principal: its `href`
/// children, or its own text when it has none.
#[cfg(feature = "client")]
#[derive(Debug, Default)]
pub(crate) struct WebdavHrefs(pub Vec<String>);

#[cfg(feature = "client")]
impl<'de> Deserialize<'de> for WebdavHrefs {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(WebdavHrefsVisitor)
    }
}

#[cfg(feature = "client")]
struct WebdavHrefsVisitor;

#[cfg(feature = "client")]
impl<'de> Visitor<'de> for WebdavHrefsVisitor {
    type Value = WebdavHrefs;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("href elements or text")
    }

    fn visit_unit<E>(self) -> Result<WebdavHrefs, E> {
        Ok(WebdavHrefs::default())
    }

    fn visit_str<E>(self, text: &str) -> Result<WebdavHrefs, E> {
        Ok(WebdavHrefs(Vec::from([text.to_string()])))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<WebdavHrefs, A::Error> {
        let mut hrefs = Vec::new();

        while let Some(key) = map.next_key::<String>()? {
            if key == "href" {
                hrefs = map.next_value()?;
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }

        Ok(WebdavHrefs(hrefs))
    }
}

/// A `supported-report-set` (RFC 3253 §3.1.5): one `supported-report` per
/// report, each holding a `report` holding the report element itself.
#[cfg(feature = "client")]
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) struct WebdavReportSet {
    #[serde(default)]
    pub supported_report: Vec<WebdavSupportedReport>,
}

#[cfg(feature = "client")]
impl WebdavReportSet {
    /// Returns the local names of the advertised reports.
    pub(crate) fn reports(self) -> BTreeSet<String> {
        self.supported_report
            .into_iter()
            .flat_map(|supported| supported.report.0.into_keys())
            .collect()
    }
}

/// One `supported-report` of a [`WebdavReportSet`].
#[cfg(feature = "client")]
#[derive(Debug, Default, Deserialize)]
pub(crate) struct WebdavSupportedReport {
    #[serde(default)]
    pub report: WebdavChildNames,
}

/// A `current-user-privilege-set` (RFC 3744 §5.4): one `privilege` per
/// privilege, each holding the privilege element itself.
#[cfg(feature = "client")]
#[derive(Debug, Default, Deserialize)]
pub(crate) struct WebdavPrivilegeSet {
    #[serde(default)]
    pub privilege: Vec<WebdavChildNames>,
}

#[cfg(feature = "client")]
impl WebdavPrivilegeSet {
    /// Returns the local names of the privileges granted.
    pub(crate) fn privileges(self) -> BTreeSet<String> {
        self.privilege
            .into_iter()
            .flat_map(|privilege| privilege.0.into_keys())
            .collect()
    }
}

/// Returns `text` unless it is empty.
#[cfg(feature = "client")]
pub(crate) fn non_empty(text: Option<String>) -> Option<String> {
    text.filter(|text| !text.is_empty())
}

/// The multistatus elements [`parse_multistatus`] acts on, by local name and
/// position.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Tag {
    Multistatus,
    Response,
    Propstat,
    Prop,
    Href,
    Status,
    SyncToken,
    Other,
}

impl Tag {
    /// The tag of the element `local` under `parent`, a property value being
    /// free to reuse the names of the envelope.
    fn of(parent: Option<Self>, local: &str) -> Self {
        let local = local.as_bytes();

        match parent {
            None if local == b"multistatus" => Self::Multistatus,
            Some(Self::Multistatus) => match local {
                b"response" => Self::Response,
                b"sync-token" => Self::SyncToken,
                _ => Self::Other,
            },
            Some(Self::Response) => match local {
                b"href" => Self::Href,
                b"status" => Self::Status,
                b"propstat" => Self::Propstat,
                _ => Self::Other,
            },
            Some(Self::Propstat) => match local {
                b"status" => Self::Status,
                b"prop" => Self::Prop,
                _ => Self::Other,
            },
            _ => Self::Other,
        }
    }

    /// Whether the element's descendant text is never read.
    fn is_structural(self) -> bool {
        matches!(
            self,
            Self::Multistatus | Self::Response | Self::Propstat | Self::Prop
        )
    }

    /// Whether the element's own text is read.
    fn is_read(self) -> bool {
        matches!(self, Self::Href | Self::Status | Self::SyncToken)
    }
}

/// An element open while parsing a multistatus body.
struct OpenElement<'a> {
    /// The local name.
    local: &'a str,
    /// The local name, as far as the parser tells them apart.
    tag: Tag,
    /// The accumulated text, borrowed until a second piece joins it.
    text: Cow<'a, str>,
    /// The direct children.
    children: Vec<WebdavPropChild>,
    /// Whether the children surface, the element sitting in a property.
    keeps: bool,
    /// Whether the text is read.
    wants: bool,
}

/// Parses a `multistatus` body into vocabulary-agnostic entries.
///
/// Matching is by local name, prefixes ignored, the envelope by position,
/// and only properties under a 2xx `propstat` land in `props`. A response
/// carrying none survives as an entry (removal and truncation rows).
///
/// A body that is not one whole `multistatus` document fails, as does nesting
/// past [`MULTISTATUS_MAX_DEPTH`]: a listing missing a member would read as
/// its removal. Text outside the root is ignored.
pub fn parse_multistatus(xml: &str) -> Result<WebdavMultistatus, WebdavMultistatusParseError> {
    let mut events = XmlScanner::new(xml);
    let mut responses: Vec<WebdavResponseEntry> = Vec::new();
    let mut sync_token: Option<String> = None;
    let mut stack: Vec<OpenElement> = Vec::with_capacity(16);
    let mut closed = false;
    let mut response: Option<WebdavResponseEntry> = None;
    let mut propstat_props: Vec<WebdavPropItem> = Vec::new();
    let mut propstat_status: Option<u16> = None;

    for event in events.by_ref() {
        match event {
            XmlEvent::Start {
                local,
                attrs,
                empty,
                ..
            } => {
                let depth = stack.len();
                let parent = stack.last_mut();
                let tag = Tag::of(parent.as_ref().map(|open| open.tag), local);
                let child = |local: &str| WebdavPropChild {
                    local: local.to_string(),
                    name: attr(attrs, "name").map(decode_attr),
                    ..Default::default()
                };

                if parent.is_none() {
                    if closed {
                        let err = WebdavMultistatusParseError::Incomplete(responses.len());
                        return Err(err);
                    }

                    if tag != Tag::Multistatus {
                        let root = local.to_string();
                        return Err(WebdavMultistatusParseError::UnexpectedRoot(root));
                    }

                    closed = empty;
                }

                if empty {
                    match parent {
                        Some(open) if open.tag == Tag::Prop => {
                            propstat_props.push(WebdavPropItem {
                                local: local.to_string(),
                                ..Default::default()
                            });
                        }
                        Some(open) if open.keeps => open.children.push(child(local)),
                        _ => {}
                    }
                    continue;
                }

                if depth == MULTISTATUS_MAX_DEPTH {
                    let err = WebdavMultistatusParseError::TooDeep(MULTISTATUS_MAX_DEPTH);
                    return Err(err);
                }

                // NOTE: an element's children only surface inside a property,
                // and its text only when read or rising into a property, so
                // the envelope gathers neither.
                let read = tag.is_read();
                let (keeps, wants) = match parent {
                    Some(open) => {
                        if open.keeps {
                            open.children.push(child(local));
                        }

                        let in_prop = open.tag == Tag::Prop;
                        let rises = !in_prop && !open.tag.is_structural() && open.wants;
                        (in_prop || open.keeps, in_prop || read || rises)
                    }
                    None => (false, read),
                };

                match tag {
                    Tag::Response => response = Some(WebdavResponseEntry::default()),
                    Tag::Propstat => {
                        propstat_props.clear();
                        propstat_status = None;
                    }
                    _ => {}
                }

                stack.push(OpenElement {
                    local,
                    tag,
                    text: Cow::Borrowed(""),
                    children: Vec::new(),
                    keeps,
                    wants,
                });
            }
            XmlEvent::Text { raw, clean } => {
                if let Some(open) = stack.last_mut()
                    && open.wants
                {
                    if clean == raw.len() {
                        push_text(&mut open.text, Cow::Borrowed(raw));
                    } else {
                        decode_text(raw, clean, open.text.to_mut());
                    }
                }
            }
            XmlEvent::Cdata(raw) => {
                if let Some(open) = stack.last_mut()
                    && open.wants
                {
                    push_text(&mut open.text, Cow::Borrowed(raw));
                }
            }
            XmlEvent::End(close) => {
                let Some(OpenElement {
                    local: name,
                    tag,
                    mut text,
                    mut children,
                    ..
                }) = stack.pop_if(|open| same_name(open.local, close))
                else {
                    let err = WebdavMultistatusParseError::Incomplete(responses.len());
                    return Err(err);
                };

                let parent = stack.last().map(|parent| parent.tag);
                closed = parent.is_none();

                // NOTE: the popped element is its parent's last child, and
                // takes its children along. A property keeps them instead,
                // below.
                if let Some(open) = stack.last_mut()
                    && parent != Some(Tag::Prop)
                {
                    if !open.tag.is_structural() && open.wants {
                        push_text(&mut open.text, mem::take(&mut text));
                    }

                    if open.keeps
                        && let Some(entry) = open.children.last_mut()
                    {
                        entry.children = mem::take(&mut children);
                    }
                }

                match tag {
                    Tag::Response => {
                        if let Some(entry) = response.take() {
                            responses.push(entry);
                        }
                    }
                    Tag::Propstat => {
                        if let Some(entry) = response.as_mut() {
                            match propstat_status {
                                Some(status) if status / 100 == 2 => {
                                    entry.props.append(&mut propstat_props)
                                }
                                Some(status) => {
                                    entry.failures.extend(propstat_props.drain(..).map(|item| {
                                        WebdavPropFailure {
                                            status,
                                            property: item.local,
                                        }
                                    }))
                                }
                                None => {}
                            }
                        }
                        propstat_props.clear();
                        propstat_status = None;
                    }
                    Tag::Status if parent == Some(Tag::Propstat) => {
                        propstat_status = status_code(&text);
                    }
                    Tag::Status => {
                        if let Some(entry) = response.as_mut() {
                            entry.status = status_code(&text);
                        }
                    }
                    Tag::SyncToken => {
                        let text = text.trim();
                        if !text.is_empty() {
                            sync_token = Some(text.to_string());
                        }
                    }
                    Tag::Href => {
                        if let Some(entry) = response.as_mut()
                            && entry.href.is_empty()
                        {
                            entry.href = text.trim().to_string();
                        }
                    }
                    _ if parent == Some(Tag::Prop) => {
                        propstat_props.push(WebdavPropItem {
                            local: name.to_string(),
                            text: text.into_owned(),
                            children,
                        });
                    }
                    _ => {}
                }
            }
        }
    }

    if !closed || !events.is_done() {
        let err = WebdavMultistatusParseError::Incomplete(responses.len());
        return Err(err);
    }

    Ok(WebdavMultistatus {
        responses,
        sync_token,
    })
}

/// Appends a text piece, keeping the first one borrowed.
fn push_text<'a>(text: &mut Cow<'a, str>, piece: Cow<'a, str>) {
    if text.is_empty() {
        *text = piece;
    } else if !piece.is_empty() {
        text.to_mut().push_str(&piece);
    }
}
/// Resolves `path` against `base_url`.
///
/// An empty path returns `base_url` unchanged, an absolute path replaces the
/// base path and a relative one is appended to it. Falls back to `base_url`
/// when the join fails or leaves its origin: a request carries the credential
/// where its URL points.
pub fn resolve(base_url: &Url, path: &str) -> Url {
    if path.is_empty() {
        return base_url.clone();
    }

    if path.starts_with('/')
        && let Ok(mut url) = Url::parse(base_url.as_str())
    {
        url.set_path(path);
        return url;
    }

    let mut base = base_url.clone();
    if !base.path().ends_with('/') {
        let mut new_path = base.path().to_string();
        new_path.push('/');
        base.set_path(&new_path);
    }

    match base.join(path) {
        Ok(url) if url.origin() == base_url.origin() => url,
        _ => base_url.clone(),
    }
}

/// Reads the `ETag` header (RFC 9110 §8.8.3) out of an HTTP response: the
/// opaque value of a strong tag, its quotes dropped, a weak tag kept whole.
#[cfg(feature = "client")]
pub fn read_etag(response: &HttpResponse) -> Option<String> {
    response.header("etag").map(|raw| unquoted(raw).into())
}

/// Resolves an `<href>` value against `base_url`, joining when the href is
/// relative. Returns [`None`] when the href cannot be parsed, or when its path
/// is opaque (`x:http://evil.example/`), which can be a URL of its own.
pub fn resolve_href(base_url: &Url, href: &str) -> Option<Url> {
    let url = match Url::parse(href) {
        Ok(url) => url,
        Err(url::ParseError::RelativeUrlWithoutBase) => base_url.join(href).ok()?,
        Err(_) => return None,
    };

    (!url.cannot_be_a_base()).then_some(url)
}

/// Trace-logs every property of `entry` whose local name is not in `known`, so
/// a `from_props` mapper surfaces what it ignores without failing.
pub fn trace_unrecognized(entry: &WebdavResponseEntry, known: &[WebdavProperty]) {
    for item in &entry.props {
        if !known.iter().any(|prop| prop.local == item.local) {
            trace!("ignoring unrecognized WebDAV property {}", item.local);
        }
    }
}

/// Extracts the numeric code out of an HTTP status line (e.g. `HTTP/1.1 404 Not
/// Found`).
pub(crate) fn status_code(text: &str) -> Option<u16> {
    let line = text.trim_ascii().as_bytes();

    // NOTE: the status line servers write, read without splitting.
    if let Some((b"HTTP/1.1 ", rest)) = line.split_first_chunk::<9>()
        && let Some((code, [] | [b' ', ..])) = rest.split_first_chunk::<3>()
        && code.iter().all(u8::is_ascii_digit)
    {
        return Some(
            code.iter()
                .fold(0, |code, digit| code * 10 + u16::from(digit - b'0')),
        );
    }

    text.split_whitespace().nth(1)?.parse().ok()
}

/// Returns a response body as text, borrowed when it is UTF-8, each invalid
/// sequence replaced otherwise.
///
/// `str::from_utf8` checks ASCII a word at a time, where
/// `String::from_utf8_lossy` reads byte by byte.
#[cfg(feature = "client")]
pub(crate) fn body_text(body: &[u8]) -> Cow<'_, str> {
    match str::from_utf8(body) {
        Ok(text) => Cow::Borrowed(text),
        Err(_) => String::from_utf8_lossy(body),
    }
}

/// Boils an error response body down to one readable line.
///
/// Servers answer with a DAV condition, an HTML page (Fastmail) or nothing
/// (iCloud), so the human-written `responsedescription` wins, then an HTML
/// `title`, then stripped markup. An empty body summarises to nothing.
pub fn summarize_body(body: &str) -> String {
    let text = element_text(body, "responsedescription")
        .or_else(|| element_text(body, "title"))
        .unwrap_or_else(|| strip_markup(body));
    let text = text.trim();

    match text.char_indices().nth(SUMMARY_LEN) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_string(),
    }
}

/// Returns the trimmed text of the first `<local>` element found, whatever its
/// namespace prefix, when it carries any.
fn element_text(body: &str, local: &str) -> Option<String> {
    let open = format!("{local}>");
    let start = body.find(&open)? + open.len();
    let rest = &body[start..];
    let end = rest.find("</")?;
    let text = rest[..end].trim();

    (!text.is_empty()).then(|| text.to_string())
}

/// Drops every `<...>` tag and collapses the remaining whitespace.
fn strip_markup(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut in_tag = false;

    for ch in body.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if in_tag => continue,
            ch if ch.is_whitespace() => {
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            ch => out.push(ch),
        }
    }

    out
}

/// Renders a summarised body as an error-message suffix, or nothing at all when
/// there is no summary to show.
pub fn summarized(body: &str) -> String {
    match summarize_body(body) {
        summary if summary.is_empty() => String::new(),
        summary => format!(": {summary}"),
    }
}

/// Collects `DAV:` plus `extra` plus every property namespace.
fn namespaces(extra: &[WebdavNamespace], props: &[WebdavProperty]) -> Vec<WebdavNamespace> {
    let mut nss = Vec::with_capacity(1 + extra.len() + props.len());
    nss.push(DAV);
    nss.extend_from_slice(extra);
    nss.extend(props.iter().map(|prop| prop.ns));
    nss
}

fn qualified(ns: WebdavNamespace, local: &str) -> String {
    if ns.prefix.is_empty() {
        local.to_string()
    } else {
        format!("{}:{local}", ns.prefix)
    }
}

fn empty_element(prop: WebdavProperty) -> String {
    format!("<{}/>", qualified(prop.ns, prop.local))
}

fn value_element(prop: WebdavProperty, value: &WebdavPropValue<'_>) -> String {
    let name = qualified(prop.ns, prop.local);
    let inner = match value {
        WebdavPropValue::Text(text) => escape_text(text),
        WebdavPropValue::Raw(xml) => xml.clone(),
    };
    format!("<{name}>{inner}</{name}>")
}

#[cfg(test)]
mod tests {
    extern crate std;

    #[cfg(feature = "client")]
    use alloc::borrow::Cow;
    use alloc::{format, string::ToString, vec};

    use std::{sync::OnceLock, thread::Builder};

    #[cfg(feature = "client")]
    use crate::rfc4918::request::WebdavRequest;
    use crate::{
        rfc4791::item::join_path as item_join_path, rfc4918::*, rfc6352::addressbook::ADDRESS_DATA,
    };

    #[cfg(feature = "client")]
    const UA: &str = "io-webdav/test";

    const ROW: &str = "<d:response><d:href>/a.ics</d:href></d:response>";

    fn base() -> &'static Url {
        static BASE: OnceLock<Url> = OnceLock::new();
        BASE.get_or_init(|| Url::parse("https://dav.example.org/dav/").unwrap())
    }

    /// A multistatus whose single property nests `levels` elements.
    fn nested(levels: usize) -> String {
        format!(
            "<multistatus><response><href>/a/</href><propstat><prop><p>{}x{}</p></prop>\
             <status>HTTP/1.1 200 OK</status></propstat></response></multistatus>",
            "<a>".repeat(levels),
            "</a>".repeat(levels),
        )
    }

    /// Runs `f` on a 1 MiB stack, the size of an ordinary Android thread.
    fn on_small_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        Builder::new()
            .stack_size(1024 * 1024)
            .spawn(f)
            .unwrap()
            .join()
            .unwrap()
    }

    const CALDAV: WebdavNamespace = WebdavNamespace {
        uri: "urn:ietf:params:xml:ns:caldav",
        prefix: "C",
    };
    const CALENDAR: WebdavProperty = WebdavProperty {
        ns: CALDAV,
        local: "calendar",
    };
    const CALENDAR_DATA: WebdavProperty = WebdavProperty {
        ns: CALDAV,
        local: "calendar-data",
    };

    #[test]
    fn propfind_body_lists_props_with_namespaces() {
        let body = propfind_body(&[DISPLAYNAME, CALENDAR_DATA]);
        let xml = core::str::from_utf8(&body).unwrap();
        assert!(xml.contains("xmlns:D=\"DAV:\""));
        assert!(xml.contains("xmlns:C=\"urn:ietf:params:xml:ns:caldav\""));
        assert!(xml.contains("<D:displayname/>"));
        assert!(xml.contains("<C:calendar-data/>"));
    }

    #[test]
    fn mkcol_body_carries_resourcetype_and_values() {
        let body = mkcol_body(
            &[CALENDAR],
            &[(DISPLAYNAME, WebdavPropValue::Text("Personal & co"))],
        );
        let xml = core::str::from_utf8(&body).unwrap();
        assert!(xml.contains("<D:resourcetype><D:collection/><C:calendar/></D:resourcetype>"));
        assert!(xml.contains("<D:displayname>Personal &amp; co</D:displayname>"));
    }

    #[test]
    fn proppatch_body_wraps_values_in_propertyupdate() {
        let body = proppatch_body(&[(DISPLAYNAME, WebdavPropValue::Text("Renamed"))], &[]);
        let xml = core::str::from_utf8(&body).unwrap();
        assert!(xml.contains("<D:propertyupdate xmlns:D=\"DAV:\">"));
        assert!(
            xml.contains("<D:set><D:prop><D:displayname>Renamed</D:displayname></D:prop></D:set>")
        );
        assert!(!xml.contains("<D:remove>"));
        assert!(xml.ends_with("</D:propertyupdate>"));
    }

    #[test]
    fn proppatch_body_removes_the_given_properties() {
        const DESCRIPTION: WebdavProperty = WebdavProperty {
            ns: CALDAV,
            local: "calendar-description",
        };
        let body = proppatch_body(
            &[(DISPLAYNAME, WebdavPropValue::Text("Renamed"))],
            &[DESCRIPTION],
        );
        let xml = core::str::from_utf8(&body).unwrap();

        assert!(xml.contains("xmlns:C=\"urn:ietf:params:xml:ns:caldav\""));
        assert!(
            xml.contains("<D:set><D:prop><D:displayname>Renamed</D:displayname></D:prop></D:set>")
        );
        assert!(xml.contains("<D:remove><D:prop><C:calendar-description/></D:prop></D:remove>"));
    }

    #[test]
    fn proppatch_body_leaves_out_empty_instruction_blocks() {
        let body = proppatch_body(&[], &[DISPLAYNAME]);
        let xml = core::str::from_utf8(&body).unwrap();
        assert!(!xml.contains("<D:set>"));
        assert!(xml.contains("<D:remove><D:prop><D:displayname/></D:prop></D:remove>"));

        let body = proppatch_body(&[], &[]);
        let xml = core::str::from_utf8(&body).unwrap();
        assert!(xml.contains("<D:propertyupdate xmlns:D=\"DAV:\"></D:propertyupdate>"));
    }

    #[test]
    fn prop_set_body_roots_at_the_given_element() {
        const MKCALENDAR: WebdavProperty = WebdavProperty {
            ns: CALDAV,
            local: "mkcalendar",
        };
        let body = prop_set_body(MKCALENDAR, &[(DISPLAYNAME, WebdavPropValue::Text("Work"))]);
        let xml = core::str::from_utf8(&body).unwrap();
        assert!(xml.contains("<C:mkcalendar "));
        assert!(xml.contains("xmlns:C=\"urn:ietf:params:xml:ns:caldav\""));
        assert!(
            xml.contains("<D:set><D:prop><D:displayname>Work</D:displayname></D:prop></D:set>")
        );
        assert!(xml.ends_with("</C:mkcalendar>"));
    }

    #[test]
    fn a_raw_prop_value_is_emitted_as_markup() {
        const COMPONENT_SET: WebdavProperty = WebdavProperty {
            ns: CALDAV,
            local: "supported-calendar-component-set",
        };
        let comps = WebdavPropValue::Raw("<C:comp name=\"VEVENT\"/>".to_string());
        let body = proppatch_body(&[(COMPONENT_SET, comps)], &[]);
        let xml = core::str::from_utf8(&body).unwrap();
        assert!(xml.contains(
            "<C:supported-calendar-component-set><C:comp name=\"VEVENT\"/></C:supported-calendar-component-set>"
        ));
    }

    #[cfg(feature = "client")]
    #[test]
    fn body_text_borrows_utf8_and_replaces_invalid_sequences() {
        let body = "<d:a>é</d:a>".as_bytes();
        let Cow::Borrowed(text) = body_text(body) else {
            panic!("UTF-8 body copied");
        };
        assert_eq!(text.as_ptr(), body.as_ptr());
        assert_eq!(body_text(b"<a>\xff</a>"), "<a>\u{fffd}</a>");
    }

    #[test]
    fn parse_multistatus_reads_child_name_attributes() {
        let xml = r#"<?xml version="1.0"?>
        <d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
          <d:response>
            <d:href>/dav/calendars/personal/</d:href>
            <d:propstat>
              <d:prop>
                <c:supported-calendar-component-set>
                  <c:comp name="VEVENT"/>
                  <c:comp name="VTODO"/>
                </c:supported-calendar-component-set>
              </d:prop>
              <d:status>HTTP/1.1 200 OK</d:status>
            </d:propstat>
          </d:response>
        </d:multistatus>"#;

        const COMPONENT_SET: WebdavProperty = WebdavProperty {
            ns: CALDAV,
            local: "supported-calendar-component-set",
        };
        let ms = parse_multistatus(xml).unwrap();
        let children = &ms.responses[0].prop(COMPONENT_SET).unwrap().children;
        let names: Vec<_> = children
            .iter()
            .filter_map(|child| child.name.clone())
            .collect();
        assert_eq!(names, ["VEVENT", "VTODO"]);
        assert_eq!(ms.responses[0].text(COMPONENT_SET), None);
    }

    #[test]
    fn id_from_location_takes_the_last_segment() {
        let location = "https://dav.example.org/dav/books/contacts/server-9f8e7d?v=2#frag";
        assert_eq!(
            id_from_location(location),
            Some("server-9f8e7d".to_string())
        );
        assert_eq!(
            id_from_location("/dav/books/contacts/"),
            Some("contacts".to_string())
        );
        assert_eq!(id_from_location(""), None);
        assert_eq!(id_from_location("/"), None);
    }

    #[test]
    fn parse_multistatus_collects_2xx_props() {
        let xml = r#"<?xml version="1.0"?>
        <d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
          <d:response>
            <d:href>/dav/calendars/personal/</d:href>
            <d:propstat>
              <d:prop>
                <d:displayname>Personal</d:displayname>
                <d:resourcetype><d:collection/><c:calendar/></d:resourcetype>
              </d:prop>
              <d:status>HTTP/1.1 200 OK</d:status>
            </d:propstat>
          </d:response>
          <d:response>
            <d:href>/dav/calendars/other/</d:href>
            <d:propstat>
              <d:prop><d:displayname>Hidden</d:displayname></d:prop>
              <d:status>HTTP/1.1 404 Not Found</d:status>
            </d:propstat>
          </d:response>
        </d:multistatus>"#;

        let ms = parse_multistatus(xml).unwrap();
        assert_eq!(ms.responses.len(), 2);

        let first = &ms.responses[0];
        assert_eq!(first.id(), "personal");
        assert_eq!(first.text(DISPLAYNAME), Some("Personal"));
        assert!(first.has_resource_type(RESOURCETYPE, CALENDAR));

        assert_eq!(ms.responses[1].text(DISPLAYNAME), None);
    }

    #[test]
    fn parse_multistatus_reads_sync_collection_rows() {
        let xml = r#"<?xml version="1.0"?>
        <d:multistatus xmlns:d="DAV:">
          <d:response>
            <d:href>/dav/addressbooks/contacts/changed.vcf</d:href>
            <d:propstat>
              <d:prop><d:getetag>"etag-1"</d:getetag></d:prop>
              <d:status>HTTP/1.1 200 OK</d:status>
            </d:propstat>
          </d:response>
          <d:response>
            <d:href>/dav/addressbooks/contacts/removed.vcf</d:href>
            <d:status>HTTP/1.1 404 Not Found</d:status>
          </d:response>
          <d:response>
            <d:href>/dav/addressbooks/contacts/</d:href>
            <d:status>HTTP/1.1 507 Insufficient Storage</d:status>
          </d:response>
          <d:sync-token>http://example.com/ns/sync/1234</d:sync-token>
        </d:multistatus>"#;

        let ms = parse_multistatus(xml).unwrap();
        assert_eq!(
            ms.sync_token.as_deref(),
            Some("http://example.com/ns/sync/1234")
        );
        assert_eq!(ms.responses.len(), 3);

        let changed = &ms.responses[0];
        assert_eq!(changed.status, None);
        assert_eq!(changed.text(GETETAG), Some("\"etag-1\""));

        let removed = &ms.responses[1];
        assert_eq!(removed.status, Some(404));
        assert!(removed.props.is_empty());

        let truncated = &ms.responses[2];
        assert_eq!(truncated.status, Some(507));
        assert!(truncated.props.is_empty());
    }

    #[test]
    fn parse_multistatus_reads_nested_href() {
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

        let principal = WebdavProperty {
            ns: DAV,
            local: "current-user-principal",
        };
        let ms = parse_multistatus(xml).unwrap();
        let entry = &ms.responses[0];
        assert_eq!(entry.text(principal), Some("/principals/alice/"));
    }

    #[test]
    fn getetag_uses_the_dav_prefix() {
        assert_eq!(empty_or(GETETAG), "<D:getetag/>");
    }

    fn empty_or(prop: WebdavProperty) -> String {
        let body = propfind_body(&[prop]);
        let xml = core::str::from_utf8(&body).unwrap().to_string();
        let start = xml.find("<D:prop>").unwrap() + "<D:prop>".len();
        let end = xml.find("</D:prop>").unwrap();
        xml[start..end].to_string()
    }

    #[test]
    fn xmlns_decls_dedupes_and_supports_the_default_namespace() {
        const DEFAULT: WebdavNamespace = WebdavNamespace {
            uri: "urn:x-test:default",
            prefix: "",
        };
        let decls = xmlns_decls(&[DAV, DAV, DEFAULT, CALDAV]);
        assert_eq!(
            decls,
            " xmlns:D=\"DAV:\" xmlns=\"urn:x-test:default\" xmlns:C=\"urn:ietf:params:xml:ns:caldav\""
        );
    }

    #[test]
    fn report_query_body_supports_an_unprefixed_root() {
        const ROOT: WebdavProperty = WebdavProperty {
            ns: WebdavNamespace {
                uri: "urn:x-test:default",
                prefix: "",
            },
            local: "custom-query",
        };
        let body = report_query_body(ROOT, &[], &[GETETAG], "<x/>");
        let xml = core::str::from_utf8(&body).unwrap();
        assert!(xml.contains("<custom-query"));
        assert!(xml.ends_with("</custom-query>"));
        assert!(xml.contains("<D:prop><D:getetag/></D:prop><x/>"));
    }

    #[test]
    fn parse_multistatus_reads_cdata_and_resolves_entities() {
        let xml = r#"<d:multistatus xmlns:d="DAV:">
      <d:response>
        <d:href><![CDATA[/dav/books/contacts/]]></d:href>
        <d:href>/dav/ignored-second-href/</d:href>
        <d:propstat>
          <d:prop>
            <d:displayname>A &amp; B &lt;&gt; &quot;&apos; &#x21; &bogus;</d:displayname>
            <d:getetag/>
          </d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
    </d:multistatus>"#;

        let ms = parse_multistatus(xml).unwrap();
        let entry = &ms.responses[0];
        assert_eq!(entry.href, "/dav/books/contacts/");
        assert_eq!(entry.id(), "contacts");
        assert_eq!(entry.text(DISPLAYNAME), Some("A & B <> \"' ! &bogus;"));

        let etag = entry.prop(GETETAG).expect("empty getetag kept as a prop");
        assert!(etag.text.is_empty());
        assert!(entry.text(GETETAG).is_none());
    }

    #[test]
    fn parse_multistatus_normalises_text_and_attributes() {
        let xml = "<d:multistatus xmlns:d=\"DAV:\" xmlns:c=\"urn:ietf:params:xml:ns:caldav\">\
      <d:response><d:href>/cal/</d:href><d:propstat><d:prop>\
      <d:displayname>a\r\nb\rc &#65; &#xZZ; &#1114112; &amp</d:displayname>\
      <c:supported-calendar-component-set>\
      <c:comp name=\"V\tEV&#x45;NT\r\n\"/><c:comp x:name=\"ignored\"></c:comp>\
      </c:supported-calendar-component-set>\
      </d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>\
      </d:multistatus>";

        let ms = parse_multistatus(xml).unwrap();
        let entry = &ms.responses[0];
        assert_eq!(
            entry.text(DISPLAYNAME),
            Some("a\nb\nc A &#xZZ; &#1114112; &amp")
        );

        let set = entry
            .props
            .iter()
            .find(|item| item.local == "supported-calendar-component-set")
            .expect("component set parsed");
        assert_eq!(set.children[0].name.as_deref(), Some("V EVENT "));
        assert_eq!(set.children[1].name, None);
    }

    #[test]
    fn parse_multistatus_fails_past_the_max_depth() {
        // NOTE: 6000 levels, a 42 KB body that overflowed a 1 MiB stack
        // through the recursive clone of the children; run on a stack the
        // size of an Android thread.
        let xml = nested(6000);
        let err = on_small_stack(move || parse_multistatus(&xml).unwrap_err());
        assert_eq!(
            err,
            WebdavMultistatusParseError::TooDeep(MULTISTATUS_MAX_DEPTH)
        );
    }

    #[test]
    fn parse_multistatus_fails_past_the_max_depth_on_a_large_body() {
        let xml = nested(200_000);
        let err = on_small_stack(move || parse_multistatus(&xml).unwrap_err());
        assert_eq!(
            err,
            WebdavMultistatusParseError::TooDeep(MULTISTATUS_MAX_DEPTH)
        );
    }

    #[test]
    fn parse_multistatus_keeps_the_children_at_the_max_depth() {
        // NOTE: multistatus, response, propstat, prop and the property
        // itself take five levels.
        let levels = MULTISTATUS_MAX_DEPTH - 5;
        let xml = nested(levels);
        let ms = on_small_stack(move || parse_multistatus(&xml).unwrap());

        let mut depth = 0;
        let mut children = &ms.responses[0].props[0].children;
        while let Some(child) = children.first() {
            depth += 1;
            children = &child.children;
        }

        assert_eq!(depth, levels);
        assert_eq!(ms.responses[0].props[0].text, "x");
    }

    #[test]
    fn parse_multistatus_is_linear_in_wide_bodies() {
        // NOTE: 20000 responses, each with nested property markup; the old
        // parser copied every subtree into each ancestor on close.
        let row = "<D:response><D:href>/a/</D:href><D:propstat><D:prop>\
               <D:supported-report-set><D:supported-report><D:report>\
               <D:sync-collection/></D:report></D:supported-report>\
               </D:supported-report-set></D:prop>\
               <D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>";
        let xml = format!(
            "<D:multistatus xmlns:D=\"DAV:\">{}</D:multistatus>",
            row.repeat(20_000)
        );
        let ms = on_small_stack(move || parse_multistatus(&xml).unwrap());
        assert_eq!(ms.responses.len(), 20_000);
        assert!(
            ms.responses[19_999]
                .supported_reports()
                .contains("sync-collection")
        );
    }

    #[test]
    fn parse_multistatus_fails_at_a_mismatched_close() {
        let xml = r#"<d:multistatus xmlns:d="DAV:">
      <d:response><d:href>/a/</d:href></d:response>
      <d:response><d:href>/b/</d:wrong></d:response>
    </d:multistatus>"#;

        assert_eq!(
            parse_multistatus(xml).unwrap_err(),
            WebdavMultistatusParseError::Incomplete(1)
        );
    }

    #[test]
    fn parse_multistatus_fails_on_a_body_that_is_not_a_whole_multistatus() {
        let html = "<html><head><title>Sign in</title></head><body>Please log in</body></html>";
        let cut = format!("<d:multistatus xmlns:d=\"DAV:\">{ROW}<d:response><d:href>/b.ics</d:hr");
        let open = format!("<d:multistatus xmlns:d=\"DAV:\">{ROW}");
        let twice = format!("<d:multistatus xmlns:d=\"DAV:\">{ROW}</d:multistatus>{ROW}");

        for (body, err) in [
            (
                html,
                WebdavMultistatusParseError::UnexpectedRoot("html".into()),
            ),
            (&cut, WebdavMultistatusParseError::Incomplete(1)),
            (&open, WebdavMultistatusParseError::Incomplete(1)),
            (&twice, WebdavMultistatusParseError::Incomplete(1)),
            ("", WebdavMultistatusParseError::Incomplete(0)),
        ] {
            assert_eq!(parse_multistatus(body).unwrap_err(), err, "{body}");
        }
    }

    #[test]
    fn parse_multistatus_reads_the_envelope_by_position() {
        // NOTE: the shape of an expand-property answer (RFC 3253 §3.8).
        let xml = r#"<d:multistatus xmlns:d="DAV:">
      <d:response>
        <d:href>/principals/alice/</d:href>
        <d:propstat>
          <d:prop>
            <d:group-membership>
              <d:response>
                <d:href>/principals/staff/</d:href>
                <d:propstat>
                  <d:prop><d:displayname>Staff</d:displayname></d:prop>
                  <d:status>HTTP/1.1 200 OK</d:status>
                </d:propstat>
              </d:response>
            </d:group-membership>
            <d:displayname>Alice</d:displayname>
          </d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
    </d:multistatus>"#;

        let ms = parse_multistatus(xml).unwrap();
        assert_eq!(ms.responses.len(), 1);

        let entry = &ms.responses[0];
        assert_eq!(entry.href, "/principals/alice/");

        let locals: Vec<&str> = entry.props.iter().map(|item| &*item.local).collect();
        assert_eq!(locals, ["group-membership", "displayname"]);
        assert_eq!(entry.text(DISPLAYNAME), Some("Alice"));
        assert_eq!(entry.props[0].children[0].local, "response");
    }

    #[test]
    fn parse_multistatus_ignores_unparsable_status_lines() {
        let xml = r#"<d:multistatus xmlns:d="DAV:">
      <d:response>
        <d:href>/dav/a/</d:href>
        <d:status>garbage</d:status>
        <d:propstat>
          <d:prop><d:displayname>A</d:displayname></d:prop>
          <d:status>HTTP/1.1 nonsense</d:status>
        </d:propstat>
      </d:response>
      <d:sync-token>   </d:sync-token>
    </d:multistatus>"#;

        let ms = parse_multistatus(xml).unwrap();
        let entry = &ms.responses[0];
        assert_eq!(entry.status, None);
        assert!(entry.props.is_empty());
        assert!(ms.sync_token.is_none());
    }

    #[test]
    fn parse_multistatus_keeps_refused_properties_as_failures() {
        let xml = r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:carddav">
      <d:response>
        <d:href>/dav/books/contacts/</d:href>
        <d:propstat>
          <d:prop><d:displayname/></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
        <d:propstat>
          <d:prop><c:addressbook-description/><d:getetag/></d:prop>
          <d:status>HTTP/1.1 403 Forbidden</d:status>
        </d:propstat>
      </d:response>
    </d:multistatus>"#;

        let ms = parse_multistatus(xml).unwrap();
        let entry = &ms.responses[0];

        assert_eq!(entry.props.len(), 1);
        assert_eq!(entry.props[0].local, "displayname");

        let failures: Vec<String> = entry
            .failures
            .iter()
            .map(WebdavPropFailure::to_string)
            .collect();
        assert_eq!(failures, ["addressbook-description (403)", "getetag (403)"]);
    }

    #[test]
    fn summarize_body_prefers_the_response_description() {
        let body = r#"<?xml version="1.0"?>
      <d:error xmlns:d="DAV:">
        <c:valid-address-data xmlns:c="urn:ietf:params:xml:ns:carddav"/>
        <d:responsedescription>Missing mandatory UID property</d:responsedescription>
      </d:error>"#;
        assert_eq!(summarize_body(body), "Missing mandatory UID property");
    }

    #[test]
    fn summarize_body_strips_markup_and_caps_the_rest() {
        let html = "<html>\n  <head><title>404 Not Found</title></head>\n  <body><h1>Not Found</h1></body>\n</html>";
        assert_eq!(summarize_body(html), "404 Not Found");

        assert_eq!(
            summarize_body("<p>Denied</p>  <p>twice</p>"),
            "Denied twice"
        );

        assert!(summarize_body("").is_empty());
        assert!(summarize_body("   \n ").is_empty());

        let long = "x".repeat(500);
        let summary = summarize_body(&long);
        assert!(summary.ends_with('…'));
        assert_eq!(summary.chars().count(), 201);
    }

    #[test]
    fn parse_multistatus_reads_the_supported_report_set() {
        let xml = r#"<d:multistatus xmlns:d="DAV:" xmlns:card="urn:ietf:params:xml:ns:carddav">
      <d:response>
        <d:href>/dav/books/contacts/</d:href>
        <d:propstat>
          <d:prop>
            <d:supported-report-set>
              <d:supported-report><d:report><card:addressbook-multiget/></d:report></d:supported-report>
              <d:supported-report><d:report><card:addressbook-query/></d:report></d:supported-report>
              <d:supported-report><d:report><d:sync-collection/></d:report></d:supported-report>
            </d:supported-report-set>
          </d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
      <d:response>
        <d:href>/dav/books/legacy/</d:href>
        <d:propstat>
          <d:prop><d:displayname>Legacy</d:displayname></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
    </d:multistatus>"#;

        let ms = parse_multistatus(xml).unwrap();
        let reports = ms.responses[0].supported_reports();

        assert_eq!(reports.len(), 3);
        assert!(reports.contains("sync-collection"));
        assert!(reports.contains("addressbook-multiget"));
        assert!(reports.contains("addressbook-query"));

        assert!(ms.responses[1].supported_reports().is_empty());
    }

    #[test]
    fn parse_multistatus_fails_on_malformed_xml() {
        let xml = r#"<d:multistatus xmlns:d="DAV:">
      <d:response>
        <d:href>/dav/a/</d:href>
        <d:propstat>
          <d:prop><d:displayname>A</d:displayname></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status>
        </d:propstat>
      </d:response>
      <d:response><d:href>/dav/b/</d:href><broken"#;

        assert_eq!(
            parse_multistatus(xml).unwrap_err(),
            WebdavMultistatusParseError::Incomplete(1)
        );
    }

    #[test]
    fn parse_multistatus_ignores_text_outside_the_root() {
        let ms = parse_multistatus("&amp;<d:multistatus xmlns:d=\"DAV:\"/>").unwrap();
        assert!(ms.responses.is_empty());

        let xml =
            format!("\u{feff}<d:multistatus xmlns:d=\"DAV:\">{ROW}</d:multistatus>\nnotice\n");
        let ms = parse_multistatus(&xml).unwrap();
        assert_eq!(ms.responses.len(), 1);
    }

    #[test]
    fn multistatus_iterates_over_its_responses() {
        let xml = r#"<d:multistatus xmlns:d="DAV:">
      <d:response><d:href>/a/</d:href></d:response>
      <d:response><d:href>/b/</d:href></d:response>
    </d:multistatus>"#;

        let hrefs: Vec<String> = parse_multistatus(xml)
            .unwrap()
            .into_iter()
            .map(|entry| entry.href)
            .collect();
        assert_eq!(hrefs, ["/a/", "/b/"]);
    }

    #[test]
    fn response_entry_helpers_handle_missing_data() {
        let entry = WebdavResponseEntry {
            href: String::new(),
            status: None,
            failures: Vec::new(),
            props: vec![WebdavPropItem {
                local: "unknown-prop".into(),
                text: "   ".into(),
                children: Vec::new(),
            }],
        };

        assert_eq!(entry.id(), "");
        assert!(entry.prop(DISPLAYNAME).is_none());
        let unknown = WebdavProperty {
            ns: DAV,
            local: "unknown-prop",
        };
        assert!(entry.text(unknown).is_none(), "blank text is filtered");
        assert!(!entry.has_resource_type(RESOURCETYPE, CALENDAR));

        trace_unrecognized(&entry, &[DISPLAYNAME]);
    }

    #[test]
    fn a_parsed_property_keeps_its_whole_text_beside_the_trimmed_one() {
        let xml = "<d:multistatus xmlns:d=\"DAV:\" xmlns:c=\"urn:ietf:params:xml:ns:carddav\">
      <d:response><d:href>/dav/books/contacts/a.vcf</d:href><d:propstat><d:prop>
        <c:address-data>BEGIN:VCARD&#13;\nEND:VCARD&#13;\n</c:address-data>
      </d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
    </d:multistatus>";
        let ms = parse_multistatus(xml).unwrap();
        let entry = &ms.responses[0];
        let whole = &entry.prop(ADDRESS_DATA).unwrap().text;
        assert_eq!(whole, "BEGIN:VCARD\r\nEND:VCARD\r\n");
        assert_eq!(entry.text(ADDRESS_DATA), Some("BEGIN:VCARD\r\nEND:VCARD"));
    }

    #[test]
    fn resolve_appends_a_slash_to_slashless_bases() {
        let base = Url::parse("https://dav.example.org/dav").unwrap();
        let url = resolve(&base, "personal");
        assert_eq!(url.as_str(), "https://dav.example.org/dav/personal");
    }

    #[test]
    fn resolve_falls_back_to_the_base_on_unjoinable_paths() {
        let url = resolve(base(), "http://exa mple.org/x");
        assert_eq!(&url, base());
    }

    /// A control character makes a whole document unreadable, escaped or
    /// not: it is replaced, in a text as in an attribute.
    #[test]
    fn a_character_xml_forbids_is_replaced() {
        let text = "a\u{1}\u{b}\u{fffe}\t\r\n<&>\u{1f600}";
        let escaped = "a\u{fffd}\u{fffd}\u{fffd}\t\r\n&lt;&amp;&gt;\u{1f600}";
        assert_eq!(escape_text(text), escaped);
        assert_eq!(escape_attr(text), escaped);
    }

    /// A path that is a URL of its own, as the opaque path of an href like
    /// `x:http://evil.example/`, never takes the request elsewhere.
    #[test]
    fn resolve_never_leaves_the_origin_of_the_base() {
        for path in [
            "http://evil.example/steal/",
            "https://evil.example/steal/",
            "HTTPS:evil.example/steal/",
            "https:\\\\evil.example/steal/",
            "\\\\evil.example\\steal",
            "//evil.example/steal/",
            "ftp://evil.example/",
            "x:http://evil.example/",
        ] {
            let url = resolve(base(), path);
            assert_eq!(url.origin(), base().origin(), "{path}: {url}");
        }
    }

    #[test]
    fn resolve_href_joins_relative_and_rejects_invalid() {
        let absolute = resolve_href(base(), "https://other.example.org/p/").unwrap();
        assert_eq!(absolute.as_str(), "https://other.example.org/p/");

        let relative = resolve_href(base(), "/principals/alice/").unwrap();
        assert_eq!(
            relative.as_str(),
            "https://dav.example.org/principals/alice/"
        );

        assert!(resolve_href(base(), "http://exa mple.org/x").is_none());
        assert!(resolve_href(base(), "x:http://evil.example/").is_none());
    }

    #[cfg(feature = "client")]
    #[test]
    fn an_encoded_id_is_sent_and_returned_as_it_stands() {
        let id = encode_id("50% off/été?.ics");
        assert_eq!(id, "50%25%20off%2F%C3%A9t%C3%A9%3F.ics");

        let request = WebdavRequest::put(base(), None, UA, &format!("/dav/{id}"));
        assert_eq!(request.body(Vec::new()).url.path(), format!("/dav/{id}"));
    }

    #[test]
    fn a_collection_under_the_home_set_keeps_its_last_segment() {
        assert_eq!(collection_id("/dav/cal/", "/dav/cal/work/"), "work");
        assert_eq!(
            collection_id("/dav/cal", "https://dav.example.org/dav/cal/work"),
            "work"
        );
        // NOTE: the two sides may encode differently.
        assert_eq!(collection_id("/u/a%40b/", "/u/a@b/events/"), "events");
        assert_eq!(collection_id("/u/a@b/", "/u/a%40b/events/"), "events");
        // NOTE: a relative href names no parent, as before.
        assert_eq!(collection_id("/dav/cal/", "work/"), "work");
    }

    #[test]
    fn a_collection_elsewhere_is_named_by_its_path() {
        assert_eq!(
            collection_id("/caldav/v2/alice/", "/caldav/v2/team%40g/events/?x=1#f"),
            "/caldav/v2/team%40g/events"
        );
        assert_eq!(
            collection_id("/dav/cal/", "/dav/cal/sub/work/"),
            "/dav/cal/sub/work"
        );
        // NOTE: a malformed escape is compared as it stands.
        assert_eq!(collection_id("/u/%zz/", "/u/%zz/events/"), "events");
        assert_eq!(collection_id("/u/%4/", "/u/%41/events/"), "/u/%41/events");
        // NOTE: a root href (or a URL without a path) is no collection: empty.
        assert_eq!(collection_id("/dav/cal/", "https://dav.example.org"), "");
        assert_eq!(collection_id("/dav/cal/", "/"), "");
    }

    #[test]
    fn a_listed_segment_is_decoded_when_its_encoding_gives_it_back() {
        let listed = [
            ("work", "work"),
            ("a@b", "a@b"),
            ("My%20Book", "My Book"),
            ("%C3%A9t%C3%A9", "été"),
            ("50%25off", "50%off"),
            ("a%3Fb%23c", "a?b#c"),
            ("a%5Cb", "a\\b"),
            // NOTE: kept as served: a decoded slash, an escape left in the
            // decoding, escapes the encoder would not write (a pchar, lowercase
            // hex), bytes that are no UTF-8, an id the checks refuse.
            ("a%2Fb", "a%2Fb"),
            ("a%2541", "a%2541"),
            ("a%40b", "a%40b"),
            ("card%2D1", "card%2D1"),
            ("caf%c3%a9", "caf%c3%a9"),
            ("%FF", "%FF"),
            ("%2E%2E", "%2E%2E"),
            ("a%5C..", "a%5C.."),
        ];

        for (segment, id) in listed {
            let href = format!("/dav/cal/{segment}/");
            assert_eq!(collection_id("/dav/cal/", &href), id, "{segment:?}");

            let location = format!("https://dav.example.org/dav/cal/work/{segment}?x");
            assert_eq!(
                id_from_location(&location).as_deref(),
                Some(id),
                "{segment:?}"
            );

            // NOTE: the id addresses the very segment it was read from.
            assert_eq!(collection_path("/dav/cal/", id), href, "{segment:?}");
        }

        // NOTE: the path of a collection elsewhere stays as served.
        assert_eq!(
            collection_id("/dav/cal/", "/other/My%20Book/"),
            "/other/My%20Book"
        );
    }

    #[test]
    fn a_collection_path_takes_an_id_starting_with_a_slash_as_is() {
        assert_eq!(collection_path("/dav/cal/", "work"), "/dav/cal/work/");
        assert_eq!(collection_path("/dav/cal", "/work/"), "/work/");
        assert_eq!(
            collection_path("/dav/cal/", "/caldav/v2/x/events"),
            "/caldav/v2/x/events/"
        );
    }

    #[test]
    fn a_collection_id_climbing_out_of_the_home_set_is_refused() {
        let climbing = [
            "", "/", "//", ".", "..", "./x", "x/.", "a/../..", "a//b", "//x", "/..", "/a/../b",
            "%2e", "%2e%2E", "%2E.", ".%2e", "a\\..", "a%2F..", "a%5C..",
        ];

        for id in climbing {
            assert_eq!(
                check_collection_id(id),
                Err(WebdavIdError(id.to_string())),
                "{id:?}"
            );
        }

        let err = check_collection_id("..").unwrap_err();
        assert_eq!(
            err.to_string(),
            r#"WebDAV id ".." is empty or holds an empty, . or .. segment"#
        );
    }

    #[test]
    fn a_clean_collection_id_keeps_its_path() {
        let clean = [
            ("work", "/dav/cal/work/"),
            ("work/", "/dav/cal/work/"),
            ("a..b", "/dav/cal/a..b/"),
            ("...", "/dav/cal/.../"),
            ("/caldav/v2/team%40g/events", "/caldav/v2/team%40g/events/"),
            ("/caldav/v2/x/events/", "/caldav/v2/x/events/"),
        ];

        for (id, path) in clean {
            assert_eq!(check_collection_id(id), Ok(()), "{id:?}");
            assert_eq!(collection_path("/dav/cal/", id), path);
        }
    }

    #[test]
    fn a_relative_collection_id_is_percent_encoded() {
        let encoded = [
            ("My Book", "/dav/cal/My%20Book/"),
            ("My%20Book", "/dav/cal/My%20Book/"),
            ("été", "/dav/cal/%C3%A9t%C3%A9/"),
            ("a?b#c", "/dav/cal/a%3Fb%23c/"),
            ("a\\b", "/dav/cal/a%5Cb/"),
            ("a[b]|c^d", "/dav/cal/a%5Bb%5D%7Cc%5Ed/"),
            ("50%off", "/dav/cal/50%25off/"),
            ("%4", "/dav/cal/%254/"),
            ("a%2fb", "/dav/cal/a%2fb/"),
            ("sub/My Book/", "/dav/cal/sub/My%20Book/"),
            ("a-._~!$&'()*+,;=:@b", "/dav/cal/a-._~!$&'()*+,;=:@b/"),
            // NOTE: an id starting with a slash is the server's path, as given.
            ("/caldav/v2/x y/events", "/caldav/v2/x y/events/"),
        ];

        for (id, path) in encoded {
            assert_eq!(collection_path("/dav/cal/", id), path, "{id:?}");
        }
    }

    #[test]
    fn an_encoded_id_is_judged_as_the_id_it_came_from() {
        let ids = [
            "", ".", "..", "a/../..", "a//b", "%2e%2E", "a\\..", "a%2F..", "a%5C..", "x/",
            "My Book", "a\\b", "50%off", "%4", "%%2e", "a..b", "été",
        ];

        // NOTE: the encoding keeps every escape and adds only ones decoding
        // back to the byte they replace, so the checks judge the path sent.
        for id in ids {
            let path = collection_path("/c/", id);
            let sent = path.strip_prefix("/c/").unwrap();
            let judged = check_collection_id(sent).is_ok();
            assert_eq!(
                check_collection_id(id).is_ok(),
                judged,
                "{id:?} as {sent:?}"
            );

            let path = item_join_path("/c", id);
            let sent = path.strip_prefix("/c/").unwrap();
            let judged = check_resource_id(sent).is_ok();
            assert_eq!(check_resource_id(id).is_ok(), judged, "{id:?} as {sent:?}");
        }
    }

    #[test]
    fn a_resource_id_climbing_out_of_its_collection_is_refused() {
        let climbing = [
            "",
            "/",
            ".",
            "..",
            "../x.ics",
            "a/../../x.ics",
            "x.ics/",
            "a//x.ics",
            "%2E%2E",
            "x\\..\\..",
        ];

        for id in climbing {
            assert_eq!(
                check_resource_id(id),
                Err(WebdavIdError(id.to_string())),
                "{id:?}"
            );
        }

        for id in [
            "event-1.ics",
            "/event-1.ics",
            "a%40b.vcf",
            "sub/x.ics",
            "..ics",
        ] {
            assert_eq!(check_resource_id(id), Ok(()), "{id:?}");
        }
    }
}
