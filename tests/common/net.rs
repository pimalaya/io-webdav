//! # Wire net module
//!
//! [`NetWire`], a net module for test catalogues: every connection opens
//! on [`HANDLE`] unless refused, every write is kept unless failed, and
//! each read hands the next canned [`Read`], the end of the stream once
//! none is left.

use std::collections::VecDeque;

use io_free::{
    app::{self, Serve, ServeAsync},
    buffer::HostBuffers,
    net::{
        Handle, Net, NetClose, NetError, NetIo, NetRead, NetWrite, NetYield,
        connect::{NetConnect, NetConnectTo},
        tls::NetTlsUpgrade,
    },
    pump::Answer,
    slot,
    vocab::Yields,
};

/// The handle every connection gets.
pub const HANDLE: Handle = Handle(0);

/// What a scripted network read hands the layer.
pub enum Read {
    /// These bytes, whole.
    Bytes(Vec<u8>),
    /// This failure.
    Fail(NetError),
}

/// The reads left, and what the module saw.
#[derive(Default)]
pub struct NetWire {
    /// The reads still to hand, in order; past them every read is the end
    /// of the stream.
    pub reads: VecDeque<Read>,
    /// The bytes written, every request in order.
    pub written: Vec<u8>,
    /// How many connections were asked, refused ones included.
    pub connects: usize,
    /// Every connection asked, refused ones included.
    pub connected: Vec<NetConnectTo>,
    /// How many connections the module opens before refusing the next
    /// ones, `None` opening every one.
    pub max_connects: Option<usize>,
    /// How many of the next writes fail as on a socket the peer reset.
    pub write_fails: usize,
}

impl NetWire {
    /// The bytes written so far, lowercased, for case-insensitive
    /// assertions.
    pub fn written_lowercase(&self) -> String {
        String::from_utf8_lossy(&self.written).to_lowercase()
    }
}

impl app::Module<'_> for NetWire {
    type Vocab = Net;
    type View = ();

    fn new((): ()) -> Self {
        Self::default()
    }
}

impl<V: NetIo> Serve<Net, V> for NetWire {
    fn serve<B: HostBuffers>(&mut self, ask: NetYield, mut answer: Answer<'_, V, B>) {
        match ask {
            NetYield::Connect(to) => {
                self.connects += 1;
                self.connected.push(to);

                if self.max_connects.is_some_and(|max| self.connects > max) {
                    return answer.fail::<NetConnect>(refused("connection refused"));
                }

                answer.reply(<V as Yields<NetConnect>>::reply(Ok(HANDLE)));
            }
            NetYield::TlsUpgrade(_) => {
                answer.reply(<V as Yields<NetTlsUpgrade>>::reply(Ok(())));
            }
            NetYield::Write(params) => {
                if self.write_fails > 0 {
                    self.write_fails -= 1;
                    return answer.fail::<NetWrite>(refused("connection reset"));
                }

                self.written.extend_from_slice(&params.bytes);
                answer.reply(<V as Yields<NetWrite>>::reply(Ok(())));
            }
            NetYield::Close(handle) => {
                answer.buffers().remove(handle);
                answer.reply(<V as Yields<NetClose>>::reply(Ok(())));
            }
            NetYield::Read(params) => {
                let handle = params.handle;

                let bytes = match self.reads.pop_front() {
                    Some(Read::Bytes(bytes)) => bytes,
                    Some(Read::Fail(err)) => return answer.fail::<NetRead>(err),
                    None => Vec::new(),
                };

                let mut rest = bytes.as_slice();

                loop {
                    let spare = answer.spare(handle).expect("read buffer full");
                    let n = spare.len().min(rest.len());
                    spare[..n].copy_from_slice(&rest[..n]);
                    rest = &rest[n..];

                    if rest.is_empty() {
                        break answer.filled(handle, n);
                    }

                    answer.buffers().filled(handle, n);
                }
            }
            #[allow(unreachable_patterns)]
            _ => panic!("unexpected network request"),
        }
    }
}

impl<V: NetIo> ServeAsync<Net, V> for NetWire {
    async fn serve<B: HostBuffers>(&mut self, ask: NetYield, answer: Answer<'_, V, B>) {
        Serve::serve(self, ask, answer)
    }
}

/// A network failure of the peer's, `reason` its message.
pub fn refused(reason: &'static str) -> NetError {
    NetError::failed(std::io::Error::other(reason))
}

/// The module a test catalogue reads.
pub type Module<'a> = NetWire;

/// Its slot.
pub type Slot = slot::Net;
