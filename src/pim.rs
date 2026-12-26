//! # PIM
//!
//! WebDAV as a backend of io-pim's contract, on the [`WebdavSession`] its
//! caller lends: [`carddav`] serves the contact capabilities, [`caldav`]
//! the calendar ones.
//!
//! This module holds what a binding is configured with, whatever its
//! service: where its collections are ([`WebdavPimRoot`]) and how its
//! requests authenticate ([`WebdavPimAuth`]). It also holds what bindings
//! share: the opening of the session, the probe of the well-known URI, the
//! codes of the failures and the cut of a page.

pub mod caldav;
pub mod carddav;
#[cfg(test)]
mod hand;
mod sync;

use core::error::Error;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use io_free::{buffer::Handle, io::Io};
use io_http::{
    coroutine::HttpSendParams,
    rfc6750::bearer::HttpAuthBearer,
    rfc7617::basic::HttpAuthBasic,
    rfc8615::well_known::{http_well_known, http_well_known_request},
};
use io_net::NetIo;
use io_pim::{
    collection::{PimItem, PimItems},
    error::{PimError, PimErrorCode, Result},
    session::PimSession,
};
use io_random::{RandomAsk, RandomIo};
use secrecy::{ExposeSecret, SecretString};
use url::{ParseError, Url};

use crate::{
    client::{WebdavSession, error::WebdavClientError},
    rfc4918::{
        follow_redirects::WebdavFollowRedirectsError, send::WebdavSendError,
        typed::WebdavUnreadableEntry,
    },
    rfc6578::sync_collection::WebdavSyncCollectionError,
};

/// Where the collections of an account are.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WebdavPimRoot {
    /// The server, from which the home set is discovered when the session
    /// opens: an `http` or `https` URL, or a host with or without a port,
    /// read as `https`. Of a bare `https` origin, the well-known URI (RFC
    /// 6764) is probed first.
    Server(String),
    /// The context root itself, from which the home set is discovered when
    /// the session opens, no well-known URI probed.
    Base(Url),
    /// The home set itself, no request sent when the session opens.
    Home(Url),
}

/// The `Authorization` header of every request, built from the secret
/// given in clear when the session opens.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WebdavPimAuth {
    /// No header, whatever the secret.
    None,
    /// HTTP Basic credentials (RFC 7617), the secret as the password.
    Basic {
        /// The user name.
        username: String,
    },
    /// The secret as an OAuth 2.0 bearer token (RFC 6750).
    Bearer,
    /// The secret as the whole value of the header, its scheme included.
    Header,
}

impl WebdavPimAuth {
    /// The header value of `secret`, empty when none is given.
    fn header(&self, secret: Option<SecretString>) -> Result<Option<SecretString>> {
        let secret = secret.unwrap_or_else(|| SecretString::from(""));

        let header = match self {
            Self::None => return Ok(None),
            Self::Basic { username } => HttpAuthBasic::new(username.as_str(), secret)
                .map_err(|err| PimError::caused(PimErrorCode::Backend, &err))?
                .to_authorization(),
            Self::Bearer => HttpAuthBearer::new(secret.expose_secret()).to_authorization(),
            Self::Header => return Ok(Some(secret)),
        };

        Ok(Some(header.into()))
    }
}

impl PimSession for WebdavSession {
    /// The connections of the HTTP layer.
    fn handles(&self) -> Vec<Handle> {
        self.layer.handles()
    }
}

/// What tells a service on WebDAV from another: its names, and how its
/// servers refuse the contents of an item.
pub(crate) struct WebdavPimService {
    /// The name of the service, as a user reads it.
    pub name: &'static str,
    /// Its well-known URI suffix (RFC 6764 section 5).
    pub well_known: &'static str,
    /// The noun of an item in the texts.
    pub item: &'static str,
    /// The code of an item listed without its data.
    pub unreadable: PimErrorCode,
    /// The code of contents the server refuses.
    pub invalid: PimErrorCode,
    /// What a 400 or a 403 refusing the contents names in its body, in
    /// lower case: the preconditions on them, and their format.
    pub refusals: &'static [&'static str],
}

