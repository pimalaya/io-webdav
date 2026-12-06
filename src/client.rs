//! # WebDAV client surfaces
//!
//! Two traits and one implementation of them. [`WebdavClient`] and
//! [`WebdavClientAsync`] carry the method surface (`client` feature, no std):
//! implement `run`, which pumps a coroutine over io-http's [`Http`]
//! vocabulary against a transport, and the accessors to the
//! [`WebdavContext`], and inherit every method. `WebdavClientStd` (`std`
//! feature) is the opinionated blocking implementation: io-http's
//! `HttpClientStd`, an `HttpLayer` keeping one connection per origin over
//! pimalaya-stream's `NetHost`.
//!
//! The context holds the [`WebdavContext::base_url`] every request path
//! resolves against, the DAV context root resolved upstream by
//! io-pim-discovery, the `User-Agent`, the credential, and the discovery
//! caches. Discovery flows top-down from the base URL:
//! [`WebdavClient::current_user_principal`] resolves the principal URL, then
//! [`WebdavClient::calendar_home_set`] and
//! [`WebdavClient::addressbook_home_set`] resolve the per-RFC home set. Each
//! step caches its result and resolves the previous one when it is not
//! cached, and a method needing a home set that was never resolved fails with
//! [`WebdavClientError::MissingCalendarHomeSet`] or
//! [`WebdavClientError::MissingAddressbookHomeSet`].
//!
//! Listing a home set caches one more thing beside those: the reports each
//! collection advertises (RFC 3253 §3.1.5), in
//! [`WebdavContext::calendar_reports`] and
//! [`WebdavContext::addressbook_reports`]. A collection whose set holds no
//! `sync-collection` is enumerated with the `PROPFIND` fallback, and the
//! cache is what tells so before the REPORT is sent rather than after it
//! fails.
//!
//! Every collection, item and card id a method takes is checked before any
//! request is asked ([`check_collection_id`], [`check_resource_id`]), and a
//! refused one fails with [`WebdavClientError::InvalidId`].
//!
//! A coroutine the client has no method for runs through
//! [`WebdavClient::run`].
//!
//! The crate picks no TLS provider: the application enables one on
//! pimalaya-stream (`rustls-ring`, `rustls-aws` or `native-tls`), and feature
//! unification hands it to the host. Without one, an `https` request fails at
//! its connection.
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "std")]
//! # fn main() {
//! use io_webdav::client::{WebdavClient, WebdavClientStd};
//! use secrecy::SecretString;
//! use url::Url;
//!
//! let base_url: Url = "https://dav.example.org/dav/".parse().unwrap();
//! let auth = SecretString::from("Basic YWxpY2U6c2VjcmV0");
//! let opts = Default::default();
//! let mut client = WebdavClientStd::new(base_url, Some(auth), opts);
//!
//! client.calendar_home_set().unwrap();
//!
//! for calendar in client.calendar_list().unwrap() {
//!     println!("{}: {:?}", calendar.id, calendar.display_name);
//! }
//! # }
//! # #[cfg(not(feature = "std"))]
//! # fn main() {}
//! ```

#[cfg(feature = "std")]
use core::time::Duration;
use core::{fmt, future::Future};

use alloc::{
    boxed::Box,
    collections::{BTreeMap, BTreeSet},
    string::{String, ToString},
    vec::Vec,
};

use io_free::io::Io;
#[cfg(feature = "std")]
use io_http::client::{HTTP_READ_TIMEOUT, HttpClient, HttpClientError, HttpClientStd};
use io_http::{
    coroutine::{Http, HttpSendError, http_send_error},
    rfc3986::redact::HttpUrlLog,
};
#[cfg(feature = "std")]
use pimalaya_stream::{net::NetHost, proxy::Proxy, tls::Tls};
use secrecy::SecretString;
use url::Url;

use crate::{
    rfc4791::{
        calendar::{
            CaldavCalendar, CaldavCalendarPatch, create::caldav_calendar_create,
            delete::caldav_calendar_delete, home_set::caldav_calendar_home_set,
            list::caldav_calendar_list, update::caldav_calendar_update,
        },
        item::{
            create::{CaldavItemCreateOk, caldav_item_create},
            delete::caldav_item_delete,
            enumerate::{CaldavItemEnumOk, caldav_item_enum},
            list::{CaldavItemListOk, caldav_item_list},
            r#move::{CaldavItemMoveOk, caldav_item_move},
            multiget::{CaldavItemMultigetOk, caldav_item_multiget},
            read::{CaldavItemBody, caldav_item_read},
            update::{CaldavItemUpdateOk, caldav_item_update},
        },
    },
    rfc4918::{
        GETETAG, WebdavIdError, WebdavPropFailure, check_collection_id, check_resource_id,
        collection_path,
        follow_redirects::{WebdavFollowRedirectsError, WebdavFollowRedirectsOk},
        proppatch::WebdavProppatchOk,
        send::WebdavSendError,
    },
    rfc5397::current_user_principal::webdav_current_user_principal,
    rfc6352::{
        addressbook::{
            CarddavAddressbook, CarddavAddressbookPatch, create::carddav_addressbook_create,
            delete::carddav_addressbook_delete, home_set::carddav_addressbook_home_set,
            list::carddav_addressbook_list, update::carddav_addressbook_update,
        },
        card::{
            create::{CarddavCardCreateOk, carddav_card_create},
            delete::carddav_card_delete,
            enumerate::{CarddavCardEnumOk, carddav_card_enum},
            list::{CarddavCardListOk, CarddavCardListOptions, carddav_card_list},
            multiget::{CarddavCardMultigetOk, carddav_card_multiget},
            read::{CarddavCardBody, carddav_card_read},
            update::{CarddavCardUpdateOk, carddav_card_update},
        },
    },
    rfc6578::sync_collection::{
        WebdavSyncCollectionError, WebdavSyncCollectionOptions, WebdavSyncDelta,
        webdav_sync_collection,
    },
};

/// The vocabulary token every client method runs with.
pub const IO: Io<Http> = Io::new();

/// The `User-Agent` a [`WebdavContext`] starts with.
const DEFAULT_USER_AGENT: &str = concat!("io-webdav/", env!("CARGO_PKG_VERSION"));

