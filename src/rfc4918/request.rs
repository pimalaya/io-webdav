//! # Request builder
//!
//! WebDAV request builder.
//!
//! Wraps [`io_http::rfc9110::request::HttpRequest`] with the WebDAV method
//! shortcuts (`PROPFIND`, `PROPPATCH`, `MKCOL`, `REPORT`, `COPY`, `MOVE`,
//! `OPTIONS`) plus the `Depth`, `Destination`, `Overwrite`, `If-Match`,
//! `If-None-Match` and content-type headers every coroutine touches.
//!
//! Paths are composed by [`crate::rfc4918::resolve`].

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use io_http::rfc9110::request::HttpRequest;
use secrecy::{ExposeSecret, SecretString};
use url::Url;

use crate::rfc4918::resolve;

/// Fluent builder for a WebDAV HTTP request.
#[derive(Clone, Debug)]
pub struct WebdavRequest {
    inner: HttpRequest,
}

impl WebdavRequest {
    /// Builds a request targeting `path`, relative to `base_url`, with the
    /// given HTTP method.
    ///
    /// Sets `Host` from `base_url`, `User-Agent` from `user_agent` and, when
    /// given, `Authorization` to `http_auth`, the whole header value (`Basic
    /// ...` or `Bearer ...`).
    pub fn new(
        base_url: &Url,
        http_auth: Option<&SecretString>,
        user_agent: &str,
        method: &str,
        path: &str,
    ) -> Self {
        let url = resolve(base_url, path);

        let host = match (url.host_str(), url.port()) {
            (Some(host), Some(port)) => format!("{host}:{port}"),
            (Some(host), None) => host.to_string(),
            (None, _) => String::new(),
        };

        let mut inner = HttpRequest::get(url).header("User-Agent", user_agent);

        if !host.is_empty() {
            inner = inner.header("Host", host);
        }

        if let Some(auth) = http_auth {
            inner = inner.header("Authorization", auth.expose_secret());
        }

        inner.method = method.to_string();

        Self { inner }
    }

    /// Builds a `GET` request.
    pub fn get(
        base_url: &Url,
        http_auth: Option<&SecretString>,
        user_agent: &str,
        path: &str,
    ) -> Self {
        Self::new(base_url, http_auth, user_agent, "GET", path)
    }

    /// Builds a `DELETE` request.
    pub fn delete(
        base_url: &Url,
        http_auth: Option<&SecretString>,
        user_agent: &str,
        path: &str,
    ) -> Self {
        Self::new(base_url, http_auth, user_agent, "DELETE", path)
    }

    /// Builds a `PUT` request.
    pub fn put(
        base_url: &Url,
        http_auth: Option<&SecretString>,
        user_agent: &str,
        path: &str,
    ) -> Self {
        Self::new(base_url, http_auth, user_agent, "PUT", path)
    }

    /// Builds an `OPTIONS` request.
    pub fn options(
        base_url: &Url,
        http_auth: Option<&SecretString>,
        user_agent: &str,
        path: &str,
    ) -> Self {
        Self::new(base_url, http_auth, user_agent, "OPTIONS", path)
    }

    /// Builds a `MKCOL` request (RFC 4918 §9.3).
    pub fn mkcol(
        base_url: &Url,
        http_auth: Option<&SecretString>,
        user_agent: &str,
        path: &str,
    ) -> Self {
        Self::new(base_url, http_auth, user_agent, "MKCOL", path)
    }

    /// Builds a `PROPFIND` request (RFC 4918 §9.1).
    pub fn propfind(
        base_url: &Url,
        http_auth: Option<&SecretString>,
        user_agent: &str,
        path: &str,
    ) -> Self {
        Self::new(base_url, http_auth, user_agent, "PROPFIND", path)
    }

    /// Builds a `PROPPATCH` request (RFC 4918 §9.2).
    pub fn proppatch(
        base_url: &Url,
        http_auth: Option<&SecretString>,
        user_agent: &str,
        path: &str,
    ) -> Self {
        Self::new(base_url, http_auth, user_agent, "PROPPATCH", path)
    }