impl WebdavPimService {
    /// The session of `root`, every request carrying the header
    /// `http_auth`; nothing sent, and no home set known.
    pub(crate) fn session(
        &self,
        root: &WebdavPimRoot,
        http_auth: Option<SecretString>,
    ) -> Result<WebdavSession> {
        let base_url = match root {
            WebdavPimRoot::Server(server) => self.server_parse(server)?,
            WebdavPimRoot::Base(root) | WebdavPimRoot::Home(root) => root.clone(),
        };

        Ok(WebdavSession::new(base_url, http_auth))
    }

    /// The URL of `server`: as written when it names a scheme, `http` or
    /// `https`, else read as `https`. A `host:port` naming no scheme would
    /// otherwise parse as one.
    fn server_parse(&self, server: &str) -> Result<Url> {
        if !server.contains("://") {
            return url_parse(&format!("https://{server}"));
        }

        let url = url_parse(server)?;

        if !matches!(url.scheme(), "http" | "https") {
            let name = self.name;
            let text =
                format!("Cannot read {name} server `{server}`: its scheme is not http nor https");
            return Err(PimError::new(PimErrorCode::Backend, text));
        }

        Ok(url)
    }

    /// Probes the well-known URI of a session on a bare `https` origin,
    /// with no credential, and moves its base URL to the target of the
    /// redirect answered, over `https` alone. A failed probe leaves the
    /// session as it is.
    ///
    /// The credential follows the base URL, so `warn` is told of a move to
    /// another origin, and of a target ignored for its scheme.
    pub(crate) async fn probe<V: NetIo>(
        &self,
        io: Io<V>,
        session: &mut WebdavSession,
        warn: fn(&str),
    ) {
        let server = session.base_url.clone();
        if !matches!(server.path(), "" | "/") || server.scheme() != "https" {
            return;
        }

        let Ok(request) = http_well_known_request(server.as_str(), self.well_known) else {
            return;
        };

        let probe = session.run(io, async |http, _, _, _| {
            http_well_known(http, HttpSendParams::new(request)).await
        });

        let redirect = probe.await.ok().and_then(|output| output.redirect_url);

        if let Some(root) = self.probed_root(&server, redirect, warn) {
            session.base_url = root;
        }
    }

    /// The base URL a probe of `server` redirected to `redirect` gives.
    fn probed_root(&self, server: &Url, redirect: Option<Url>, warn: fn(&str)) -> Option<Url> {
        let root = redirect?;
        let service = self.well_known;

        if root.scheme() != "https" {
            warn(&format!(
                "ignore the .well-known/{service} redirect to {root}: it is not https"
            ));
            return None;
        }

        let (from, to) = (server.origin(), root.origin());

        if from != to {
            let (from, to) = (from.ascii_serialization(), to.ascii_serialization());
            warn(&format!(
                "the .well-known/{service} probe moved the DAV root from {from} to {to}, which now receives the credential"
            ));
        }

        Some(root)
    }

    /// `err` under its code.
    pub(crate) fn failed(&self, err: WebdavClientError) -> PimError {
        PimError::originated(self.error_code(&err), err)
    }

    /// The code of `err`: a duplicate `UID`, else what its refusal names,
    /// else `backend`.
    pub(crate) fn error_code(&self, err: &WebdavClientError) -> PimErrorCode {
        if err.is_duplicate_uid() {
            return PimErrorCode::ItemDuplicate;
        }

        let code = refused(err).and_then(|(status, body)| self.code(status, body));
        code.unwrap_or(PimErrorCode::Backend)
    }

    /// The code of a refusal of `status` answered with `body`, none when
    /// it names nothing of the contract.
    ///
    /// A 403 naming a precondition is one the request failed, no matter of
    /// rights. A body naming the quota wins over any status, a 401 included.
    fn code(&self, status: u16, body: &str) -> Option<PimErrorCode> {
        match status {
            _ if body.contains("quota-not-exceeded") => Some(PimErrorCode::QuotaExceeded),
            401 => Some(PimErrorCode::Secret),
            507 => Some(PimErrorCode::QuotaExceeded),
            429 => Some(PimErrorCode::RateLimited),
            403 if body.contains("need-privileges") => Some(PimErrorCode::PermissionDenied),
            _ if self.refuses_contents(status, body) => Some(self.invalid),
            403 if !names_precondition(body) => Some(PimErrorCode::PermissionDenied),
            412 => Some(PimErrorCode::PreconditionFailed),
            _ => None,
        }
    }

