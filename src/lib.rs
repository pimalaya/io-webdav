#![no_std]
#![cfg_attr(docsrs, feature(doc_cfg))]
#![deny(missing_docs)]

//! # io-webdav
//!
//! I/O-free WebDAV, CalDAV and CardDAV client coroutines on
//! [io-free](https://github.com/pimalaya/io-free): every request is a plain
//! `async fn` asking io-http's `HttpSend` of its host instead of performing
//! I/O itself (the request goes up, an owned response comes back). Who
//! answers it is the application's choice: io-http's layer over io-free's
//! network requests, one connection per origin, or an HTTP stack of its own.
//! The `std` feature ships a ready-made blocking client for callers who just
//! want a working one.
//!
//! Every request goes up with the default network profile: a host serving
//! several backends, each with its own network settings, sets the profile of
//! the backend whose coroutine it runs on each request it answers. A redirect
//! comes back as its 3xx response: the discovery coroutines ask the host to
//! decide one, proposing to stop, every other coroutine fails on it.
//!
//! ## Features
//!
//! The vocabulary (namespaces, properties, hrefs and ids, the multistatus
//! parsers and the request body builders) is always compiled. `client`, on by
//! default, adds the coroutines and the client trait pair, with io-free,
//! io-http's `client` feature and secrecy. `server` adds the `server` module:
//! request body and header parsers plus multistatus and error body writers,
//! for a server that owns its HTTP stack. `std`, on by default, adds the
//! blocking client on pimalaya-stream's network host; it picks no TLS
//! provider, the application enables one on pimalaya-stream.
//!
//! ## Layout: one folder per RFC
//!
//! The source tree mirrors how the WebDAV specifications are split, one
//! module per RFC. [`rfc4918`] implements the WebDAV core: the PROPFIND,
//! PROPPATCH, MKCOL, COPY, MOVE, DELETE, GET, PUT, OPTIONS and REPORT
//! requests.
//!
//! Next to them it carries the multistatus response parsers and the send
//! coroutine every higher request builds on. A multistatus reads either
//! vocabulary-agnostic or into a serde type of the caller
//! ([`rfc4918::typed`]), over a scanner built for the XML WebDAV servers send,
//! which probes short spans 16 bytes at a time with the SSE2 or NEON compares
//! of the build.
//!
//! [`rfc4791`] covers CalDAV (calendar collections and items) and
//! [`rfc6352`] CardDAV (address book collections and cards). The two are
//! deliberately twins, same verbs under the same shapes, home-set discovery
//! and batch multiget and ETag-only enumeration included.
//!
//! [`rfc5397`] discovers the current user principal, the entry point of the
//! discovery flow. [`rfc6578`] adds collection synchronization, the
//! sync-collection REPORT and its tokens, protocol-neutral so both layers
//! use it, plus the PROPFIND enumeration for a server implementing none.
//!
//! Two modules span the RFC modules and therefore live at the crate root.
//! The optional [`client`] module (`client` feature) holds the
//! `WebdavClient` and `WebdavClientAsync` trait pair, every method a default
//! over one `run` an application implements on its own host, its error in
//! `client::error` and, under `std`, `client::std::WebdavClientStd` over
//! io-http's `HttpClientStd`. The optional `server` module (`server`
//! feature) is the server side, without a session.
//!
//! ## The coroutines
//!
//! Every coroutine is an `async fn` bounded by the requests it asks:
//! `Yields<HttpSend>`, plus `Yields<HttpRedirectDecide>` for the discovery
//! coroutines, so it runs over any vocabulary holding them: io-http's `Http`
//! for a host speaking HTTP only, or an application's own. Every request goes
//! through [`webdav_send`], the discovery ones through
//! [`webdav_follow_redirects`].
//!
//! [`webdav_send`]: rfc4918::send::webdav_send
//! [`webdav_follow_redirects`]: rfc4918::follow_redirects::webdav_follow_redirects
//!
//! ## Conventions
//!
//! The crate is no_std with alloc. std only enters behind the `std` feature.
//! Every public item carries the bare `Webdav` prefix, the protocol not being
//! version-scoped, or the `Caldav` and `Carddav` prefixes of its layer.
//! Logging follows the library rules: state changes at debug level, in-process
//! steps and data dumps at trace level. A request body is never logged, at
//! any level; a response body is traced whole, the multistatus a `PROPFIND`, a
//! `PROPPATCH` or a `REPORT` answers, the calendar and address data a `REPORT`
//! returns included, so a trace log holds the user's events and contacts. A
//! URL, an href a server answered included, is logged and shown in an error
//! through io-http's `HttpUrlLog`, its userinfo and its query values
//! redacted. An error says its own level only: the error it wraps is its
//! `source()`, so a caller prints the whole cause by walking the chain.
//!
//! The crate stays byte-oriented. An iCalendar or vCard payload is carried as
//! raw bytes in both directions, the parse belonging to ical and vcard
//! upstream, so neither is a dependency here. A REPORT returns the whole text
//! of `calendar-data` or `address-data`, untrimmed: it is the object itself.
//!
//! A coroutine joins the ids it is given, percent-encoding the bytes a path
//! segment cannot hold raw. A listing decodes the segment it reads an id from
//! only when that encoding gives the segment back, keeping it as served
//! otherwise, so an id round-trips through create, list and address.
//! [`rfc4918::check_collection_id`] and [`rfc4918::check_resource_id`] refuse
//! one addressing another resource, and the client runs them first.
//!
//! Beside its id, every listed, fetched or written resource carries its href
//! as served, percent-encoding kept: the key for a store keeping the server's
//! spelling, two spellings decoding to one id.
//!
//! The living spec and the development history are in the cairn/ folder, and
//! the crate's own conventions and test matrix are in CONTRIBUTING.md.

extern crate alloc;
#[cfg(feature = "std")]
extern crate std;

#[cfg(feature = "client")]
#[cfg_attr(docsrs, doc(cfg(feature = "client")))]
pub mod client;
pub mod rfc4791;
pub mod rfc4918;
#[cfg(feature = "client")]
pub mod rfc5397;
pub mod rfc6352;
#[cfg(feature = "client")]
pub mod rfc6578;
#[cfg(feature = "server")]
pub mod server;
