//! # REPORT
//!
//! Generic `REPORT` coroutine (RFC 3253 §3.6).
//!
//! Sends a `REPORT` against `path` with a caller-built query body (e.g. a
//! CalDAV `calendar-query` from
//! [`calendar_query_body`](crate::rfc4791::calendar::calendar_query_body)) and
//! parses the response into `M`: a
//! [`WebdavMultistatus`](crate::rfc4918::WebdavMultistatus), or a
//! [`WebdavMultistatusOf`] reading the properties into a serde type.
//!
//! [`WebdavMultistatusOf`]: crate::rfc4918::typed::WebdavMultistatusOf
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "client")]
//! # fn main() {
//! use io_free::run::Run;
//! use io_webdav::{
//!     client::WebdavSession,
//!     rfc4791::calendar::calendar_query_body,
//!     rfc4918::{GETETAG, WebdavMultistatus, report::webdav_report},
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
//! let body = calendar_query_body(&[GETETAG], "VEVENT");
//! let path = "/dav/calendars/personal/";
//! let report = app.run(|io| {
//!     session.run(io, async |http, base, auth, ua| {
//!         webdav_report::<WebdavMultistatus, _>(
//!             http, base, auth, ua,
//!             path, 1, body,
//!         )
//!         .await
//!     })
//! });
//! let multistatus = report.unwrap();
//!
//! for response in &multistatus.responses {
//!     println!("{}", response.href);
//! }
//! # }
//! # #[cfg(not(feature = "client"))]
//! # fn main() {}
//! ```

use alloc::vec::Vec;

use io_free::{io::Io, vocab::Yields};
use io_http::coroutine::HttpSend;
use log::{debug, trace};
use secrecy::SecretString;
use url::Url;

use crate::rfc4918::{
    WebdavMultistatusParse, body_text, has_element,
    request::WebdavRequest,
    send::{WebdavSendError, webdav_send},
};

/// Local name of the precondition refusing a report (RFC 3253 §3.6).
const SUPPORTED_REPORT: &str = "supported-report";

/// Runs a `REPORT` against `path` with the given `Depth` and query `body`,
/// and parses the multistatus body into `M`.
///
/// A refusal saying the server does not implement the report fails with
/// [`WebdavSendError::UnsupportedReport`].
pub async fn webdav_report<M: WebdavMultistatusParse, V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    path: &str,
    depth: u8,
    body: Vec<u8>,
) -> Result<M, WebdavSendError> {
    let request = WebdavRequest::report(base_url, http_auth, user_agent, path)
        .depth(depth)
        .content_type_xml()
        .body(body);

    let ok = webdav_send(io, request).await.map_err(unsupported_report)?;
    let xml = body_text(&ok.body);
    trace!("received multistatus body {xml}");
    Ok(M::parse(&xml)?)
}

/// Turns a send failure saying the server does not implement the report into
/// [`WebdavSendError::UnsupportedReport`], and leaves every other one alone.
///
/// RFC 3253 §3.6 gives the answer a name: a server that cannot run a report
/// answers with the `DAV:supported-report` precondition, whatever status it
/// wraps it in. The precondition is therefore what is matched, a permission
/// `403` carrying none of it and surfacing as the refusal it is. `405` and
/// `501` are taken on the status alone, both meaning the request was never
/// going to run.
fn unsupported_report(err: WebdavSendError) -> WebdavSendError {
    let WebdavSendError::HttpStatus { status, body } = err else {
        return err;
    };

    if matches!(status, 405 | 501) || has_element(&body, &[SUPPORTED_REPORT]) {
        debug!("WebDAV server does not implement the report");
        return WebdavSendError::UnsupportedReport { status, body };
    }

    WebdavSendError::HttpStatus { status, body }
}
