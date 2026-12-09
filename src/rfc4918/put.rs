//! # PUT
//!
//! Generic `PUT` coroutine (RFC 4918 §9.7).
//!
//! Sends a `PUT` against `path` with the caller-supplied body bytes and content
//! type. Stays byte-oriented: callers parse iCal/vCard upstream.
//!
//! Supports the optional `If-Match` and `If-None-Match` preconditions
//! (RFC 9110 §13.1) so callers can gate the write on a known ETag.
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "client")]
//! # fn main() {
//! use io_free::run::Run;
//! use io_webdav::{
//!     client::WebdavSession,
//!     rfc4918::put::{WebdavPutArgs, webdav_put},
//! };
//! # io_free::app! {
//! #     net: io_free_hosts::net::std;
//! #     env: io_free_hosts::env::std;
//! # }
//! # struct Config(std::sync::Arc<io_free_hosts::net::view::NetView>);
//! # impl AsRef<std::sync::Arc<io_free_hosts::net::view::NetView>> for Config {
//! #     fn as_ref(&self) -> &std::sync::Arc<io_free_hosts::net::view::NetView> {
//! #         &self.0
//! #     }
//! # }
//! # let config = Config(std::sync::Arc::new(Default::default()));
//! # let mut app = App::new(&config);
//!
//! let base_url = "https://dav.example.org/".parse().unwrap();
//! let mut session = WebdavSession::new(base_url, None);
//!
//! let put = app.run(|io| {
//!     session.run(io, async |http, base, auth, ua| {
//!         let args = WebdavPutArgs {
//!             base_url: base,
//!             http_auth: auth,
//!             user_agent: ua,
//!             path: "/dav/calendars/personal/event-1.ics",
//!             content_type: "text/calendar; charset=utf-8",
//!             body: b"BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n".to_vec(),
//!             if_match: None,
//!             if_none_match: Some("*"),
//!         };
//!
//!         webdav_put(http, args).await
//!     })
//! });
//!
//! println!("{:?}", put.unwrap().response.header("etag"));
//! # }
//! # #[cfg(not(feature = "client"))]
//! # fn main() {}
//! ```

use alloc::vec::Vec;

use io_free::{io::Io, vocab::Yields};
use io_http::coroutine::HttpSend;
use log::debug;
use secrecy::SecretString;
use url::Url;

use crate::rfc4918::{
    has_element,
    request::WebdavRequest,
    send::{WebdavSendError, WebdavSendOk, webdav_send},
};

/// Local name of the precondition a duplicate `UID` is refused with, spelled
/// `CALDAV:no-uid-conflict` (RFC 4791 §5.3.2) and `CARDDAV:no-uid-conflict`
/// (RFC 6352 §6.3.2).
const NO_UID_CONFLICT: &str = "no-uid-conflict";

/// Local name of the precondition RFC 6638 refuses a scheduling object
/// resource with when another one of the user, in any calendar, already
/// carries its `UID`: `CALDAV:unique-scheduling-object-resource`. Fastmail
/// refuses a duplicate event with it, in a 403.
const UNIQUE_SCHEDULING_OBJECT_RESOURCE: &str = "unique-scheduling-object-resource";

/// Build inputs for [`webdav_put`].
///
/// Uses a struct rather than positional arguments so callers can build the
/// request literal-style and skip the two optional precondition fields without
/// juggling positional `None`s.
#[derive(Clone, Debug)]
pub struct WebdavPutArgs<'a> {
    /// Base URL the request path is resolved against.
    pub base_url: &'a Url,
    /// The `Authorization` header value, the whole of it (`Basic ...` or
    /// `Bearer ...`), or `None` to send none.
    pub http_auth: Option<&'a SecretString>,
    /// Value emitted as the `User-Agent` header.
    pub user_agent: &'a str,
    /// Resource path to PUT to, relative to `base_url`.
    pub path: &'a str,
    /// MIME type emitted as the `Content-Type` header.
    pub content_type: &'a str,
    /// Raw request body bytes.
    pub body: Vec<u8>,
    /// Optional `If-Match` ETag (RFC 9110 §13.1.1).
    pub if_match: Option<&'a str>,
    /// Optional `If-None-Match` ETag (RFC 9110 §13.1.2).
    pub if_none_match: Option<&'a str>,
}

/// Runs a `PUT` built from `args`.
pub async fn webdav_put<V: Yields<HttpSend>>(
    io: Io<V>,
    args: WebdavPutArgs<'_>,
) -> Result<WebdavSendOk<Vec<u8>>, WebdavSendError> {
    let mut builder = WebdavRequest::put(args.base_url, args.http_auth, args.user_agent, args.path)
        .content_type(args.content_type);

    if let Some(etag) = args.if_match {
        builder = builder.if_match(etag);
    }

    if let Some(etag) = args.if_none_match {
        builder = builder.if_none_match(etag);
    }

    webdav_send(io, builder.body(args.body)).await
}

/// Turns a send failure saying the collection already holds the written `UID`
/// into [`WebdavSendError::DuplicateUid`], and leaves every other one alone.
///
/// RFC 4791 §5.3.2 and RFC 6352 §6.3.2 both give the refusal a name: a server
/// that will not hold two resources under one `UID` answers with the
/// `no-uid-conflict` precondition, and only recommends the 409 it wraps it in.
/// The precondition is therefore what is matched, exactly as
/// [`webdav_report`](crate::rfc4918::report::webdav_report) matches its own, a
/// 409 carrying none of it being any of the other conflicts a write meets. It
/// is read as an element rather than searched for as a substring, so a body
/// merely quoting the words is not one, and the namespace prefix is ignored,
/// which is how both flavours of the element reach the one variant. RFC 6638
/// widens the same refusal to every calendar of the user for a scheduling
/// object resource, under its own precondition, which is matched too.
pub(crate) fn duplicate_uid(err: WebdavSendError) -> WebdavSendError {
    let WebdavSendError::HttpStatus { status, body } = err else {
        return err;
    };

    if has_element(&body, &[NO_UID_CONFLICT, UNIQUE_SCHEDULING_OBJECT_RESOURCE]) {
        debug!("WebDAV collection already holds the written UID");
        return WebdavSendError::DuplicateUid { status, body };
    }

    WebdavSendError::HttpStatus { status, body }
}
