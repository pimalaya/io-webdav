//! # Bindings run by hand
//!
//! The harness of the unit tests of the bindings: a capability resumed in
//! the test's thread over a server that answers written responses, one per
//! request.

extern crate std;

use core::{future::Future, pin::pin};

use alloc::{
    collections::VecDeque,
    format,
    string::{String, ToString},
    vec::Vec,
};

use std::{cell::RefCell, thread_local};

use io_free::{
    buffer::{Handle, ReadBuffer},
    io::Io,
    pump::{Pump, PumpState},
    vocab,
};
use io_net::{NetAnswer, NetError, NetOutput, NetYield, connect::NetConnectTo};
use io_pim::{
    error::{PimError, Result},
    sync::{PimSyncBodyChunk, PimSyncBodyEnd, PimSyncBodyStart},
};
use io_random::RandomBytes;

vocab! {
    Hand, HandYield, HandOutput {
        Net(group io_net::net_group),
        Random(RandomBytes),
        Start(PimSyncBodyStart),
        Chunk(PimSyncBodyChunk),
        End(PimSyncBodyEnd),
    }
}

/// The token of the capabilities under test.
pub(crate) const IO: Io<Hand> = Io::new();

/// What a run by hand gave.
pub(crate) struct Ran<T> {
    /// The output of the coroutine.
    pub output: T,
    /// Each request sent, whole.
    pub requests: Vec<String>,
    /// Each connection asked.
    pub connects: Vec<NetConnectTo>,
    /// How many connections were closed.
    pub closed: usize,
    /// Each body handed over, `id: contents @revision`.
    pub bodies: Vec<String>,
}

impl<T> Ran<Result<T>> {
    /// The error of a capability expected to fail.
    pub(crate) fn err(self) -> PimError {
        match self.output {
            Ok(_) => panic!("expected a failure"),
            Err(err) => err,
        }
    }

    /// The output of a capability expected to succeed.
    pub(crate) fn ok(self) -> T {
        match self.output {
            Ok(output) => output,
            Err(err) => panic!("{err}: {:?}", err.sources),
        }
    }
}

impl<T> Ran<T> {
    /// The method and the target of each request sent.
    pub(crate) fn lines(&self) -> Vec<String> {
        let line = |request: &String| {
            let line = request.lines().next().unwrap_or_default();
            line.trim_end_matches(" HTTP/1.1").to_string()
        };
        self.requests.iter().map(line).collect()
    }

    /// The value of the header `name` of the request at `index`.
    pub(crate) fn header(&self, index: usize, name: &str) -> Option<&str> {
        let head = self.requests[index].split("\r\n\r\n").next()?;
        head.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case(name).then_some(value.trim())
        })
    }
}

/// Runs `coroutine`, each request sent answered the next of `responses`,
/// the random bytes all `0xff`. An idle connection probed is still open.
pub(crate) fn hand<F: Future>(responses: &[Vec<u8>], coroutine: F) -> Ran<F::Output> {
    let coroutine = pin!(coroutine);
    let mut buffer = ReadBuffer::new(1024, 64 * 1024);
    let mut pump = Pump::<Hand, _, _>::new(coroutine, &mut buffer);
    let mut responses = VecDeque::from_iter(responses.iter());
    let mut requests = Vec::new();
    let mut written = Vec::new();
    let mut connects = Vec::new();
    let mut closed = 0;
    let mut bodies: Vec<String> = Vec::new();

    let output = loop {
        let (request, mut answer) = match pump.resume() {
            PumpState::Yielded { request, answer } => (request, answer),
            PumpState::Complete(output) => break output,
        };

        match request {
            HandYield::Net(NetYield::Connect(to)) => {
                connects.push(to);
                answer.reply(HandOutput::Net(NetOutput::Connect(Ok(Handle(0)))));
            }
            HandYield::Net(NetYield::Write(params)) => {
                written.extend_from_slice(&params.bytes);
                answer.reply(HandOutput::Net(NetOutput::Write(Ok(()))));
            }
            HandYield::Net(NetYield::Read(params)) if params.timeout.is_some() => {
                answer.reply(HandOutput::Net(NetOutput::Read(Err(NetError::TimedOut))));
            }
            HandYield::Net(NetYield::Read(params)) => {
                let request = core::mem::take(&mut written);
                requests.push(String::from_utf8(request).unwrap());
                let response = responses.pop_front().expect("one request too many");
                let spare = answer.spare(params.handle).expect("read buffer full");
                spare[..response.len()].copy_from_slice(response);
                answer.filled(params.handle, response.len());
            }
            HandYield::Net(NetYield::Close(_)) => {
                closed += 1;
                answer.reply(HandOutput::Net(NetOutput::Close(Ok(()))));
            }
            HandYield::Random(len) => {
                answer.reply(HandOutput::Random(Ok(alloc::vec![0xff; len])));
            }
            HandYield::Start(id) => {
                bodies.push(format!("{id}: "));
                answer.reply(HandOutput::Start(Ok(())));
            }
            HandYield::Chunk(bytes) => {
                let chunk = str::from_utf8(&bytes).unwrap();
                bodies.last_mut().unwrap().push_str(chunk);
                answer.reply(HandOutput::Chunk(Ok(())));
            }
            HandYield::End(revision) => {
                let revision = revision.unwrap_or_default();
                let body = bodies.last_mut().unwrap();
                body.push_str(&format!(" @{revision}"));
                answer.reply(HandOutput::End(Ok(())));
            }
            _ => panic!("a binding asks no other request"),
        }
    };

    assert!(responses.is_empty(), "{} never asked", responses.len());
    Ran {
        output,
        requests,
        connects,
        closed,
        bodies,
    }
}

/// A response of `status` with the extra header lines and the body.
pub(crate) fn response(status: &str, headers: &str, body: &str) -> Vec<u8> {
    let len = body.len();
    format!("HTTP/1.1 {status}\r\n{headers}Content-Length: {len}\r\n\r\n{body}").into_bytes()
}

/// A 207 of the given `response` elements, the prefix `c` that of CardDAV,
/// `l` that of CalDAV and `a` that of the colour of a calendar.
pub(crate) fn multistatus(responses: &str) -> Vec<u8> {
    let body = format!(
        r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:carddav" xmlns:l="urn:ietf:params:xml:ns:caldav" xmlns:a="http://apple.com/ns/ical/">{responses}</d:multistatus>"#
    );
    response("207 Multi-Status", "", &body)
}

/// The response element of `href` with the properties given, found.
pub(crate) fn found(href: &str, props: &str) -> String {
    format!(
        "<d:response><d:href>{href}</d:href><d:propstat><d:prop>{props}</d:prop>\
         <d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"
    )
}

thread_local! {
    static WARNED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Keeps `warning` for [`warned`].
pub(crate) fn warn(warning: &str) {
    WARNED.with_borrow_mut(|warned| warned.push(warning.to_string()));
}

/// The warnings kept since the last call.
pub(crate) fn warned() -> Vec<String> {
    WARNED.take()
}
