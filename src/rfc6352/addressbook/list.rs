//! # List addressbooks
//!
//! `list-addressbooks` coroutine: PROPFIND Depth:1 against the addressbook
//! home-set URL, collecting every child collection whose resourcetype is
//! `<C:addressbook/>`.
//!
//! # Example
//!
//! ```rust,no_run
//! # #[cfg(feature = "std")]
//! # fn main() {
//! use io_webdav::{
//!     client::{IO, WebdavClient, std::WebdavClientStd},
//!     rfc6352::addressbook::list::carddav_addressbook_list,
//! };
//! use url::Url;
//!
//! let base_url: Url = "https://dav.example.org/".parse().unwrap();
//! let opts = Default::default();
//! let mut client = WebdavClientStd::new(base_url.clone(), None, opts);
//!
//! let home = "/dav/addressbooks/alice/";
//! let list = carddav_addressbook_list(IO, &base_url, None, "io-webdav", home);
//!
//! for addressbook in client.run(list).unwrap() {
//!     println!("{}: {:?}", addressbook.id, addressbook.display_name);
//! }
//! # }
//! # #[cfg(not(feature = "std"))]
//! # fn main() {}
//! ```

use alloc::{collections::BTreeSet, string::String};

use io_free::{io::Io, vocab::Yields};
use io_http::{coroutine::HttpSend, rfc3986::redact::HttpUrlLog};
use log::trace;
use secrecy::SecretString;
use serde::Deserialize;
use url::Url;

use crate::{
    rfc4918::{
        WebdavChildNames, WebdavReportSet, collection_id, non_empty,
        propfind::webdav_propfind,
        send::WebdavSendError,
        typed::{WebdavMultistatusOf, WebdavResponseOf},
    },
    rfc6352::addressbook::{ADDRESSBOOK, CarddavAddressbook, LIST_PROPS},
};

/// Lists the addressbooks under `home_set_path`.
pub async fn carddav_addressbook_list<V: Yields<HttpSend>>(
    io: Io<V>,
    base_url: &Url,
    http_auth: Option<&SecretString>,
    user_agent: &str,
    home_set_path: &str,
) -> Result<BTreeSet<CarddavAddressbook>, WebdavSendError> {
    let multistatus: WebdavMultistatusOf<AddressbookProps> = webdav_propfind(
        io,
        base_url,
        http_auth,
        user_agent,
        home_set_path,
        1,
        LIST_PROPS,
    )
    .await?;

    let addressbooks = multistatus
        .responses
        .into_iter()
        .filter_map(|response| from_response(response, home_set_path))
        .collect();

    Ok(addressbooks)
}

/// The properties of [`LIST_PROPS`], as a typed multistatus reads them.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct AddressbookProps {
    resourcetype: Option<WebdavChildNames>,
    displayname: Option<String>,
    addressbook_description: Option<String>,
    addressbook_color: Option<String>,
    getctag: Option<String>,
    sync_token: Option<String>,
    supported_report_set: Option<WebdavReportSet>,
}

fn from_response(
    response: WebdavResponseOf<AddressbookProps>,
    home_set_path: &str,
) -> Option<CarddavAddressbook> {
    let props = response.props;

    if !props
        .resourcetype
        .is_some_and(|types| types.0.contains_key(ADDRESSBOOK.local))
    {
        trace!(
            "skip non-addressbook response {}",
            HttpUrlLog(&response.href)
        );
        return None;
    }

    let id = collection_id(home_set_path, &response.href);
    if id.is_empty() {
        return None;
    }

    Some(CarddavAddressbook {
        id,
        href: response.href,
        display_name: non_empty(props.displayname),
        description: non_empty(props.addressbook_description),
        color: non_empty(props.addressbook_color),
        ctag: non_empty(props.getctag),
        sync_token: non_empty(props.sync_token),
        supported_reports: props
            .supported_report_set
            .map(WebdavReportSet::reports)
            .unwrap_or_default(),
    })
}