    /// Builds a `REPORT` request (RFC 3253 §3.6).
    pub fn report(
        base_url: &Url,
        http_auth: Option<&SecretString>,
        user_agent: &str,
        path: &str,
    ) -> Self {
        Self::new(base_url, http_auth, user_agent, "REPORT", path)
    }

    /// Builds a `COPY` request (RFC 4918 §9.8).
    pub fn copy(
        base_url: &Url,
        http_auth: Option<&SecretString>,
        user_agent: &str,
        path: &str,
    ) -> Self {
        Self::new(base_url, http_auth, user_agent, "COPY", path)
    }

    /// Builds a `MOVE` request (RFC 4918 §9.9).
    pub fn r#move(
        base_url: &Url,
        http_auth: Option<&SecretString>,
        user_agent: &str,
        path: &str,
    ) -> Self {
        Self::new(base_url, http_auth, user_agent, "MOVE", path)
    }

    /// Sets the `Depth` header (RFC 4918 §10.2).
    pub fn depth(mut self, depth: u8) -> Self {
        self.inner = self.inner.header("Depth", depth);
        self
    }

    /// Sets the `Destination` header (RFC 4918 §10.3).
    pub fn destination(mut self, destination: &str) -> Self {
        self.inner = self.inner.header("Destination", destination);
        self
    }

    /// Sets the `Overwrite` header (RFC 4918 §10.6) to `T` or `F`.
    pub fn overwrite(mut self, overwrite: bool) -> Self {
        let value = if overwrite { "T" } else { "F" };
        self.inner = self.inner.header("Overwrite", value);
        self
    }

    /// Sets the `If-Match` header (RFC 9110 §13.1.1) to the given ETag.
    pub fn if_match(mut self, etag: &str) -> Self {
        self.inner = self.inner.header("If-Match", entity_tag(etag));
        self
    }

    /// Sets the `If-None-Match` header (RFC 9110 §13.1.2) to the given ETag.
    pub fn if_none_match(mut self, etag: &str) -> Self {
        self.inner = self.inner.header("If-None-Match", entity_tag(etag));
        self
    }

    /// Sets the `Content-Type` header.
    pub fn content_type(mut self, value: &str) -> Self {
        self.inner = self.inner.header("Content-Type", value);
        self
    }

    /// Shortcut for `content_type("text/xml; charset=utf-8")`.
    pub fn content_type_xml(self) -> Self {
        self.content_type("text/xml; charset=utf-8")
    }

    /// Shortcut for `content_type("text/calendar; charset=utf-8")`.
    pub fn content_type_ical(self) -> Self {
        self.content_type("text/calendar; charset=utf-8")
    }

    /// Shortcut for `content_type("text/vcard; charset=utf-8")`.
    pub fn content_type_vcard(self) -> Self {
        self.content_type("text/vcard; charset=utf-8")
    }

    /// Finalizes the request with the given body and returns the underlying
    /// [`HttpRequest`], ready for [`crate::rfc4918::send`].
    ///
    /// The body is never logged, at any level. A response body is: the
    /// multistatus a `PROPFIND`, a `PROPPATCH` or a `REPORT` answers is traced
    /// whole, the calendar and address data a `REPORT` returns included.
    pub fn body(mut self, body: Vec<u8>) -> HttpRequest {
        self.inner = self.inner.body(body);
        self.inner
    }
}

/// Formats an ETag as a conditional-header entity-tag (RFC 9110 §8.8.3):
/// a bare strong tag gets double quotes, while `*`, a weak tag (`W/"..."`)
/// and an already-quoted value pass through unchanged.
fn entity_tag(etag: &str) -> String {
    let tag = etag.strip_prefix("W/").unwrap_or(etag);
    let quoted = tag.len() > 1 && tag.starts_with('"') && tag.ends_with('"');

    if etag == "*" || quoted {
        etag.to_string()
    } else {
        format!("\"{etag}\"")
    }
}

#[cfg(test)]
mod tests {
    use io_http::rfc7617::basic::HttpAuthBasic;
    use secrecy::SecretString;
    use url::Url;

    use crate::rfc4918::request::*;

    const UA: &str = "io-webdav/test";

    fn base() -> Url {
        Url::parse("https://dav.example.org/dav/").unwrap()
    }

