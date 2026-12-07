//! # Multiget cards
//!
//! `multiget-cards` coroutine: REPORT `addressbook-multiget` against an
//! addressbook collection (RFC 6352 §8.7).
//!
//! Fetches a batch of card bodies by resource name in a single round-trip,
//! instead of one GET per card. Stays byte-oriented: the vCard payload is
//! returned as raw bytes.
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "std")]
//! # fn main() {
//! use io_webdav::{
//!     client::{IO, WebdavClient, std::WebdavClientStd},
//!     rfc6352::card::multiget::carddav_card_multiget,
//! };
//! use url::Url;
//!
//! let base_url: Url = "https://dav.example.org/".parse().unwrap();
//! let opts = Default::default();
//! let mut client = WebdavClientStd::new(base_url.clone(), None, opts);
//!
//! let addressbook = "/dav/addressbooks/alice/family/";
//! let ids = ["card-1.vcf", "card-2.vcf"];
//! let multiget = carddav_card_multiget(
//!     IO, &base_url, None, "io-webdav", addressbook, &ids,
//! );
//! println!("{} cards", client.run(multiget).unwrap().cards.len());
//! # }
//! # #[cfg(not(feature = "std"))]
//! # fn main() {}
//! ```

use alloc::{string::String, vec::Vec};

use io_free::{io::Io, vocab::Yields};
use io_http::coroutine::HttpSend;
use secrecy::SecretString;
use url::Url;

use crate::{
    rfc4918::{
        report::webdav_report,
        send::WebdavSendError,
        typed::{WebdavMultistatusOf, WebdavUnreadableEntry},
    },
    rfc6352::{
        addressbook::addressbook_multiget_body,
        card::{CARD_PROPS, CarddavCardEntry, CarddavCardProps, card_from_response, join_path},
    },
};

/// Successful terminal output of [`carddav_card_multiget`].
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CarddavCardMultigetOk {
    /// The fetched cards, in the order met.
    pub cards: Vec<CarddavCardEntry>,
    /// The cards that came without their data (a 404 for a missing id), in
    /// the order met.
    pub unreadable: Vec<WebdavUnreadableEntry>,
}

/// Batch-fetches the cards `ids` (resource ids, as a listing returns
/// them) inside `addressbook_path` with a REPORT `addressbook-multiget`. The
/// `Depth` header is pinned to 0: RFC 6352 §8.7 only defines the report for
/// that value.
pub async fn carddav_card_multiget<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    addressbook_path: &str,
    ids: &[&str],
) -> Result<CarddavCardMultigetOk, WebdavSendError> {
    let hrefs: Vec<String> = ids
        .iter()
        .map(|id| join_path(addressbook_path, id))
        .collect();
    let body = addressbook_multiget_body(&hrefs, CARD_PROPS);
    let multistatus: WebdavMultistatusOf<CarddavCardProps> = webdav_report(
        io,
        base_url,
        http_auth,
        user_agent,
        addressbook_path,
        0,
        body,
    )
    .await?;

    let mut cards = Vec::new();
    let mut unreadable = Vec::new();

    for response in multistatus.responses {
        match card_from_response(response) {
            Some(Ok(card)) => cards.push(card),
            Some(Err(entry)) => unreadable.push(entry),
            None => {}
        }
    }

    Ok(CarddavCardMultigetOk { cards, unreadable })
}
