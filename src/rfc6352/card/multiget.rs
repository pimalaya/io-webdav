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
//! # #[cfg(feature = "client")]
//! # fn main() {
//! use io_free::run::Run;
//! use io_webdav::{
//!     client::WebdavSession,
//!     rfc6352::card::multiget::carddav_card_multiget,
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
//! let ids = ["card-1.vcf", "card-2.vcf"];
//! let multiget = app.run(|io| {
//!     session.run(io, async |http, base, auth, ua| {
//!         carddav_card_multiget(http, base, auth, ua, addressbook, &ids).await
//!     })
//! });
//! println!("{} cards", multiget.unwrap().cards.len());
//! # }
//! # #[cfg(not(feature = "client"))]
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