/// What a WebDAV client addresses its requests with: the base URL, the
/// `User-Agent`, the credential, and what discovery cached.
///
/// Its [`Debug`](fmt::Debug) shows its URLs as io-http's [`HttpUrlLog`] does,
/// and the credential redacted.
#[derive(Clone)]
pub struct WebdavContext {
    /// Base URL every request path resolves against: the DAV context root.
    pub base_url: Url,
    /// `User-Agent` header value.
    pub user_agent: String,
    /// The `Authorization` header value every request carries, the whole of
    /// it (`Basic ...` or `Bearer ...`), or `None` to send none.
    pub http_auth: Option<SecretString>,
    /// Cached principal URL (RFC 5397).
    pub principal_url: Option<Url>,
    /// Cached CalDAV home-set URL (RFC 4791 §6.2.1).
    pub calendar_home_set: Option<Url>,
    /// Cached CardDAV home-set URL (RFC 6352 §7.1.1).
    pub addressbook_home_set: Option<Url>,
    /// Reports each listed calendar advertises (RFC 3253 §3.1.5), keyed by
    /// calendar id and filled by [`WebdavClient::calendar_list`].
    ///
    /// A collection whose set holds no `sync-collection` is enumerated with
    /// the fallback, which the caller reads here instead of paying a failed
    /// REPORT to find out.
    pub calendar_reports: BTreeMap<String, BTreeSet<String>>,
    /// Reports each listed addressbook advertises (RFC 3253 §3.1.5), keyed by
    /// addressbook id and filled by [`WebdavClient::addressbook_list`].
    pub addressbook_reports: BTreeMap<String, BTreeSet<String>>,
}

impl WebdavContext {
    /// A context addressing `base_url` with `http_auth`, the default
    /// `User-Agent` and nothing discovered yet.
    pub fn new(base_url: Url, http_auth: Option<SecretString>) -> Self {
        Self {
            base_url,
            user_agent: DEFAULT_USER_AGENT.to_string(),
            http_auth,
            principal_url: None,
            calendar_home_set: None,
            addressbook_home_set: None,
            calendar_reports: BTreeMap::new(),
            addressbook_reports: BTreeMap::new(),
        }
    }
}

impl fmt::Debug for WebdavContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebdavContext")
            .field("base_url", &HttpUrlLog(self.base_url.as_str()))
            .field("user_agent", &self.user_agent)
            .field("http_auth", &self.http_auth)
            .field("principal_url", &url_log(&self.principal_url))
            .field("calendar_home_set", &url_log(&self.calendar_home_set))
            .field("addressbook_home_set", &url_log(&self.addressbook_home_set))
            .field("calendar_reports", &self.calendar_reports)
            .field("addressbook_reports", &self.addressbook_reports)
            .finish()
    }
}

/// An optional URL, shown as io-http's [`HttpUrlLog`] does.
fn url_log(url: &Option<Url>) -> Option<HttpUrlLog<'_>> {
    url.as_ref().map(|url| HttpUrlLog(url.as_str()))
}

/// Errors returned by the client surfaces.
///
/// Its [`Debug`](fmt::Debug) shows the URL of a relocated discovery as its
/// [`Display`](fmt::Display) does, through io-http's [`HttpUrlLog`].
pub enum WebdavClientError {
    /// A WebDAV request failed.
    Send(WebdavSendError),
    /// A discovery request failed.
    WebdavFollowRedirects(WebdavFollowRedirectsError),
    /// A collection enumeration failed.
    WebdavSyncCollection(WebdavSyncCollectionError),
    /// An id was refused before any request was asked: it would address
    /// another resource than the one meant.
    InvalidId(WebdavIdError),
    /// The client has no principal URL yet; `current_user_principal` must run
    /// first.
    MissingPrincipal,
    /// The client has no calendar home-set yet; `calendar_home_set` must run
    /// first.
    MissingCalendarHomeSet,
    /// The client has no addressbook home-set yet; `addressbook_home_set` must
    /// run first.
    MissingAddressbookHomeSet,
    /// A discovery request ended on another origin than the base URL, its
    /// host having followed a redirect there: this URL, where it ended.
    ///
    /// The client addresses every path it discovers on its base URL, so it
    /// goes no further, neither there nor back to the old origin. A caller
    /// accepting the move builds a new client with this URL as its base URL,
    /// which sends that origin the credential: the decision to trust it is
    /// the caller's, as for any base URL.
    DiscoveryRelocated(Url),
    /// The server refused one or more properties of a `PROPPATCH` (RFC 4918
    /// §9.2). The request itself succeeded: a `PROPPATCH` answers 207 whatever
    /// it decided, so only the multistatus tells whether anything changed.
    PropertiesRejected(Vec<WebdavPropFailure>),
    /// The server answered a `PROPPATCH` without mentioning the properties it
    /// was asked to change. RFC 4918 §9.2.1 wants a propstat for each of them,
    /// so a silent response is a change that did not happen: iCloud answers
    /// this way for a collection it does not have.
    PropertiesIgnored(Vec<String>),
    /// The implementor's own transport failed.
    ///
    /// `WebdavClientStd` answers its network failures to the coroutine, so
    /// they come back in its error; this variant is for failures outside any
    /// coroutine, such as a JNI upcall or a runtime-specific socket error.
    Transport(Box<dyn core::error::Error + Send + Sync>),
}

impl fmt::Debug for WebdavClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Send(err) => f.debug_tuple("Send").field(err).finish(),
            Self::WebdavFollowRedirects(err) => {
                f.debug_tuple("WebdavFollowRedirects").field(err).finish()
            }
            Self::WebdavSyncCollection(err) => {
                f.debug_tuple("WebdavSyncCollection").field(err).finish()
            }
            Self::InvalidId(err) => f.debug_tuple("InvalidId").field(err).finish(),
            Self::MissingPrincipal => f.write_str("MissingPrincipal"),
            Self::MissingCalendarHomeSet => f.write_str("MissingCalendarHomeSet"),
            Self::MissingAddressbookHomeSet => f.write_str("MissingAddressbookHomeSet"),
            Self::DiscoveryRelocated(url) => f
                .debug_tuple("DiscoveryRelocated")
                .field(&HttpUrlLog(url.as_str()))
                .finish(),
            Self::PropertiesRejected(failures) => {
                f.debug_tuple("PropertiesRejected").field(failures).finish()
            }
            Self::PropertiesIgnored(names) => {
                f.debug_tuple("PropertiesIgnored").field(names).finish()
            }
            Self::Transport(err) => f.debug_tuple("Transport").field(err).finish(),
        }
    }
}

impl WebdavClientError {
    /// Whether the server said it does not implement the report, as opposed to
    /// refusing this particular request.
    ///
    /// A REPORT reaches the caller through two error paths, the enumeration
    /// nesting its send one level deeper than a plain request, so a consumer
    /// matching a single variant misses half of them.
    pub fn is_unsupported_report(&self) -> bool {
        matches!(
            self,
            Self::Send(WebdavSendError::UnsupportedReport { .. })
                | Self::WebdavSyncCollection(WebdavSyncCollectionError::UnsupportedReport)
        )
    }

    /// Whether the server refused the write because the collection already
    /// holds a resource carrying that `UID`, as opposed to refusing it for any
    /// of the other conflicts a write meets.
    ///
    /// A PUT follows no redirects, so the one variant is every way the
    /// refusal arrives. It is named on the RFC 4791 §5.3.2 and RFC 6352
    /// §6.3.2 precondition, or the RFC 6638 one widening it to every calendar
    /// of the user, rather than on the status wrapping it.
    pub fn is_duplicate_uid(&self) -> bool {
        matches!(self, Self::Send(WebdavSendError::DuplicateUid { .. }))
    }

