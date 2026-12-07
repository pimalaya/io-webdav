//! # Enumerate cards
//!
//! `enum-cards` coroutine: REPORT `addressbook-query` requesting ETags only,
//! against an addressbook collection.
//!
//! Enumerates the full card spine (id plus ETag) without downloading any
//! vCard body; bodies are then batch-fetched with
//! [`carddav_card_multiget`].
//!
//! A 507 row flags the listing truncated, so a partial spine is never taken
//! for the whole addressbook.
//!
//! [`carddav_card_multiget`]: crate::rfc6352::card::multiget::carddav_card_multiget
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "std")]
//! # fn main() {
//! use io_webdav::{
//!     client::{IO, WebdavClient, std::WebdavClientStd},
//!     rfc6352::card::enumerate::carddav_card_enum,
//! };
//! use url::Url;
//!
//! let base_url: Url = "https://dav.example.org/".parse().unwrap();
//! let opts = Default::default();
//! let mut client = WebdavClientStd::new(base_url.clone(), None, opts);
//!
//! let addressbook = "/dav/addressbooks/alice/family/";
//! let coroutine = carddav_card_enum(
//!     IO, &base_url, None, "io-webdav", addressbook,
//! );
//! let refs = client.run(coroutine).unwrap();
//! println!("{} cards, truncated: {}", refs.refs.len(), refs.truncated);
//! # }
//! # #[cfg(not(feature = "std"))]
//! # fn main() {}
//! ```

use alloc::collections::BTreeSet;

use io_free::{io::Io, vocab::Yields};
use io_http::coroutine::HttpSend;
use secrecy::SecretString;
use url::Url;

use crate::{
    rfc4918::{
        GETETAG, WebdavEtagProps, WebdavProperty,
        report::webdav_report,
        send::WebdavSendError,
        typed::{WebdavMultistatusOf, WebdavResponseOf},
        unquoted_etag,
    },
    rfc6352::{addressbook::addressbook_query_body, card::CarddavCardRef, filter::CarddavFilter},
};

const ENUM_PROPS: &[WebdavProperty] = &[GETETAG];

/// Successful terminal output of [`carddav_card_enum`].
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CarddavCardEnumOk {
    /// The enumerated card references (id plus ETag, no body).
    pub refs: BTreeSet<CarddavCardRef>,
    /// Whether the server truncated the listing with a 507 row (RFC 6578
    /// §3.6), in which case [`refs`](Self::refs) is a part of the
    /// addressbook and not the whole of it.
    ///
    /// A full enumeration is how removals are detected without a sync token, so
    /// a consumer taking a truncated one for a complete snapshot reads the
    /// missing members as deletions.
    pub truncated: bool,
}

/// Enumerates the card references (id plus ETag, no body) inside the
/// addressbook `addressbook_path` with a REPORT `addressbook-query`.
pub async fn carddav_card_enum<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    addressbook_path: &str,
) -> Result<CarddavCardEnumOk, WebdavSendError> {
    let body = addressbook_query_body(ENUM_PROPS, &CarddavFilter::default(), None);
    let multistatus: WebdavMultistatusOf<WebdavEtagProps> = webdav_report(
        io,
        base_url,
        http_auth,
        user_agent,
        addressbook_path,
        1,
        body,
    )
    .await?;

    let truncated = multistatus
        .responses
        .iter()
        .any(|entry| entry.status == Some(507));

    let refs = multistatus
        .responses
        .into_iter()
        .filter_map(from_response)
        .collect();

    Ok(CarddavCardEnumOk { refs, truncated })
}

/// The card a response names, `None` for a response naming no card.
///
/// A card href never ends in a slash, but some servers (iCloud) echo the
/// addressbook itself, which would otherwise enter the spine as a bogus card
/// named after the collection.
fn from_response(response: WebdavResponseOf<WebdavEtagProps>) -> Option<CarddavCardRef> {
    if response.href.ends_with('/') {
        return None;
    }

    let id = response.id();
    if id.is_empty() {
        return None;
    }

    Some(CarddavCardRef {
        id: id.into_owned(),
        href: response.href,
        etag: unquoted_etag(response.props.getetag),
    })
}