    /// Whether a refusal of `status` answered with `body` is one of the
    /// contents written: a 400 or a 403 naming them.
    fn refuses_contents(&self, status: u16, body: &str) -> bool {
        let body = body.to_ascii_lowercase();
        matches!(status, 400 | 403) && self.refusals.iter().any(|name| body.contains(name))
    }

    /// Whether `err` refuses the contents written, whatever its code: a
    /// body may name the quota too.
    pub(crate) fn is_invalid(&self, err: &WebdavClientError) -> bool {
        refused(err).is_some_and(|(status, body)| self.refuses_contents(status, body))
    }

    /// `err` under a text saying that the account sends no credential,
    /// when the server asks one (401) and `auth` gives none, its code
    /// kept; `err` as it is otherwise.
    pub(crate) fn explained(&self, auth: &WebdavPimAuth, err: PimError) -> PimError {
        let origin = err.origin.as_ref();
        let origin = origin.and_then(|origin| origin.downcast_ref::<WebdavClientError>());
        let asked = matches!(origin.and_then(refused), Some((401, _)));

        if !asked || *auth != WebdavPimAuth::None {
            return err;
        }

        let name = self.name;
        let text = format!(
            "{name} server answered 401: it asks for credentials, and the account configures no `auth`"
        );
        let code = err.code;
        err.wrap(code, text)
    }

    /// The page of `listed` past `skip`, `take` items at most, every one
    /// without it.
    ///
    /// The collection being read whole before the page is cut, the items
    /// the server gave no data for hold no place: their errors come with
    /// the first page, then the one of a listing the server truncated.
    pub(crate) fn page(
        &self,
        listed: WebdavPimListed,
        skip: usize,
        take: Option<usize>,
    ) -> PimItems {
        let WebdavPimListed {
            items,
            unreadable,
            truncated,
        } = listed;

        let end = take.map(|take| skip.saturating_add(take));
        let more = end.is_some_and(|end| items.len() > end);
        let items = items.into_iter().skip(skip);
        let items = items.take(take.unwrap_or(usize::MAX)).collect();
        let mut errors = Vec::new();

        if skip == 0 {
            errors.extend(unreadable.into_iter().map(|entry| self.unreadable(entry)));
        }

        if skip == 0 && truncated {
            errors.push(self.truncated());
        }

        PimItems {
            items,
            more,
            errors,
            ..Default::default()
        }
    }

    /// The error of a listing the server truncated, naming no item.
    fn truncated(&self) -> (Option<String>, PimError) {
        let item = self.item;
        let text = format!("The server truncated the listing: more {item}s exist than it returned");
        (None, PimError::new(PimErrorCode::Backend, text))
    }

    /// The error of an item listed without its data, coded by the first of
    /// its statuses naming a code but a 401, the credential having listed
    /// it, each refused property a source.
    pub(crate) fn unreadable(&self, entry: WebdavUnreadableEntry) -> (Option<String>, PimError) {
        let failures = entry.failures.iter();
        let mut statuses = entry
            .status
            .into_iter()
            .chain(failures.clone().map(|failure| failure.status));
        let code = statuses.find_map(|status| match status {
            401 => None,
            status => self.code(status, ""),
        });

        let item = self.item;
        let text = match entry.status {
            Some(status) => format!("The server refused the {item} with status {status}"),
            None if !entry.failures.is_empty() => format!("The server refused the {item} data"),
            None => format!("The server sent the {item} without its data"),
        };

        let mut err = PimError::new(code.unwrap_or(self.unreadable), text);
        err.sources = failures.map(ToString::to_string).collect();
        (Some(entry.id), err)
    }
}

/// The item `id` of `collection`, holding its bytes.
fn item(collection: &str, id: String, etag: Option<String>, contents: Vec<u8>) -> PimItem {
    PimItem {
        id,
        collection: collection.to_string(),
        etag,
        contents: Some(contents),
        summary: None,
    }
}

/// What a listing of a whole collection read.
pub(crate) struct WebdavPimListed {
    /// The items read, in the order of the listing.
    pub items: Vec<PimItem>,
    /// The items the server gave no data for.
    pub unreadable: Vec<WebdavUnreadableEntry>,
    /// Whether the server left items out.
    pub truncated: bool,
}

