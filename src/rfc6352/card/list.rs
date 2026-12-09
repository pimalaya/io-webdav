//! # List cards
//!
//! `list-cards` coroutine: REPORT `addressbook-query` against an addressbook
//! collection, filtered and capped by [`CarddavCardListOptions`].
//!
//! Stays byte-oriented: the vCard payload is returned as raw bytes and parsed
//! upstream (vcard).
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "client")]
//! # fn main() {
//! use io_free::run::Run;
//! use io_webdav::{
//!     client::WebdavSession,
//!     rfc6352::card::list::carddav_card_list,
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
//! let addressbook = "/dav/addressbooks/alice/family/";
//! let opts = Default::default();
//! let list = app.run(|io| {
//!     session.run(io, async |http, base, auth, ua| {
//!         carddav_card_list(http, base, auth, ua, addressbook, &opts).await
//!     })
//! });
//! println!("{} cards", list.unwrap().cards.len());
//! # }
//! # #[cfg(not(feature = "client"))]
//! # fn main() {}
//! ```

use core::num::NonZeroU32;

use alloc::{collections::BTreeSet, vec::Vec};

use io_free::{io::Io, vocab::Yields};
use io_http::coroutine::HttpSend;
use log::debug;
use secrecy::SecretString;
use url::Url;

use crate::{
    rfc4918::{
        has_element,
        report::webdav_report,
        send::WebdavSendError,
        typed::{WebdavMultistatusOf, WebdavUnreadableEntry},
    },
    rfc6352::{
        addressbook::addressbook_query_body,
        card::{CARD_PROPS, CarddavCardEntry, CarddavCardProps, card_from_response},
        filter::CarddavFilter,
    },
};

/// Local name of the precondition refusing a property, parameter or match
/// type (RFC 6352 §8.6).
const SUPPORTED_FILTER: &str = "supported-filter";

/// Local name of the precondition refusing a collation (RFC 6352 §8.6).
const SUPPORTED_COLLATION: &str = "supported-collation";

/// Options for [`carddav_card_list`].
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CarddavCardListOptions {
    /// The query filter, matching every card by default.
    pub filter: CarddavFilter,
    /// The most cards the server should return (RFC 6352 §8.6.1).
    pub limit: Option<NonZeroU32>,
}

/// Successful terminal output of [`carddav_card_list`].
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CarddavCardListOk {
    /// The matching cards.
    pub cards: BTreeSet<CarddavCardEntry>,
    /// Whether the server truncated the result with a 507 row (RFC 6352
    /// §8.6.1), in which case [`cards`](Self::cards) is not every match.
    ///
    /// The row names the collection itself, which the self-entry skip would
    /// otherwise discard, so a partial listing would read as complete.
    pub truncated: bool,
    /// The cards that came without their data, in the order met.
    pub unreadable: Vec<WebdavUnreadableEntry>,
}

/// Lists the cards inside the addressbook `addressbook_path` matching
/// `opts`, with a REPORT `addressbook-query`.
///
/// A refusal saying the server cannot evaluate the filter fails with
/// [`WebdavSendError::UnsupportedFilter`].
pub async fn carddav_card_list<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    addressbook_path: &str,
    opts: &CarddavCardListOptions,
) -> Result<CarddavCardListOk, WebdavSendError> {
    let body = addressbook_query_body(CARD_PROPS, &opts.filter, opts.limit);
    let report = webdav_report(
        io,
        base_url,
        http_auth,
        user_agent,
        addressbook_path,
        1,
        body,
    );
    let multistatus: WebdavMultistatusOf<CarddavCardProps> =
        report.await.map_err(unsupported_filter)?;

    let truncated = multistatus
        .responses
        .iter()
        .any(|entry| entry.status == Some(507));

    let mut cards = BTreeSet::new();
    let mut unreadable = Vec::new();

    for response in multistatus.responses {
        match card_from_response(response) {
            Some(Ok(card)) => {
                cards.insert(card);
            }
            Some(Err(entry)) => unreadable.push(entry),
            None => {}
        }
    }

    Ok(CarddavCardListOk {
        cards,
        truncated,
        unreadable,
    })
}

/// Turns a send failure saying the server cannot evaluate the filter into
/// [`WebdavSendError::UnsupportedFilter`], and leaves every other one alone.
///
/// RFC 6352 §8.6 names both refusals as preconditions and recommends no
/// status, so the element is what is matched.
fn unsupported_filter(err: WebdavSendError) -> WebdavSendError {
    let WebdavSendError::HttpStatus { status, body } = err else {
        return err;
    };

    if has_element(&body, &[SUPPORTED_FILTER, SUPPORTED_COLLATION]) {
        debug!("WebDAV server does not support the query filter");
        return WebdavSendError::UnsupportedFilter { status, body };
    }

    WebdavSendError::HttpStatus { status, body }
}
