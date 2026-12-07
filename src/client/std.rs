//! # WebDAV std client
//!
//! [`WebdavClientStd`], the blocking implementation of the client traits:
//! io-http's [`HttpClientStd`], an `HttpLayer` keeping one connection per
//! origin over pimalaya-stream's [`NetHost`], plus the [`WebdavContext`].

use core::{fmt, future::Future, time::Duration};

use alloc::{boxed::Box, string::String, vec::Vec};

use io_http::client::{HTTP_READ_TIMEOUT, HttpClient, HttpClientError, HttpClientStd};
use pimalaya_stream::{net::NetHost, proxy::Proxy, tls::Tls};
use secrecy::SecretString;
use url::Url;

use crate::client::{WebdavClient, WebdavContext, error::WebdavClientError};

/// Optional settings for [`WebdavClientStd`].
///
/// The default uses the TLS backend default, resolves the proxy from the
/// environment and waits [`HTTP_READ_TIMEOUT`] for a read.
#[derive(Clone, Debug)]
pub struct WebdavClientOptions {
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

impl Default for WebdavClientOptions {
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
pub struct WebdavClientStd {
    http: HttpClientStd,
    /// What the requests address: the base URL, the `User-Agent`, the
    /// credential and the discovery caches.
    pub context: WebdavContext,
}

impl WebdavClientStd {
    /// Builds a client addressing `base_url`, the DAV context root, sending
    /// `http_auth`, the whole `Authorization` header value, with every
    /// request when given. Its connections open with the TLS and the proxy of
    /// `opts` as the requests need them: nothing is sent yet.
    pub fn new(base_url: Url, http_auth: Option<SecretString>, opts: WebdavClientOptions) -> Self {
        Self::from_parts(WebdavContext::new(base_url, http_auth), opts)
    }

    /// Builds a client around a context already in hand, its discovery state
    /// included, skipping every discovery step it caches.
    pub fn from_parts(context: WebdavContext, opts: WebdavClientOptions) -> Self {
        let WebdavClientOptions {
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

impl fmt::Debug for WebdavClientStd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebdavClientStd")
            .field("context", &self.context)
            .finish_non_exhaustive()
    }
}