/// `input` as a URL, a host that is not ASCII refused with the way out:
/// its Punycode form, url linking no Unicode IDNA back end.
fn url_parse(input: &str) -> Result<Url> {
    Url::parse(input).map_err(|err| match err {
        ParseError::IdnaError => {
            let host = host_of(input);
            let text =
                format!("Host `{host}` is not ASCII: write it in its Punycode form (xn--...)");
            PimError::new(PimErrorCode::Backend, text)
        }
        err => PimError::caused(PimErrorCode::Backend, &err),
    })
}

/// The host `input` names, as written: what follows the scheme, short of
/// the path, the user info and the port.
fn host_of(input: &str) -> &str {
    let rest = input.split_once("://").map_or(input, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);

    match host.rsplit_once(':') {
        Some((name, port)) if port.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => host,
    }
}

/// The status and body of an answer that refused a request.
pub(crate) fn refused(err: &WebdavClientError) -> Option<(u16, &str)> {
    match err {
        WebdavClientError::Send(WebdavSendError::HttpStatus { status, body })
        | WebdavClientError::WebdavSyncCollection(WebdavSyncCollectionError::Send(
            WebdavSendError::HttpStatus { status, body },
        ))
        | WebdavClientError::WebdavFollowRedirects(WebdavFollowRedirectsError::HttpStatus {
            status,
            body,
        }) => Some((*status, body)),
        _ => None,
    }
}

/// Whether a request found nothing at its path: 404, or 410 for a resource
/// gone.
pub(crate) fn is_missing(err: &WebdavClientError) -> bool {
    matches!(
        err,
        WebdavClientError::Send(WebdavSendError::HttpStatus {
            status: 404 | 410,
            ..
        })
    )
}

/// Whether the body of a refusal is a `DAV:error` element, which names the
/// precondition the request failed (RFC 4918 section 16).
pub(crate) fn names_precondition(body: &str) -> bool {
    body.contains(":error") || body.contains("<error")
}

/// Whether the `PUT` creating an item found no collection to create it in:
/// 404 or 410, or 409 naming no precondition, the missing parent of RFC
/// 4918 section 9.7.1.
pub(crate) fn lacks_collection(err: &WebdavClientError) -> bool {
    match refused(err) {
        Some((409, body)) => !names_precondition(body),
        _ => is_missing(err),
    }
}

/// Whether a refused creation of a collection asks a listing to tell a
/// duplicate: a 405, what RFC 4918 section 9.3.1 answers a `MKCOL` on a
/// path already mapped, or the 403 some servers answer in its place and
/// others to any creation.
pub(crate) fn asks_listing(err: &WebdavClientError) -> bool {
    matches!(refused(err), Some((403 | 405, _)))
}