    /// The HTTP exchange failure this error comes from, if any, whatever the
    /// method: the connection could not be opened ([`HttpSendError::Connect`],
    /// no byte of the request written), was lost or interrupted once the
    /// exchange started ([`HttpSendError::Net`]), or the response could not
    /// be read ([`HttpSendError::Send`]).
    ///
    /// `None` for a failure of WebDAV's own: a status, a multistatus that
    /// does not parse, a refused id, a missing home set; and `None` for a
    /// request refused before any byte of it was sent
    /// ([`HttpSendError::is_refused`]), which fails the same way when sent
    /// again.
    ///
    /// It walks the source chain with io-http's [`http_send_error`], so that
    /// a caller tells a network failure from a refusal without matching every
    /// method's error.
    pub fn http_send_error(&self) -> Option<&HttpSendError> {
        match self {
            Self::Transport(err) => http_send_error(err.as_ref()),
            err => http_send_error(err),
        }
    }
}

/// Renders refused properties as `name (status), name (status)`.
fn join_failures(failures: &[WebdavPropFailure]) -> String {
    failures
        .iter()
        .map(WebdavPropFailure::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

impl fmt::Display for WebdavClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Send(err) => fmt::Display::fmt(err, f),
            Self::WebdavFollowRedirects(err) => fmt::Display::fmt(err, f),
            Self::WebdavSyncCollection(err) => fmt::Display::fmt(err, f),
            Self::InvalidId(err) => fmt::Display::fmt(err, f),
            Self::MissingPrincipal => f.write_str(
                "WebDAV client missing principal URL; call `current_user_principal` first",
            ),
            Self::MissingCalendarHomeSet => f.write_str(
                "WebDAV client missing calendar home-set; call `calendar_home_set` first",
            ),
            Self::MissingAddressbookHomeSet => f.write_str(
                "WebDAV client missing addressbook home-set; call `addressbook_home_set` first",
            ),
            Self::DiscoveryRelocated(url) => {
                let url = HttpUrlLog(url.as_str());
                write!(f, "WebDAV discovery ended on another origin, at {url}")
            }
            Self::PropertiesRejected(failures) => {
                let failures = join_failures(failures);
                write!(f, "WebDAV server rejected the property update: {failures}")
            }
            Self::PropertiesIgnored(names) => {
                let names = names.join(", ");
                write!(f, "WebDAV server ignored the property update: {names}")
            }
            Self::Transport(err) => fmt::Display::fmt(err, f),
        }
    }
}

impl core::error::Error for WebdavClientError {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::Send(err) => core::error::Error::source(err),
            Self::WebdavFollowRedirects(err) => core::error::Error::source(err),
            Self::WebdavSyncCollection(err) => core::error::Error::source(err),
            Self::InvalidId(err) => core::error::Error::source(err),
            Self::Transport(err) => err.as_ref().source(),
            _ => None,
        }
    }
}

impl From<WebdavSendError> for WebdavClientError {
    fn from(err: WebdavSendError) -> Self {
        Self::Send(err)
    }
}

impl From<WebdavFollowRedirectsError> for WebdavClientError {
    fn from(err: WebdavFollowRedirectsError) -> Self {
        Self::WebdavFollowRedirects(err)
    }
}

impl From<WebdavSyncCollectionError> for WebdavClientError {
    fn from(err: WebdavSyncCollectionError) -> Self {
        Self::WebdavSyncCollection(err)
    }
}

impl From<WebdavIdError> for WebdavClientError {
    fn from(err: WebdavIdError) -> Self {
        Self::InvalidId(err)
    }
}

/// Turns a `PROPPATCH` outcome into a result: a property the server refused
/// fails the call, and so does one it never mentioned, since RFC 4918 §9.2.1
/// wants a propstat for every property the request carried.
fn check_properties_accepted(out: WebdavProppatchOk) -> Result<(), WebdavClientError> {
    let WebdavProppatchOk {
        multistatus,
        requested,
    } = out;

    let mut acknowledged: BTreeSet<String> = BTreeSet::new();
    let mut failures: Vec<WebdavPropFailure> = Vec::new();

    for response in multistatus.responses {
        acknowledged.extend(response.props.into_iter().map(|prop| prop.local));
        acknowledged.extend(
            response
                .failures
                .iter()
                .map(|failure| failure.property.clone()),
        );
        failures.extend(response.failures);
    }

    if !failures.is_empty() {
        return Err(WebdavClientError::PropertiesRejected(failures));
    }

    let ignored: Vec<String> = requested
        .into_iter()
        .filter(|local| !acknowledged.contains(*local))
        .map(ToString::to_string)
        .collect();

    if !ignored.is_empty() {
        return Err(WebdavClientError::PropertiesIgnored(ignored));
    }

    Ok(())
}

/// The path of the cached calendar home set.
fn calendar_home(ctx: &WebdavContext) -> Result<String, WebdavClientError> {
    let home = ctx.calendar_home_set.as_ref();
    let home = home.ok_or(WebdavClientError::MissingCalendarHomeSet)?;
    Ok(home.path().to_string())
}

/// The path of the cached addressbook home set.
fn addressbook_home(ctx: &WebdavContext) -> Result<String, WebdavClientError> {
    let home = ctx.addressbook_home_set.as_ref();
    let home = home.ok_or(WebdavClientError::MissingAddressbookHomeSet)?;
    Ok(home.path().to_string())
}

/// The path of the calendar `calendar_id`, its id checked, with its trailing
/// slash (RFC 4918 §5.2).
fn calendar_path(ctx: &WebdavContext, calendar_id: &str) -> Result<String, WebdavClientError> {
    let home = calendar_home(ctx)?;
    check_collection_id(calendar_id)?;
    Ok(collection_path(&home, calendar_id))
}

/// The path of the addressbook `addressbook_id`, its id checked, with its
/// trailing slash (RFC 4918 §5.2).
fn addressbook_path(
    ctx: &WebdavContext,
    addressbook_id: &str,
) -> Result<String, WebdavClientError> {
    let home = addressbook_home(ctx)?;
    check_collection_id(addressbook_id)?;
    Ok(collection_path(&home, addressbook_id))
}

/// Checks each resource id of `ids`.
fn check_resource_ids(ids: &[&str]) -> Result<(), WebdavClientError> {
    ids.iter().try_for_each(|id| check_resource_id(id))?;
    Ok(())
}

/// A copy of what every request carries: the base URL, the credential the
/// client's `http_auth` gives and the `User-Agent`, for a coroutine to borrow
/// while `run` borrows the client.
fn request_parts(
    ctx: &WebdavContext,
    http_auth: Option<&SecretString>,
) -> (Url, Option<SecretString>, String) {
    let base_url = ctx.base_url.clone();
    (base_url, http_auth.cloned(), ctx.user_agent.clone())
}

/// The URL a discovery found, unless the discovery ended on another origin
/// than the base URL: every path the client discovers addresses its base URL,
/// so it goes neither on there nor back to the old origin.
fn discovered(
    ctx: &WebdavContext,
    ok: WebdavFollowRedirectsOk<Option<Url>>,
) -> Result<Option<Url>, WebdavClientError> {
    if ok.url.origin() != ctx.base_url.origin() {
        return Err(WebdavClientError::DiscoveryRelocated(ok.url));
    }

    Ok(ok.body)
}

