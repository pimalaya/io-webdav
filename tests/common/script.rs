//! # Scripted hosts
//!
//! Scripted hosts for the integration tests, of the shape every HTTP crate of
//! the family shares.
//!
//! [`script`] answers each HTTP request the coroutine asks with the next
//! canned reply, of the same kind, and keeps it for the test to look at.
//! [`Wire`] runs coroutines inside io-http's layer on a test catalogue
//! whose net module hands canned response bytes, so that a test scripts a
//! server's answer as it comes on the wire and reads the request bytes
//! the layer wrote.

#![allow(dead_code)]

use std::{
    future::Future,
    ops::{Deref, DerefMut},
    pin::pin,
};

use io_free::{
    buffer::{ReadBuffer, ReadBuffers},
    pump::{Pump, PumpState},
    run::Run as _,
};
use io_http::{
    coroutine::{
        Http, HttpOutput, HttpRedirectDecideParams, HttpRedirectDecision, HttpSendError, HttpYield,
    },
    layer::{HttpLayer, http_layer},
    rfc9110::{request::HttpRequest, response::HttpResponse, status::HttpStatusCode},
};

use crate::common::{
    blocking,
    net::{NetWire, Read},
};

/// What a scripted run gave.
pub struct Run<T> {
    /// The output of the coroutine.
    pub output: T,
    /// The requests the coroutine asked, in order.
    pub asked: Vec<HttpYield>,
}

impl<T> Run<T> {
    /// The requests sent with `HttpSend` or `HttpStreamOpen`, in order.
    pub fn requests(&self) -> Vec<&HttpRequest> {
        self.asked
            .iter()
            .filter_map(|ask| match ask {
                HttpYield::Send(params) | HttpYield::StreamOpen(params) => Some(&params.request),
                _ => None,
            })
            .collect()
    }

    /// The redirects the coroutine asked the host to decide, in order.
    pub fn decides(&self) -> Vec<&HttpRedirectDecideParams> {
        self.asked
            .iter()
            .filter_map(|ask| match ask {
                HttpYield::RedirectDecide(params) => Some(params),
                _ => None,
            })
            .collect()
    }

    /// The wire bytes of the one request sent, as HTTP/1.1 writes them.
    pub fn wire(&self) -> String {
        let requests = self.requests();
        assert_eq!(requests.len(), 1, "expected one request");
        wire(requests[0])
    }
}

/// Runs `coroutine` against `replies`, each request answered with the next
/// reply, of its kind, then checks every reply was asked.
///
/// A `RedirectDecide` whose next reply is of another kind is answered with
/// what the coroutine proposed, as io-http's layer answers it, the reply left
/// for the next request: a test scripts a host's decision with a
/// `RedirectDecide` reply only when it decides otherwise.
pub fn script<F: Future>(coroutine: F, replies: Vec<HttpOutput<'static>>) -> Run<F::Output> {
    let coroutine = pin!(coroutine);
    let mut pump = Pump::<Http, _, _>::new(coroutine, ReadBuffer::new(1, 1));
    let mut replies = replies.into_iter().peekable();
    let mut asked = Vec::new();

    let output = loop {
        match pump.resume() {
            PumpState::Yielded { request, answer } => {
                let reply = match (&request, replies.peek()) {
                    (HttpYield::RedirectDecide(_), Some(HttpOutput::RedirectDecide(_))) => {
                        replies.next()
                    }
                    (HttpYield::RedirectDecide(params), _) => {
                        Some(HttpOutput::RedirectDecide(params.proposed))
                    }
                    _ => replies.next(),
                };

                let reply = match (&request, reply) {
                    (HttpYield::Send(_), Some(reply @ HttpOutput::Send(_)))
                    | (HttpYield::StreamOpen(_), Some(reply @ HttpOutput::StreamOpen(_)))
                    | (HttpYield::StreamRead(_), Some(reply @ HttpOutput::StreamRead(_)))
                    | (HttpYield::StreamClose(_), Some(reply @ HttpOutput::StreamClose(_)))
                    | (HttpYield::RedirectDecide(_), Some(reply @ HttpOutput::RedirectDecide(_))) => {
                        reply
                    }
                    (ask, reply) => panic!("expected {}, got {}", kind(reply.as_ref()), name(ask)),
                };

                asked.push(request);
                answer.reply(reply);
            }
            PumpState::Complete(output) => break output,
        }
    };

    let left = replies.count();
    assert_eq!(left, 0, "{left} replies never asked");

    Run { output, asked }
}

/// A reply to `HttpSend`: a response of `status` carrying `body`.
pub fn send(status: u16, body: &[u8]) -> HttpOutput<'static> {
    HttpOutput::Send(Ok(response(status, &[], body)))
}

/// A reply to `HttpSend`: a 200 carrying `body`.
pub fn ok(body: &[u8]) -> HttpOutput<'static> {
    send(200, body)
}

/// A reply to `HttpSend`: a response of `status` carrying `headers` and no
/// body.
pub fn send_with(status: u16, headers: &[(&str, &str)]) -> HttpOutput<'static> {
    HttpOutput::Send(Ok(response(status, headers, b"")))
}