/// A random UUID of version 4 (RFC 9562 section 5.4), hyphenated, in lower
/// case.
pub(crate) async fn uuid_v4<V: RandomIo>(io: Io<V>) -> Result<String> {
    let mut bytes = io.random_bytes(16).await.map_err(|err| {
        let cause = err
            .source()
            .map_or_else(|| err.to_string(), |e| e.to_string());
        let text = format!("Gather randomness error: {cause}");
        PimError::new(PimErrorCode::Backend, text)
    })?;

    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;

    let mut uuid = String::with_capacity(36);
    for (i, byte) in bytes.iter().enumerate() {
        if matches!(i, 4 | 6 | 8 | 10) {
            uuid.push('-');
        }
        uuid.push_str(&format!("{byte:02x}"));
    }

    Ok(uuid)
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use crate::{pim::hand::*, pim::*, rfc4918::WebdavPropFailure};

    /// A service of its own names, so that no text or code is one's.
    const SERVICE: WebdavPimService = WebdavPimService {
        name: "XDAV",
        well_known: "xdav",
        item: "thing",
        unreadable: PimErrorCode::EventUnreadable,
        invalid: PimErrorCode::EventInvalid,
        refusals: &["valid-thing-data"],
    };

    fn url(input: &str) -> Url {
        Url::parse(input).unwrap()
    }

    /// A refusal as the send coroutine builds it.
    fn refusal(status: u16, body: &str) -> WebdavClientError {
        let body = body.to_string();
        WebdavClientError::Send(WebdavSendError::HttpStatus { status, body })
    }

    fn listed(count: usize) -> WebdavPimListed {
        let item = |i: usize| PimItem {
            id: i.to_string(),
            ..Default::default()
        };
        WebdavPimListed {
            items: (0..count).map(item).collect(),
            unreadable: vec![WebdavUnreadableEntry {
                id: "bad".into(),
                ..Default::default()
            }],
            truncated: true,
        }
    }

    #[test]
    fn a_server_naming_no_scheme_reads_as_https() {
        let servers = [
            ("dav.example.org", "https://dav.example.org/"),
            ("dav.example.org:8443", "https://dav.example.org:8443/"),
            ("http://127.0.0.1:8080/dav/", "http://127.0.0.1:8080/dav/"),
        ];

        for (server, read) in servers {
            assert_eq!(SERVICE.server_parse(server).unwrap().as_str(), read);
        }
    }

    #[test]
    fn a_server_that_does_not_read_says_why() {
        let servers = [
            ("https://dav.example.org:99999", "invalid port number"),
            (
                "ftp://dav.example.org",
                "Cannot read XDAV server `ftp://dav.example.org`: its scheme is not http nor https",
            ),
            (
                "https://alice@xn--a.example.org:8443/dav/",
                "Host `xn--a.example.org` is not ASCII: write it in its Punycode form (xn--...)",
            ),
        ];

        for (server, text) in servers {
            assert_eq!(SERVICE.server_parse(server).unwrap_err().text, text);
        }
    }

    #[test]
    fn a_probe_moves_the_root_over_https_alone() {
        let server = url("https://example.org/");
        let same = url("https://example.org/dav/");
        assert_eq!(
            SERVICE.probed_root(&server, Some(same.clone()), warn),
            Some(same)
        );
        assert_eq!(SERVICE.probed_root(&server, None, warn), None);
        assert!(warned().is_empty());

        let moved = url("https://dav.example.org:8443/dav/");
        assert_eq!(
            SERVICE.probed_root(&server, Some(moved.clone()), warn),
            Some(moved)
        );
        assert_eq!(
            warned(),
            [
                "the .well-known/xdav probe moved the DAV root from https://example.org to \
                 https://dav.example.org:8443, which now receives the credential"
            ]
        );

        let clear = url("http://example.org/dav/");
        assert_eq!(SERVICE.probed_root(&server, Some(clear), warn), None);
        assert_eq!(
            warned(),
            [
                "ignore the .well-known/xdav redirect to http://example.org/dav/: \
                 it is not https"
            ]
        );
    }

    /// Neither the user info nor the path nor the query of the target is
    /// told, any of them holding a secret.
    #[test]
    fn a_probe_moving_to_another_origin_is_told_by_origin_alone() {
        let server = url("https://dav.example.org/");

        let same = url("https://DAV.example.org:443/dav/");
        let root = SERVICE.probed_root(&server, Some(same.clone()), warn);
        assert_eq!(root, Some(same));
        assert!(warned().is_empty());

        let moved = url("https://alice:secret@other.example/dav/?token=x");
        let root = SERVICE.probed_root(&server, Some(moved.clone()), warn);
        assert_eq!(root, Some(moved));
        assert_eq!(
            warned(),
            [
                "the .well-known/xdav probe moved the DAV root from https://dav.example.org to \
                 https://other.example, which now receives the credential"
            ]
        );
    }

    #[test]
    fn a_refusal_is_coded_from_its_status_and_the_precondition_it_names() {
        let quota = "<d:error><d:quota-not-exceeded/></d:error>";
        let rights = "<d:error><d:need-privileges/></d:error>";
        let other = "<d:error><d:other/></d:error>";
        let data = "<d:error><c:Valid-Thing-Data/></d:error>";
        let refusals = [
            (401, "", "secret"),
            (403, quota, "quota-exceeded"),
            (507, "", "quota-exceeded"),
            (401, quota, "quota-exceeded"),
            (429, "", "rate-limited"),
            (403, rights, "permission-denied"),
            (403, "Forbidden", "permission-denied"),
            (403, other, "backend"),
            (403, data, "event-invalid"),
            (400, data, "event-invalid"),
            (409, data, "backend"),
            (412, "", "precondition-failed"),
            (404, "", "backend"),
            (500, "", "backend"),
        ];

        for (status, body, code) in refusals {
            let err = SERVICE.failed(refusal(status, body));
            assert_eq!(err.code.name(), code, "{status} {body}");
        }

        let (status, body) = (409, String::new());
        let duplicate = WebdavSendError::DuplicateUid { status, body };
        let err = SERVICE.failed(duplicate.into());
        assert_eq!(err.code.name(), "item-duplicate");
    }

    /// The caller reads the client's own error back.
    #[test]
    fn a_failure_keeps_the_error_it_comes_from() {
        let err = SERVICE.failed(refusal(500, "boom"));
        let origin = err.origin.unwrap().downcast::<WebdavClientError>();
        assert_eq!(refused(&origin.unwrap()), Some((500, "boom")));
    }

    #[test]
    fn a_credential_asked_of_an_account_with_none_says_so() {
        let failed = || SERVICE.failed(refusal(401, ""));
        let text = failed().text;

        let err = SERVICE.explained(&WebdavPimAuth::None, failed());
        assert_eq!(
            err.text,
            "XDAV server answered 401: it asks for credentials, \
             and the account configures no `auth`"
        );
        assert_eq!(err.sources.len(), 1);
        assert_eq!(err.sources[0], text);

        let err = SERVICE.explained(&WebdavPimAuth::Bearer, failed());
        assert_eq!(err.text, text);

        let err = SERVICE.explained(&WebdavPimAuth::None, SERVICE.failed(refusal(403, "")));
        assert_eq!(err.code.name(), "permission-denied");
        assert!(err.sources.is_empty());

        let quota = SERVICE.failed(refusal(401, "<d:quota-not-exceeded/>"));
        let err = SERVICE.explained(&WebdavPimAuth::None, quota);
        assert_eq!(err.code.name(), "quota-exceeded");
        assert!(err.text.starts_with("XDAV server answered 401"));
    }

    #[test]
    fn a_page_is_cut_over_the_items_read() {
        let ids = |page: &PimItems| Vec::from_iter(page.items.iter().map(|item| item.id.clone()));

        let page = SERVICE.page(listed(3), 0, Some(2));
        assert_eq!(ids(&page), ["0", "1"]);
        assert!(page.more);
        assert_eq!(page.errors.len(), 2);

        let page = SERVICE.page(listed(3), 2, Some(2));
        assert_eq!(ids(&page), ["2"]);
        assert!(!page.more);
        assert!(page.errors.is_empty());

        let page = SERVICE.page(listed(4), 2, Some(2));
        assert!(!page.more);

        let page = SERVICE.page(listed(3), 9, Some(usize::MAX));
        assert!(page.items.is_empty() && !page.more);

        let page = SERVICE.page(listed(3), 0, None);
        assert_eq!(ids(&page), ["0", "1", "2"]);
        assert!(!page.more);
    }

    #[test]
    fn a_truncated_listing_is_an_error_naming_no_item() {
        let page = SERVICE.page(listed(1), 0, None);
        let (id, err) = &page.errors[1];
        assert_eq!(*id, None);
        assert_eq!(err.code.name(), "backend");
        assert_eq!(
            err.text,
            "The server truncated the listing: more things exist than it returned"
        );
    }

    #[test]
    fn an_item_without_its_data_says_what_the_server_answered() {
        let failure = |status| WebdavPropFailure {
            property: "address-data".into(),
            status,
        };
        let rows = [
            (
                Some(403),
                vec![],
                "permission-denied",
                "The server refused the thing with status 403",
            ),
            (
                Some(500),
                vec![],
                "event-unreadable",
                "The server refused the thing with status 500",
            ),
            (
                None,
                vec![failure(404), failure(403)],
                "permission-denied",
                "The server refused the thing data",
            ),
            (
                Some(401),
                vec![],
                "event-unreadable",
                "The server refused the thing with status 401",
            ),
            (
                None,
                vec![],
                "event-unreadable",
                "The server sent the thing without its data",
            ),
        ];

        for (status, failures, code, text) in rows {
            let sources = Vec::from_iter(failures.iter().map(ToString::to_string));
            let (id, err) = SERVICE.unreadable(WebdavUnreadableEntry {
                id: "a".into(),
                href: "/a".into(),
                status,
                failures,
            });
            assert_eq!(id.as_deref(), Some("a"));
            assert_eq!((err.code.name(), err.text.as_str()), (code, text));
            assert_eq!(err.sources, sources);
        }
    }

    #[test]
    fn a_uuid_carries_its_version_and_variant() {
        let uuid = hand(&[], uuid_v4(IO)).ok();
        assert_eq!(uuid, "ffffffff-ffff-4fff-bfff-ffffffffffff");
    }
}