    fn basic_auth(username: &str, password: &str) -> SecretString {
        let password = SecretString::from(password);
        let basic = HttpAuthBasic::new(username, password).expect("no colon in username");
        SecretString::from(basic.to_authorization())
    }

    #[test]
    fn empty_path_returns_base() {
        let req = WebdavRequest::propfind(&base(), None, "io-webdav/test", "");
        let request = req.body(Vec::new());
        assert_eq!(request.url.as_str(), "https://dav.example.org/dav/");
    }

    #[test]
    fn absolute_path_replaces() {
        let req = WebdavRequest::propfind(&base(), None, "io-webdav/test", "/principals/");
        let request = req.body(Vec::new());
        assert_eq!(request.url.as_str(), "https://dav.example.org/principals/");
    }

    #[test]
    fn relative_path_appends() {
        let req = WebdavRequest::propfind(&base(), None, "io-webdav/test", "personal");
        let request = req.body(Vec::new());
        assert_eq!(request.url.as_str(), "https://dav.example.org/dav/personal");
    }

    #[test]
    fn auth_basic_emits_header() {
        let auth = SecretString::from("Basic YWxpY2U6c2VjcmV0");
        let req = WebdavRequest::get(&base(), Some(&auth), "io-webdav/test", "");
        let request = req.body(Vec::new());
        let auth = request
            .headers
            .iter()
            .find(|(name, _)| name == "Authorization");
        assert_eq!(
            auth.map(|(_, value)| value.as_str()),
            Some("Basic YWxpY2U6c2VjcmV0")
        );
    }

    #[test]
    fn none_emits_nothing() {
        let req = WebdavRequest::get(&base(), None, "io-webdav/test", "");
        let request = req.body(Vec::new());
        let auth = request
            .headers
            .iter()
            .find(|(name, _)| name == "Authorization");
        assert!(auth.is_none(), "{:?}", request.headers);
    }

    #[test]
    fn request_carries_host_port_auth_and_conditional_headers() {
        let base = Url::parse("https://dav.example.org:8443/dav/").unwrap();
        let auth = basic_auth("alice", "secret");
        let request = WebdavRequest::put(&base, Some(&auth), UA, "file.ics")
            .content_type_ical()
            .if_match("etag-1")
            .if_none_match("*")
            .body(b"BEGIN:VCALENDAR".to_vec());

        let headers = &request.headers;
        let header = |name: &str| {
            headers
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str())
        };

        assert_eq!(request.method, "PUT");
        assert_eq!(header("Host"), Some("dav.example.org:8443"));
        assert_eq!(header("User-Agent"), Some(UA));
        assert_eq!(header("Content-Type"), Some("text/calendar; charset=utf-8"));
        assert_eq!(header("If-Match"), Some("\"etag-1\""));
        assert_eq!(header("If-None-Match"), Some("*"));
        assert!(header("Authorization").unwrap().starts_with("Basic "));
        assert_eq!(request.body, b"BEGIN:VCALENDAR");
    }

    #[test]
    fn request_passes_quoted_and_weak_etags_through() {
        let request = WebdavRequest::delete(&base(), None, UA, "x")
            .if_match("\"already-quoted\"")
            .body(Vec::new());
        assert!(
            request
                .headers
                .iter()
                .any(|(n, v)| n == "If-Match" && v == "\"already-quoted\"")
        );

        let request = WebdavRequest::delete(&base(), None, UA, "x")
            .if_match("W/\"weak\"")
            .body(Vec::new());
        assert!(
            request
                .headers
                .iter()
                .any(|(n, v)| n == "If-Match" && v == "W/\"weak\"")
        );
    }

    #[test]
    fn request_against_a_hostless_url_omits_the_host_header() {
        let base = Url::parse("urn:example:dav").unwrap();
        let request = WebdavRequest::options(&base, None, UA, "").body(Vec::new());
        assert!(request.headers.iter().all(|(n, _)| n != "Host"));
    }

    #[test]
    fn content_type_shortcuts_set_the_expected_values() {
        let request = WebdavRequest::put(&base(), None, UA, "x.vcf")
            .content_type_vcard()
            .body(Vec::new());
        assert!(
            request
                .headers
                .iter()
                .any(|(n, v)| n == "Content-Type" && v == "text/vcard; charset=utf-8")
        );
    }
}