/// Emits the [`WebdavClient`] and [`WebdavClientAsync`] method surfaces from
/// a single list of delegations.
///
/// Both traits carry the same bodies, differing only in whether they hand
/// back a value or a future. Writing them twice is how two implementations of
/// one thing drift apart, so the list is written once and expanded twice.
///
/// Each entry reads `|ctx| { .. }` first, statements run against the
/// [`WebdavContext`] before any request (a home set needed, an id checked),
/// which bind the owned values the coroutine borrows; then `|base, auth, ua|`
/// and the coroutine, borrowing a copy of the base URL, the credential and
/// the `User-Agent`; then, optionally, `=> |client, out| { .. }`, the result
/// of the method from the client and the coroutine output.
macro_rules! webdav_client_methods {
    (@post $self:ident, $output:ident) => {
        Ok($output)
    };
    (@post $self:ident, $output:ident, |$this:ident, $out:ident| $post:block) => {{
        let $this = $self;
        let $out = $output;
        $post
    }};
    (
        $(
            $(#[$meta:meta])*
            fn $name:ident($($arg:ident: $ty:ty),* $(,)?) -> $ret:ty {
                |$ctx:ident| { $($prep:tt)* }
                |$base:ident, $auth:ident, $ua:ident| $coroutine:expr
                $(=> |$this:ident, $out:ident| $post:block)?
            }
        )*
    ) => {
        /// Blocking WebDAV method surface: implement [`run`] and the context
        /// accessors, and inherit every method.
        ///
        /// `WebdavClientStd` (`std` feature) implements it over io-http's
        /// `HttpClientStd`; a caller whose transport is its own (a platform
        /// HTTP stack, a JNI upcall bridge, an in-memory test double)
        /// implements the same few methods, answering [`HttpSend`] and
        /// [`HttpRedirectDecide`], and gets the rest.
        ///
        /// [`run`] takes any future, as io-free pumps them: a coroutine of
        /// another vocabulary, or a future that is no coroutine at all,
        /// compiles and panics at its first resume. The methods below run
        /// over [`Http`].
        ///
        /// The host stamps the network profile: a method asks with the
        /// default [`NetProfile`], and a host serving several backends sets
        /// the profile of the one whose coroutine it runs on each request
        /// before answering it ([`HttpYield::set_profile`]).
        ///
        /// The coroutines read with no deadline of their own: [`run`] bounds
        /// each read, as `WebdavClientStd` does with the `read_timeout` of
        /// its `HttpClientStd`, or a server gone silent blocks the run for
        /// ever.
        ///
        /// A host hands a 3xx response back unchanged and never follows it
        /// itself: a request may carry the `Authorization` of
        /// [`Self::http_auth`], which following would send to an origin the
        /// coroutine never chose. A platform stack following redirects by
        /// default must have that turned off. The discovery methods alone
        /// may follow one, a provider relocating its DAV context root
        /// putting it there: they ask [`HttpRedirectDecide`] first, proposing
        /// to stop whatever the origin, and the host answers it to decide, or
        /// leaves it to io-http's layer, which replies the proposal
        /// ([`Self::current_user_principal`]). Any other method reads a 3xx
        /// as an unexpected redirect. A discovery followed to another origin
        /// than the base URL fails with
        /// [`WebdavClientError::DiscoveryRelocated`], naming the URL it ended
        /// at: the client addresses every path it discovers on its base URL,
        /// so a caller accepting the move builds a client with that URL as
        /// its base URL.
        ///
        /// A host answering with io-http's layer, as `WebdavClientStd` does,
        /// gets its resend: a request lost on a reused connection before any
        /// byte of its response is sent again once on a new connection when
        /// its method is safe, a `GET`, `HEAD`, `OPTIONS`, `TRACE`,
        /// `PROPFIND` or `REPORT`. A write (`PUT`, `DELETE`, `PROPPATCH`,
        /// `MKCOL`, `MKCALENDAR`, `COPY`, `MOVE`) lost that way is written
        /// once and fails with the network error that lost it, which
        /// [`WebdavClientError::http_send_error`] finds: its first attempt
        /// may have landed, so read the resource again before sending it
        /// again.
        ///
        /// The trait is not dyn-compatible, because [`run`] is generic.
        ///
        /// [`run`]: Self::run
        /// [`HttpSend`]: io_http::coroutine::HttpSend
        /// [`HttpRedirectDecide`]: io_http::coroutine::HttpRedirectDecide
        /// [`HttpYield::set_profile`]: io_http::coroutine::HttpYield::set_profile
        /// [`NetProfile`]: io_free::net::NetProfile
        pub trait WebdavClient {
            /// Runs a coroutine over [`Http`] to completion, answering its
            /// requests against the transport.
            fn run<F, T, E>(&mut self, coroutine: F) -> Result<T, WebdavClientError>
            where
                F: Future<Output = Result<T, E>>,
                WebdavClientError: From<E>;

            /// The context the methods address.
            fn context(&self) -> &WebdavContext;

            /// The context the methods address, for them to cache what
            /// discovery and listings find.
            fn context_mut(&mut self) -> &mut WebdavContext;

            /// The `Authorization` header value every request carries, the
            /// whole of it, if any.
            ///
            /// Optional, where the other HTTP crates of the family require a
            /// credential (`&SecretString`): a WebDAV server may serve its
            /// collections without authentication (a local Radicale, a server
            /// behind a proxy that authenticates), and an application may
            /// configure no credential for it. With `None`, no request carries
            /// an `Authorization`.
            fn http_auth(&self) -> Option<&SecretString> {
                self.context().http_auth.as_ref()
            }

            /// Discovers the current user principal URL (RFC 5397) and caches
            /// it in [`WebdavContext::principal_url`]. Subsequent calls return
            /// the cached value without asking anything.
            ///
            /// A redirect asks the host to decide (`HttpRedirectDecide`),
            /// proposing to stop; one not followed fails with
            /// `WebdavFollowRedirects(UnexpectedRedirect)`, naming the target,
            /// for the caller to retry there. One followed on the base URL's
            /// origin goes on, the principal resolved against the URL the
            /// discovery ended at; one followed to another origin fails with
            /// [`WebdavClientError::DiscoveryRelocated`], naming that URL, for
            /// the caller to build a client with it as its base URL. The
            /// home set discoveries do the same.
            fn current_user_principal(&mut self) -> Result<Url, WebdavClientError> {
                if let Some(url) = &self.context().principal_url {
                    return Ok(url.clone());
                }

                let (base, auth, ua) = request_parts(self.context(), self.http_auth());
                let discovery = webdav_current_user_principal(IO, &base, auth.as_ref(), &ua);
                let ok = self.run(discovery)?;
                let url = discovered(self.context(), ok)?;
                let url = url.ok_or(WebdavClientError::MissingPrincipal)?;

                self.context_mut().principal_url = Some(url.clone());
                Ok(url)
            }

            /// Discovers the CalDAV home-set URL (RFC 4791 §6.2.1) and caches
            /// it in [`WebdavContext::calendar_home_set`]. Resolves the
            /// principal first when it is not cached.
            fn calendar_home_set(&mut self) -> Result<Url, WebdavClientError> {
                if let Some(url) = &self.context().calendar_home_set {
                    return Ok(url.clone());
                }

                let principal = self.current_user_principal()?;
                let path = principal.path().to_string();

                let (base, auth, ua) = request_parts(self.context(), self.http_auth());
                let discovery = caldav_calendar_home_set(IO, &base, auth.as_ref(), &ua, &path);
                let ok = self.run(discovery)?;
                let url = discovered(self.context(), ok)?;
                let url = url.ok_or(WebdavClientError::MissingCalendarHomeSet)?;

                self.context_mut().calendar_home_set = Some(url.clone());
                Ok(url)
            }

            /// Discovers the CardDAV home-set URL (RFC 6352 §7.1.1) and caches
            /// it in [`WebdavContext::addressbook_home_set`]. Resolves the
            /// principal first when it is not cached.
            fn addressbook_home_set(&mut self) -> Result<Url, WebdavClientError> {
                if let Some(url) = &self.context().addressbook_home_set {
                    return Ok(url.clone());
                }

                let principal = self.current_user_principal()?;
                let path = principal.path().to_string();

                let (base, auth, ua) = request_parts(self.context(), self.http_auth());
                let discovery = carddav_addressbook_home_set(IO, &base, auth.as_ref(), &ua, &path);
                let ok = self.run(discovery)?;
                let url = discovered(self.context(), ok)?;
                let url = url.ok_or(WebdavClientError::MissingAddressbookHomeSet)?;

                self.context_mut().addressbook_home_set = Some(url.clone());
                Ok(url)
            }

            $(
                $(#[$meta])*
                fn $name(&mut self, $($arg: $ty),*) -> Result<$ret, WebdavClientError> {
                    let $ctx = self.context();
                    $($prep)*
                    let (base, auth, ua) = request_parts($ctx, self.http_auth());

                    let output = self.run(async move {
                        let $base = &base;
                        let $auth = auth.as_ref();
                        let $ua = ua.as_str();
                        $coroutine.await
                    })?;

                    webdav_client_methods!(@post self, output $(, |$this, $out| $post)?)
                }
            )*
        }

        /// Async WebDAV method surface, the [`WebdavClient`] twin for callers
        /// whose transport is a future.
        ///
        /// The coroutines know nothing of the runtime: [`run`] answers their
        /// requests with the transport's own futures between two resumes. The
        /// `Send` bounds keep every method spawnable: a plain `async fn` in a
        /// trait cannot promise that the future it returns is `Send`, so the
        /// return types are spelled out as `impl Future<..> + Send`, with
        /// `Send` as a supertrait so `&mut Self` carries through, as io-http's
        /// `HttpClientAsync`. [`WebdavClient`] carries no such bound: a
        /// blocking call returns a value, and requiring `Send` there would
        /// exclude a client built on a thread-affine handle.
        ///
        /// What [`WebdavClient`] says of the profile, of the read deadline, of
        /// redirects and of io-http's resend holds here: a host stamps the
        /// profile ([`HttpYield::set_profile`]), bounds each read, and hands a
        /// 3xx response back unchanged, never following it, answering
        /// [`HttpRedirectDecide`] to decide a redirect of the discovery; a
        /// discovery followed to another origin fails with
        /// [`WebdavClientError::DiscoveryRelocated`]; and a write lost with a
        /// reused connection fails with its network error, written once, to
        /// read the resource again before sending it again.
        ///
        /// [`run`]: Self::run
        /// [`HttpRedirectDecide`]: io_http::coroutine::HttpRedirectDecide
        /// [`HttpYield::set_profile`]: io_http::coroutine::HttpYield::set_profile
        pub trait WebdavClientAsync: Send {
            /// Runs a coroutine over [`Http`] to completion, answering its
            /// requests against the transport.
            fn run<F, T, E>(
                &mut self,
                coroutine: F,
            ) -> impl Future<Output = Result<T, WebdavClientError>> + Send
            where
                F: Future<Output = Result<T, E>> + Send,
                T: Send,
                E: Send,
                WebdavClientError: From<E>;

            /// The context the methods address.
            fn context(&self) -> &WebdavContext;

            /// The context the methods address, for them to cache what
            /// discovery and listings find.
            fn context_mut(&mut self) -> &mut WebdavContext;

            /// The `Authorization` header value every request carries, the
            /// whole of it, if any; optional for the reason
            /// [`WebdavClient::http_auth`] gives.
            fn http_auth(&self) -> Option<&SecretString> {
                self.context().http_auth.as_ref()
            }

            /// Discovers the current user principal URL (RFC 5397) and caches
            /// it in [`WebdavContext::principal_url`].
            fn current_user_principal(
                &mut self,
            ) -> impl Future<Output = Result<Url, WebdavClientError>> + Send {
                async move {
                    if let Some(url) = &self.context().principal_url {
                        return Ok(url.clone());
                    }

                    let (base, auth, ua) = request_parts(self.context(), self.http_auth());
                    let discovery = webdav_current_user_principal(IO, &base, auth.as_ref(), &ua);
                    let ok = self.run(discovery).await?;
                    let url = discovered(self.context(), ok)?;
                    let url = url.ok_or(WebdavClientError::MissingPrincipal)?;

                    self.context_mut().principal_url = Some(url.clone());
                    Ok(url)
                }
            }

            /// Discovers the CalDAV home-set URL (RFC 4791 §6.2.1) and caches
            /// it in [`WebdavContext::calendar_home_set`].
            fn calendar_home_set(
                &mut self,
            ) -> impl Future<Output = Result<Url, WebdavClientError>> + Send {
                async move {
                    if let Some(url) = &self.context().calendar_home_set {
                        return Ok(url.clone());
                    }

                    let principal = self.current_user_principal().await?;
                    let path = principal.path().to_string();

                    let (base, auth, ua) = request_parts(self.context(), self.http_auth());
                    let discovery =
                        caldav_calendar_home_set(IO, &base, auth.as_ref(), &ua, &path);
                    let ok = self.run(discovery).await?;
                    let url = discovered(self.context(), ok)?;
                    let url = url.ok_or(WebdavClientError::MissingCalendarHomeSet)?;

                    self.context_mut().calendar_home_set = Some(url.clone());
                    Ok(url)
                }
            }

            /// Discovers the CardDAV home-set URL (RFC 6352 §7.1.1) and caches
            /// it in [`WebdavContext::addressbook_home_set`].
            fn addressbook_home_set(
                &mut self,
            ) -> impl Future<Output = Result<Url, WebdavClientError>> + Send {
                async move {
                    if let Some(url) = &self.context().addressbook_home_set {
                        return Ok(url.clone());
                    }

                    let principal = self.current_user_principal().await?;
                    let path = principal.path().to_string();

                    let (base, auth, ua) = request_parts(self.context(), self.http_auth());
                    let discovery =
                        carddav_addressbook_home_set(IO, &base, auth.as_ref(), &ua, &path);
                    let ok = self.run(discovery).await?;
                    let url = discovered(self.context(), ok)?;
                    let url = url.ok_or(WebdavClientError::MissingAddressbookHomeSet)?;

                    self.context_mut().addressbook_home_set = Some(url.clone());
                    Ok(url)
                }
            }

            $(
                $(#[$meta])*
                fn $name(
                    &mut self,
                    $($arg: $ty),*
                ) -> impl Future<Output = Result<$ret, WebdavClientError>> + Send {
                    async move {
                        let $ctx = self.context();
                        $($prep)*
                        let (base, auth, ua) = request_parts($ctx, self.http_auth());

                        let coroutine = async move {
                            let $base = &base;
                            let $auth = auth.as_ref();
                            let $ua = ua.as_str();
                            $coroutine.await
                        };

                        let output = self.run(coroutine).await?;
                        webdav_client_methods!(@post self, output $(, |$this, $out| $post)?)
                    }
                }
            )*
        }
    };
}

webdav_client_methods! {
    /// Lists every calendar under the cached calendar home set, caching the
    /// reports each one advertises in [`WebdavContext::calendar_reports`].
    fn calendar_list() -> BTreeSet<CaldavCalendar> {
        |ctx| { let home = calendar_home(ctx)?; }
        |base, auth, ua| caldav_calendar_list(IO, base, auth, ua, &home)
        => |client, calendars| {
            let reports = calendars
                .iter()
                .map(|calendar| (calendar.id.clone(), calendar.supported_reports.clone()));
            client.context_mut().calendar_reports.extend(reports);
            Ok(calendars)
        }
    }

    /// Creates a calendar collection under the cached calendar home set.
    fn calendar_create(calendar: &CaldavCalendar) -> () {
        |ctx| {
            let home = calendar_home(ctx)?;
            check_collection_id(&calendar.id)?;
        }
        |base, auth, ua| caldav_calendar_create(IO, base, auth, ua, &home, calendar)
    }

    /// Updates a calendar collection's properties: sets the ones `patch`
    /// carries a value for, removes the ones it clears and leaves the rest
    /// alone. A property the server refused or never mentioned fails the
    /// call.
    fn calendar_update(patch: &CaldavCalendarPatch) -> () {
        |ctx| {
            let home = calendar_home(ctx)?;
            check_collection_id(&patch.id)?;
        }
        |base, auth, ua| caldav_calendar_update(IO, base, auth, ua, &home, patch)
        => |_client, out| { check_properties_accepted(out) }
    }

    /// Deletes a calendar collection.
    ///
    /// A `DELETE` lost with a reused connection fails with its network error,
    /// written once: io-http's layer never sends a write again, since its
    /// first attempt may have landed (see [`WebdavClient`]). List the
    /// calendars again before deleting again: a landed deletion left nothing
    /// to delete, and a second one fails with a 404.
    fn calendar_delete(calendar_id: &str) -> () {
        |ctx| {
            let home = calendar_home(ctx)?;
            check_collection_id(calendar_id)?;
        }
        |base, auth, ua| caldav_calendar_delete(IO, base, auth, ua, &home, calendar_id)
        => |_client, _out| { Ok(()) }
    }

    /// Lists every iCalendar item inside `calendar_id`, `comp_filter` being
    /// the optional VCALENDAR child filter and an empty string every component
    /// type.
    fn item_list(calendar_id: &str, comp_filter: &str) -> CaldavItemListOk {
        |ctx| { let path = calendar_path(ctx, calendar_id)?; }
        |base, auth, ua| caldav_item_list(IO, base, auth, ua, &path, comp_filter)
    }

    /// Enumerates item references (id plus ETag, no bodies) inside
    /// `calendar_id`, `comp_filter` being the optional VCALENDAR child filter
    /// and an empty string every component type.
    fn item_enum(calendar_id: &str, comp_filter: &str) -> CaldavItemEnumOk {
        |ctx| { let path = calendar_path(ctx, calendar_id)?; }
        |base, auth, ua| caldav_item_enum(IO, base, auth, ua, &path, comp_filter)
    }

    /// Batch-fetches calendar items by id inside `calendar_id` in a single
    /// round-trip.
    fn item_multiget(calendar_id: &str, ids: &[&str]) -> CaldavItemMultigetOk {
        |ctx| {
            let path = calendar_path(ctx, calendar_id)?;
            check_resource_ids(ids)?;
        }
        |base, auth, ua| caldav_item_multiget(IO, base, auth, ua, &path, ids)
    }

    /// Enumerates `calendar_id`, requesting ETags only: an incremental
    /// `sync-collection` REPORT (RFC 6578) by default, taking [`None`] as
    /// `sync_token` for an initial sync, or a `PROPFIND` listing under
    /// [`fallback`], for a server implementing no `sync-collection`.
    ///
    /// [`WebdavContext::calendar_reports`] says which of the two the server
    /// has, and the choice stays here rather than being made behind the
    /// caller's back.
    ///
    /// [`fallback`]: WebdavSyncCollectionOptions::fallback
    fn item_sync(
        calendar_id: &str,
        sync_token: Option<&str>,
        opts: WebdavSyncCollectionOptions,
    ) -> WebdavSyncDelta {
        |ctx| { let path = calendar_path(ctx, calendar_id)?; }
        |base, auth, ua| {
            let props = &[GETETAG];
            webdav_sync_collection(IO, base, auth, ua, &path, sync_token, props, opts)
        }
    }

    /// Reads a single calendar item's raw iCalendar bytes plus its ETag.
    fn item_read(calendar_id: &str, item_id: &str) -> CaldavItemBody {
        |ctx| {
            let path = calendar_path(ctx, calendar_id)?;
            check_resource_id(item_id)?;
        }
        |base, auth, ua| caldav_item_read(IO, base, auth, ua, &path, item_id)
    }

    /// Creates a calendar item by id.
    ///
    /// A `PUT` lost with a reused connection fails with its network error,
    /// written once: io-http's layer never sends a write again, since its
    /// first attempt may have landed (see [`WebdavClient`]). Read the item
    /// again before creating it again: a landed create makes the
    /// `If-None-Match: *` of a second one fail with a 412.
    fn item_create(calendar_id: &str, id: &str, ical: Vec<u8>) -> CaldavItemCreateOk {
        |ctx| {
            let path = calendar_path(ctx, calendar_id)?;
            check_resource_id(id)?;
        }
        |base, auth, ua| caldav_item_create(IO, base, auth, ua, &path, id, ical)
    }

    /// Updates an existing calendar item, gated on `if_match` when given.
    ///
    /// A `PUT` lost with a reused connection fails with its network error,
    /// written once: io-http's layer never sends a write again, since its
    /// first attempt may have landed (see [`WebdavClient`]). Read the item
    /// again before updating it again: a landed update moved the ETag a
    /// second one gated on `if_match` names, which fails with a 412.
    fn item_update(
        calendar_id: &str,
        id: &str,
        ical: Vec<u8>,
        if_match: Option<&str>,
    ) -> CaldavItemUpdateOk {
        |ctx| {
            let path = calendar_path(ctx, calendar_id)?;
            check_resource_id(id)?;
        }
        |base, auth, ua| caldav_item_update(IO, base, auth, ua, &path, id, ical, if_match)
    }

    /// Moves a calendar item into `target_calendar_id` with `MOVE`, keeping
    /// its id, gated on `if_match` when given (see [`caldav_item_move`]).
    fn item_move(
        calendar_id: &str,
        item_id: &str,
        target_calendar_id: &str,
        if_match: Option<&str>,
    ) -> CaldavItemMoveOk {
        |ctx| {
            let path = calendar_path(ctx, calendar_id)?;
            check_resource_id(item_id)?;
            let target = calendar_path(ctx, target_calendar_id)?;
        }
        |base, auth, ua| caldav_item_move(IO, base, auth, ua, &path, item_id, &target, if_match)
    }

    /// Deletes a calendar item, gated on `if_match` when given.
    ///
    /// A `DELETE` lost with a reused connection fails with its network error,
    /// written once: io-http's layer never sends a write again, since its
    /// first attempt may have landed (see [`WebdavClient`]). Enumerate the
    /// calendar again before deleting again: a landed deletion left nothing
    /// to delete, and a second one fails with a 404, or a 412 when gated.
    fn item_delete(calendar_id: &str, item_id: &str, if_match: Option<&str>) -> () {
        |ctx| {
            let path = calendar_path(ctx, calendar_id)?;
            check_resource_id(item_id)?;
        }
        |base, auth, ua| caldav_item_delete(IO, base, auth, ua, &path, item_id, if_match)
        => |_client, _out| { Ok(()) }
    }

    /// Lists every addressbook under the cached addressbook home set, caching
    /// the reports each one advertises in
    /// [`WebdavContext::addressbook_reports`].
    fn addressbook_list() -> BTreeSet<CarddavAddressbook> {
        |ctx| { let home = addressbook_home(ctx)?; }
        |base, auth, ua| carddav_addressbook_list(IO, base, auth, ua, &home)
        => |client, addressbooks| {
            let reports = addressbooks
                .iter()
                .map(|book| (book.id.clone(), book.supported_reports.clone()));
            client.context_mut().addressbook_reports.extend(reports);
            Ok(addressbooks)
        }
    }

    /// Creates an addressbook collection under the cached addressbook home
    /// set.
    fn addressbook_create(addressbook: &CarddavAddressbook) -> () {
        |ctx| {
            let home = addressbook_home(ctx)?;
            check_collection_id(&addressbook.id)?;
        }
        |base, auth, ua| carddav_addressbook_create(IO, base, auth, ua, &home, addressbook)
    }

    /// Updates an addressbook collection's properties: sets the ones `patch`
    /// carries a value for, removes the ones it clears and leaves the rest
    /// alone. A property the server refused or never mentioned fails the
    /// call.
    fn addressbook_update(patch: &CarddavAddressbookPatch) -> () {
        |ctx| {
            let home = addressbook_home(ctx)?;
            check_collection_id(&patch.id)?;
        }
        |base, auth, ua| carddav_addressbook_update(IO, base, auth, ua, &home, patch)
        => |_client, out| { check_properties_accepted(out) }
    }

    /// Deletes an addressbook collection.
    ///
    /// A `DELETE` lost with a reused connection fails with its network error,
    /// written once: io-http's layer never sends a write again, since its
    /// first attempt may have landed (see [`WebdavClient`]). List the
    /// addressbooks again before deleting again: a landed deletion left
    /// nothing to delete, and a second one fails with a 404.
    fn addressbook_delete(addressbook_id: &str) -> () {
        |ctx| {
            let home = addressbook_home(ctx)?;
            check_collection_id(addressbook_id)?;
        }
        |base, auth, ua| carddav_addressbook_delete(IO, base, auth, ua, &home, addressbook_id)
        => |_client, _out| { Ok(()) }
    }

    /// Lists the cards inside `addressbook_id` matching `opts`, every card by
    /// default.
    fn card_list(addressbook_id: &str, opts: &CarddavCardListOptions) -> CarddavCardListOk {
        |ctx| { let path = addressbook_path(ctx, addressbook_id)?; }
        |base, auth, ua| carddav_card_list(IO, base, auth, ua, &path, opts)
    }

    /// Enumerates card references (id plus ETag, no bodies) inside
    /// `addressbook_id`.
    fn card_enum(addressbook_id: &str) -> CarddavCardEnumOk {
        |ctx| { let path = addressbook_path(ctx, addressbook_id)?; }
        |base, auth, ua| carddav_card_enum(IO, base, auth, ua, &path)
    }

    /// Batch-fetches cards by id inside `addressbook_id` in a single
    /// round-trip.
    fn card_multiget(addressbook_id: &str, ids: &[&str]) -> CarddavCardMultigetOk {
        |ctx| {
            let path = addressbook_path(ctx, addressbook_id)?;
            check_resource_ids(ids)?;
        }
        |base, auth, ua| carddav_card_multiget(IO, base, auth, ua, &path, ids)
    }

    /// Enumerates `addressbook_id`, requesting ETags only: an incremental
    /// `sync-collection` REPORT (RFC 6578) by default, taking [`None`] as
    /// `sync_token` for an initial sync, or a `PROPFIND` listing under
    /// [`fallback`], for a server implementing no `sync-collection`.
    ///
    /// [`WebdavContext::addressbook_reports`] says which of the two the
    /// server has, and the choice stays here rather than being made behind
    /// the caller's back.
    ///
    /// [`fallback`]: WebdavSyncCollectionOptions::fallback
    fn card_sync(
        addressbook_id: &str,
        sync_token: Option<&str>,
        opts: WebdavSyncCollectionOptions,
    ) -> WebdavSyncDelta {
        |ctx| { let path = addressbook_path(ctx, addressbook_id)?; }
        |base, auth, ua| {
            let props = &[GETETAG];
            webdav_sync_collection(IO, base, auth, ua, &path, sync_token, props, opts)
        }
    }

    /// Reads a single card's raw vCard bytes plus its ETag.
    fn card_read(addressbook_id: &str, card_id: &str) -> CarddavCardBody {
        |ctx| {
            let path = addressbook_path(ctx, addressbook_id)?;
            check_resource_id(card_id)?;
        }
        |base, auth, ua| carddav_card_read(IO, base, auth, ua, &path, card_id)
    }

    /// Creates a card by id.
    ///
    /// A `PUT` lost with a reused connection fails with its network error,
    /// written once: io-http's layer never sends a write again, since its
    /// first attempt may have landed (see [`WebdavClient`]). Read the card
    /// again before creating it again: a landed create makes the
    /// `If-None-Match: *` of a second one fail with a 412.
    fn card_create(addressbook_id: &str, id: &str, vcard: Vec<u8>) -> CarddavCardCreateOk {
        |ctx| {
            let path = addressbook_path(ctx, addressbook_id)?;
            check_resource_id(id)?;
        }
        |base, auth, ua| carddav_card_create(IO, base, auth, ua, &path, id, vcard)
    }

    /// Updates an existing card, gated on `if_match` when given.
    ///
    /// A `PUT` lost with a reused connection fails with its network error,
    /// written once: io-http's layer never sends a write again, since its
    /// first attempt may have landed (see [`WebdavClient`]). Read the card
    /// again before updating it again: a landed update moved the ETag a
    /// second one gated on `if_match` names, which fails with a 412.
    fn card_update(
        addressbook_id: &str,
        id: &str,
        vcard: Vec<u8>,
        if_match: Option<&str>,
    ) -> CarddavCardUpdateOk {
        |ctx| {
            let path = addressbook_path(ctx, addressbook_id)?;
            check_resource_id(id)?;
        }
        |base, auth, ua| carddav_card_update(IO, base, auth, ua, &path, id, vcard, if_match)
    }

    /// Deletes a card, gated on `if_match` when given.
    ///
    /// A `DELETE` lost with a reused connection fails with its network error,
    /// written once: io-http's layer never sends a write again, since its
    /// first attempt may have landed (see [`WebdavClient`]). Enumerate the
    /// addressbook again before deleting again: a landed deletion left
    /// nothing to delete, and a second one fails with a 404, or a 412 when
    /// gated.
    fn card_delete(addressbook_id: &str, card_id: &str, if_match: Option<&str>) -> () {
        |ctx| {
            let path = addressbook_path(ctx, addressbook_id)?;
            check_resource_id(card_id)?;
        }
        |base, auth, ua| carddav_card_delete(IO, base, auth, ua, &path, card_id, if_match)
        => |_client, _out| { Ok(()) }
    }
}

/// Optional settings for [`WebdavClientStd`].
///
/// The default uses the TLS backend default, resolves the proxy from the
/// environment and waits [`HTTP_READ_TIMEOUT`] for a read.
#[cfg(feature = "std")]
#[cfg_attr(docsrs, doc(cfg(feature = "std")))]
#[derive(Clone, Debug)]
pub struct WebdavClientStdOptions {
    /// How `https` connections are secured. A non-empty `tls.rustls.alpn`
    /// replaces the ALPN protocols offered; empty, the default, offers
    /// [`WebdavClientStd::default_alpn`] (`http/1.1`).
    pub tls: Tls,
    /// How the connections reach the server: [`Proxy::System`] resolves it
    /// from the environment, [`Proxy::None`] connects directly.
    pub proxy: Proxy,
    /// How long a read waits for the server, `None` waiting for ever. It
    /// bounds the connect, the TLS handshake and each write too.
    ///
    /// Defaults to [`HTTP_READ_TIMEOUT`] (60 s): a server gone silent fails
    /// the request as lost rather than blocking it.
    pub read_timeout: Option<Duration>,
}

#[cfg(feature = "std")]
impl Default for WebdavClientStdOptions {
    fn default() -> Self {
        Self {
            tls: Tls::default(),
            proxy: Proxy::default(),
            read_timeout: Some(HTTP_READ_TIMEOUT),
        }
    }
}

/// Std-blocking WebDAV client: io-http's [`HttpClientStd`], keeping one
/// connection per origin, plus the [`WebdavContext`].
///
/// Nothing is sent until the first method runs: the connections open as the
/// requests need them, and a connection the server closed is reopened by the
/// layer. A request lost on it before any byte of its response is sent again
/// once when its method is safe (`GET`, `HEAD`, `OPTIONS`, `TRACE`,
/// `PROPFIND`, `REPORT`).
///
/// A write (`PUT`, `DELETE`, `PROPPATCH`, `MKCOL`, `MKCALENDAR`, `COPY`,
/// `MOVE`) lost that way is written once and fails with the network error
/// that lost it, which [`WebdavClientError::http_send_error`] finds. Its first
/// attempt may have landed: read the resource again before sending it again,
/// since a create sent with `If-None-Match: *` or an update gated on
/// `if_match` would then fail with a 412, a delete with a 404.
#[cfg(feature = "std")]
#[cfg_attr(docsrs, doc(cfg(feature = "std")))]
pub struct WebdavClientStd {
    http: HttpClientStd,
    /// What the requests address: the base URL, the `User-Agent`, the
    /// credential and the discovery caches.
    pub context: WebdavContext,
}

#[cfg(feature = "std")]
impl WebdavClient for WebdavClientStd {
    fn run<F, T, E>(&mut self, coroutine: F) -> Result<T, WebdavClientError>
    where
        F: Future<Output = Result<T, E>>,
        WebdavClientError: From<E>,
    {
        let coroutine = async { Ok::<_, HttpClientError>(coroutine.await) };

        match self.http.run(coroutine) {
            Ok(output) => Ok(output?),
            Err(err) => Err(WebdavClientError::Transport(Box::new(err))),
        }
    }

    fn context(&self) -> &WebdavContext {
        &self.context
    }

    fn context_mut(&mut self) -> &mut WebdavContext {
        &mut self.context
    }
}

#[cfg(feature = "std")]
impl WebdavClientStd {
    /// Builds a client addressing `base_url`, the DAV context root, sending
    /// `http_auth`, the whole `Authorization` header value, with every
    /// request when given. Its connections open with the TLS and the proxy of
    /// `opts` as the requests need them: nothing is sent yet.
    pub fn new(
        base_url: Url,
        http_auth: Option<SecretString>,
        opts: WebdavClientStdOptions,
    ) -> Self {
        Self::from_parts(WebdavContext::new(base_url, http_auth), opts)
    }

    /// Builds a client around a context already in hand, its discovery state
    /// included, skipping every discovery step it caches.
    pub fn from_parts(context: WebdavContext, opts: WebdavClientStdOptions) -> Self {
        let WebdavClientStdOptions {
            tls,
            proxy,
            read_timeout,
        } = opts;

        let alpn = tls.rustls.alpn.clone();
        let mut http = HttpClientStd::new(NetHost::new(tls, proxy));
        http.read_timeout = read_timeout;

        if !alpn.is_empty() {
            http.layer().alpn = alpn;
        }

        Self { http, context }
    }

    /// Default ALPN list for WebDAV TLS handshakes: `["http/1.1"]`.
    pub fn default_alpn() -> Vec<String> {
        HttpClientStd::default_alpn()
    }

    /// The HTTP client answering the requests: its layer (ALPN, head limit,
    /// probe) and its read timeout are the WebDAV client's.
    pub fn http(&mut self) -> &mut HttpClientStd {
        &mut self.http
    }
}

#[cfg(feature = "std")]
impl fmt::Debug for WebdavClientStd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebdavClientStd")
            .field("context", &self.context)
            .finish_non_exhaustive()
    }
}