/// A reply to `HttpSend`: the host failed it.
pub fn fail(err: HttpSendError) -> HttpOutput<'static> {
    HttpOutput::Send(Err(err))
}

/// A reply to `HttpRedirectDecide`: the host decided `decision`.
pub fn decide(decision: HttpRedirectDecision) -> HttpOutput<'static> {
    HttpOutput::RedirectDecide(decision)
}

/// A response of `status` carrying `headers` and `body`.
pub fn response(status: u16, headers: &[(&str, &str)], body: &[u8]) -> HttpResponse {
    HttpResponse {
        status: HttpStatusCode(status),
        version: "HTTP/1.1".into(),
        headers: headers
            .iter()
            .map(|(name, value)| (name.to_lowercase(), String::from(*value)))
            .collect(),
        body: body.to_vec(),
    }
}

/// The wire bytes of `request`, as HTTP/1.1 writes them.
pub fn wire(request: &HttpRequest) -> String {
    let bytes = request.to_http_11_vec().expect("serialisable request");
    String::from_utf8(bytes).expect("UTF-8 request")
}

fn name(ask: &HttpYield) -> String {
    match ask {
        HttpYield::Send(params) => format!("Send({:?})", params.request),
        HttpYield::StreamOpen(params) => format!("StreamOpen({:?})", params.request),
        HttpYield::StreamRead(stream) => format!("StreamRead({stream:?})"),
        HttpYield::StreamClose(stream) => format!("StreamClose({stream:?})"),
        HttpYield::RedirectDecide(params) => format!("RedirectDecide({params:?})"),
    }
}

fn kind(reply: Option<&HttpOutput<'static>>) -> &'static str {
    match reply {
        Some(HttpOutput::Send(_)) => "Send",
        Some(HttpOutput::StreamOpen(_)) => "StreamOpen",
        Some(HttpOutput::StreamRead(_)) => "StreamRead",
        Some(HttpOutput::StreamClose(_)) => "StreamClose",
        Some(HttpOutput::RedirectDecide(_)) => "RedirectDecide",
        _ => "nothing",
    }
}

/// A blocking catalogue over [`NetWire`] running coroutines inside
/// io-http's layer, the module reached through `Deref`.
///
/// The catalogue and the layer outlive each run, as an application's do, so
/// that a connection a response left alive serves the next request. The
/// layer probes no idle connection: a closed one is found by the request
/// sent on it.
pub struct Wire {
    /// The catalogue answering the layer's network requests.
    pub app: blocking::App<'static>,
    layer: HttpLayer,
}

impl Wire {
    /// A catalogue handing `reads`, each a response's bytes, in order.
    pub fn new(reads: impl IntoIterator<Item = Vec<u8>>) -> Self {
        Self::steps(reads.into_iter().map(Read::Bytes))
    }

    /// A catalogue handing `reads` in order.
    pub fn steps(reads: impl IntoIterator<Item = Read>) -> Self {
        let mut layer = HttpLayer::default();
        layer.probe = false;

        Self {
            app: app(reads),
            layer,
        }
    }

    /// Runs `coroutine` over [`Http`] inside io-http's layer, answering its
    /// network requests with the next reads.
    pub fn run<F: Future>(&mut self, coroutine: F) -> F::Output {
        let layer = &mut self.layer;

        self.app.run(|io| async move {
            let inner = pin!(coroutine);
            http_layer(io, inner, layer).await
        })
    }
}

impl Deref for Wire {
    type Target = NetWire;

    fn deref(&self) -> &NetWire {
        &self.app.modules.net
    }
}

impl DerefMut for Wire {
    fn deref_mut(&mut self) -> &mut NetWire {
        &mut self.app.modules.net
    }
}

/// A blocking catalogue whose net module hands `reads` in order.
pub fn app(reads: impl IntoIterator<Item = Read>) -> blocking::App<'static> {
    let mut app = blocking::App::new(&());
    app.buffers = ReadBuffers::new(64, 64 * 1024 * 1024);
    app.modules.net.reads.extend(reads);
    app
}

/// Runs `coroutine` inside io-http's layer against the one response `reply`,
/// as it comes on the wire; gives the request bytes written, lowercased for
/// case-insensitive assertions, and the output.
pub fn exchange<F: Future>(coroutine: F, reply: &[u8]) -> (String, F::Output) {
    let mut wire = Wire::new([reply.to_vec()]);
    let output = wire.run(coroutine);
    (wire.written_lowercase(), output)
}

/// The request `coroutine` sends first, the coroutine dropped there.
pub fn request<F: Future>(coroutine: F) -> HttpRequest {
    let coroutine = pin!(coroutine);
    let mut pump = Pump::<Http, _, _>::new(coroutine, ReadBuffer::new(1, 1));

    match pump.resume() {
        PumpState::Yielded {
            request: HttpYield::Send(params) | HttpYield::StreamOpen(params),
            ..
        } => params.request,
        PumpState::Yielded { request, .. } => panic!("expected a request, got {}", name(&request)),
        PumpState::Complete(_) => panic!("expected a request, got the output"),
    }
}

/// The wire bytes of the request `coroutine` sends first.
pub fn request_bytes<F: Future>(coroutine: F) -> Vec<u8> {
    wire(&request(coroutine)).into_bytes()
}
