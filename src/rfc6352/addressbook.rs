//! # Addressbook collections
//!
//! CardDAV addressbook collections (RFC 6352 §5).
//!
//! Holds the shared [`CarddavAddressbook`] type, the CardDAV property
//! vocabulary and the request-body helpers the addressbook coroutines reuse.
//! Each coroutine is its own submodule.

#[cfg(feature = "client")]
pub mod create;
#[cfg(feature = "client")]
pub mod delete;
#[cfg(feature = "client")]
pub mod home_set;
#[cfg(feature = "client")]
pub mod list;
#[cfg(feature = "client")]
pub mod update;

use core::num::NonZeroU32;

use alloc::{collections::BTreeSet, format, string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use crate::{
    rfc4918::{
        DISPLAYNAME, GETCTAG, RESOURCETYPE, SUPPORTED_REPORT_SET, SYNC_TOKEN, WebdavNamespace,
        WebdavPropValue, WebdavProperty, collection_path, escape_text, report_query_body,
    },
    rfc6352::filter::CarddavFilter,
};

/// CardDAV namespace (RFC 6352 §4).
pub const CARDDAV: WebdavNamespace = WebdavNamespace {
    uri: "urn:ietf:params:xml:ns:carddav",
    prefix: "C",
};
/// inf-it extension namespace (addressbook color).
pub const INFIT: WebdavNamespace = WebdavNamespace {
    uri: "http://inf-it.com/ns/ab/",
    prefix: "I",
};

/// `C:addressbook` resourcetype marker (RFC 6352 §5.2).
pub const ADDRESSBOOK: WebdavProperty = WebdavProperty {
    ns: CARDDAV,
    local: "addressbook",
};
/// `C:addressbook-home-set` (RFC 6352 §7.1.1).
pub const ADDRESSBOOK_HOME_SET: WebdavProperty = WebdavProperty {
    ns: CARDDAV,
    local: "addressbook-home-set",
};
/// `C:addressbook-description` (RFC 6352 §6.2.1).
pub const ADDRESSBOOK_DESCRIPTION: WebdavProperty = WebdavProperty {
    ns: CARDDAV,
    local: "addressbook-description",
};
/// `C:address-data` (RFC 6352 §10.4).
pub const ADDRESS_DATA: WebdavProperty = WebdavProperty {
    ns: CARDDAV,
    local: "address-data",
};
/// `I:addressbook-color` (inf-it extension).
pub const ADDRESSBOOK_COLOR: WebdavProperty = WebdavProperty {
    ns: INFIT,
    local: "addressbook-color",
};
/// `C:addressbook-query` REPORT root (RFC 6352 §8.6).
pub const ADDRESSBOOK_QUERY: WebdavProperty = WebdavProperty {
    ns: CARDDAV,
    local: "addressbook-query",
};
/// `C:addressbook-multiget` REPORT root (RFC 6352 §8.7).
pub const ADDRESSBOOK_MULTIGET: WebdavProperty = WebdavProperty {
    ns: CARDDAV,
    local: "addressbook-multiget",
};

/// Properties requested when listing addressbooks.
pub const LIST_PROPS: &[WebdavProperty] = &[
    RESOURCETYPE,
    DISPLAYNAME,
    ADDRESSBOOK_DESCRIPTION,
    ADDRESSBOOK_COLOR,
    GETCTAG,
    SYNC_TOKEN,
    SUPPORTED_REPORT_SET,
];

/// A CardDAV addressbook collection (RFC 6352 §5).
#[derive(Clone, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub struct CarddavAddressbook {
    /// Addressbook identifier: the last non-empty path segment of the
    /// addressbook collection URL when it is a direct child of the home set,
    /// the URL's path otherwise, starting with a slash (see
    /// [`collection_id`](crate::rfc4918::collection_id)).
    pub id: String,
    /// The `<href>` a listing served, percent-encoding kept: the key for a
    /// store keeping the server's spelling, which [`id`](Self::id) may decode.
    ///
    /// A create addresses [`id`](Self::id) and ignores it.
    #[serde(default)]
    pub href: String,
    /// Human-readable display name (DAV:displayname).
    pub display_name: Option<String>,
    /// Free-form description (RFC 6352 §6.2.1).
    pub description: Option<String>,
    /// Display color (custom inf-it.com extension, widely supported by CardDAV
    /// clients).
    pub color: Option<String>,
    /// Collection change tag (CalendarServer ctag extension), bumped on every
    /// change to the addressbook.
    pub ctag: Option<String>,
    /// Collection sync token (RFC 6578 §4), the checkpoint fed back to a
    /// `sync-collection` REPORT.
    pub sync_token: Option<String>,
    /// Reports the server advertises for this collection (RFC 3253 §3.1.5),
    /// e.g. `sync-collection`, `addressbook-query`, `addressbook-multiget`.
    ///
    /// RFC 6578 is an extension: a collection whose set holds no
    /// `sync-collection` is enumerated with
    /// [`WebdavSyncCollectionOptions::fallback`] instead, without paying a
    /// failed REPORT first.
    ///
    /// [`WebdavSyncCollectionOptions::fallback`]: crate::rfc6578::sync_collection::WebdavSyncCollectionOptions::fallback
    pub supported_reports: BTreeSet<String>,
}

/// A partial update over a [`CarddavAddressbook`]'s properties.
///
/// Each property is doubly optional, which a flat [`CarddavAddressbook`] cannot
/// express: [`None`] leaves the property alone, `Some(None)` removes it
/// (`DAV:remove`, RFC 4918 §9.2) and `Some(Some(value))` sets it (`DAV:set`).
#[derive(Clone, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
pub struct CarddavAddressbookPatch {
    /// Identifier of the addressbook to patch, as
    /// [`CarddavAddressbook::id`] carries it.
    pub id: String,
    /// New human-readable display name (DAV:displayname).
    pub display_name: Option<Option<String>>,
    /// New free-form description (RFC 6352 §6.2.1).
    pub description: Option<Option<String>>,
    /// New display color (custom inf-it.com extension).
    pub color: Option<Option<String>>,
}

/// Joins a home-set path with an addressbook id into a collection path
/// (trailing slash included); an id starting with a slash is the path itself
/// (see [`collection_path`]).
pub fn join_path(home: &str, id: &str) -> String {
    collection_path(home, id)
}

/// Turns the display name, color and description of `addressbook` into `MKCOL`
/// set pairs.
pub fn property_set(
    addressbook: &CarddavAddressbook,
) -> Vec<(WebdavProperty, WebdavPropValue<'_>)> {
    let mut set = Vec::new();
    if let Some(name) = &addressbook.display_name {
        set.push((DISPLAYNAME, WebdavPropValue::Text(name)));
    }
    if let Some(color) = &addressbook.color {
        set.push((ADDRESSBOOK_COLOR, WebdavPropValue::Text(color)));
    }
    if let Some(description) = &addressbook.description {
        set.push((ADDRESSBOOK_DESCRIPTION, WebdavPropValue::Text(description)));
    }
    set
}

/// Splits `patch` into the `PROPPATCH` set pairs and the properties to remove.
pub fn property_updates(
    patch: &CarddavAddressbookPatch,
) -> (
    Vec<(WebdavProperty, WebdavPropValue<'_>)>,
    Vec<WebdavProperty>,
) {
    let fields = [
        (DISPLAYNAME, &patch.display_name),
        (ADDRESSBOOK_COLOR, &patch.color),
        (ADDRESSBOOK_DESCRIPTION, &patch.description),
    ];

    let mut set = Vec::new();
    let mut remove = Vec::new();

    for (property, field) in fields {
        match field {
            None => continue,
            Some(None) => remove.push(property),
            Some(Some(value)) => set.push((property, WebdavPropValue::Text(value))),
        }
    }

    (set, remove)
}

/// Builds a CardDAV `addressbook-query` REPORT body (RFC 6352 §8.6) requesting
/// `props`, filtered by `filter` and capped at `limit` results (§8.6.1).
///
/// [`CarddavFilter::default`] matches every card.
pub fn addressbook_query_body(
    props: &[WebdavProperty],
    filter: &CarddavFilter,
    limit: Option<NonZeroU32>,
) -> Vec<u8> {
    let mut fragment = filter.to_xml();

    if let Some(limit) = limit {
        fragment.push_str(&format!(
            "<C:limit><C:nresults>{limit}</C:nresults></C:limit>"
        ));
    }

    report_query_body(ADDRESSBOOK_QUERY, &[CARDDAV], props, &fragment)
}

/// Builds a CardDAV `addressbook-multiget` REPORT body (RFC 6352 §8.7)
/// requesting `props` for each given href.
pub fn addressbook_multiget_body(hrefs: &[String], props: &[WebdavProperty]) -> Vec<u8> {
    let mut fragment = String::new();
    for href in hrefs {
        fragment.push_str(&format!("<D:href>{}</D:href>", escape_text(href)));
    }
    report_query_body(ADDRESSBOOK_MULTIGET, &[CARDDAV], props, &fragment)
}

#[cfg(test)]
mod tests {
    use alloc::{string::ToString, vec};

    use crate::{
        rfc4918::GETETAG,
        rfc6352::{addressbook::*, filter::*},
    };

    #[test]
    fn property_set_keeps_only_the_present_fields() {
        let addressbook = CarddavAddressbook {
            id: "contacts".into(),
            display_name: Some("Contacts".into()),
            color: Some("#0000ff".into()),
            description: Some("Main addressbook".into()),
            ..Default::default()
        };
        let set = property_set(&addressbook);
        assert_eq!(set.len(), 3);
        assert_eq!(set[0], (DISPLAYNAME, WebdavPropValue::Text("Contacts")));

        assert!(property_set(&CarddavAddressbook::default()).is_empty());
    }

    #[test]
    fn addressbook_query_body_carries_the_allof_filter() {
        let body = addressbook_query_body(&[GETETAG], &CarddavFilter::default(), None);
        let xml = core::str::from_utf8(&body).unwrap();
        assert!(xml.contains("<C:addressbook-query"));
        assert!(xml.contains("<C:filter test=\"allof\"></C:filter></C:addressbook-query>"));
    }

    #[test]
    fn addressbook_query_body_serializes_the_filter_then_the_limit() {
        let filter = CarddavFilter {
            test: CarddavFilterTest::AnyOf,
            props: vec![
                CarddavPropFilter {
                    name: "EMAIL".into(),
                    test: CarddavFilterTest::AllOf,
                    cond: CarddavPropCond::Match {
                        texts: vec![CarddavTextMatch {
                            value: "a&b<c>".into(),
                            negate: true,
                            collation: Some("i;\"octet\"".into()),
                            ..Default::default()
                        }],
                        params: vec![],
                    },
                },
                CarddavPropFilter {
                    name: "NICKNAME".into(),
                    test: CarddavFilterTest::AnyOf,
                    cond: CarddavPropCond::IsNotDefined,
                },
                CarddavPropFilter {
                    name: "TEL".into(),
                    test: CarddavFilterTest::AnyOf,
                    cond: CarddavPropCond::Match {
                        texts: vec![],
                        params: vec![
                            CarddavParamFilter {
                                name: "PREF".into(),
                                cond: None,
                            },
                            CarddavParamFilter {
                                name: "X-SKIP".into(),
                                cond: Some(CarddavParamCond::IsNotDefined),
                            },
                            CarddavParamFilter {
                                name: "TYPE".into(),
                                cond: Some(CarddavParamCond::TextMatch(CarddavTextMatch {
                                    value: "cell".into(),
                                    match_type: CarddavMatchType::Equals,
                                    ..Default::default()
                                })),
                            },
                        ],
                    },
                },
                CarddavPropFilter {
                    name: "FN".into(),
                    test: CarddavFilterTest::AnyOf,
                    cond: CarddavPropCond::Match {
                        texts: vec![
                            CarddavTextMatch {
                                value: "jo".into(),
                                match_type: CarddavMatchType::StartsWith,
                                ..Default::default()
                            },
                            CarddavTextMatch {
                                value: "doe".into(),
                                match_type: CarddavMatchType::EndsWith,
                                ..Default::default()
                            },
                        ],
                        params: vec![],
                    },
                },
            ],
        };

        let body = addressbook_query_body(&[GETETAG], &filter, NonZeroU32::new(10));
        let xml = core::str::from_utf8(&body).unwrap();

        let expected = concat!(
            "<C:filter test=\"anyof\">",
            "<C:prop-filter name=\"EMAIL\" test=\"allof\">",
            "<C:text-match collation=\"i;&quot;octet&quot;\" negate-condition=\"yes\" ",
            "match-type=\"contains\">a&amp;b&lt;c&gt;</C:text-match>",
            "</C:prop-filter>",
            "<C:prop-filter name=\"NICKNAME\" test=\"anyof\"><C:is-not-defined/></C:prop-filter>",
            "<C:prop-filter name=\"TEL\" test=\"anyof\">",
            "<C:param-filter name=\"PREF\"/>",
            "<C:param-filter name=\"X-SKIP\"><C:is-not-defined/></C:param-filter>",
            "<C:param-filter name=\"TYPE\">",
            "<C:text-match match-type=\"equals\">cell</C:text-match>",
            "</C:param-filter>",
            "</C:prop-filter>",
            "<C:prop-filter name=\"FN\" test=\"anyof\">",
            "<C:text-match match-type=\"starts-with\">jo</C:text-match>",
            "<C:text-match match-type=\"ends-with\">doe</C:text-match>",
            "</C:prop-filter>",
            "</C:filter>",
            "<C:limit><C:nresults>10</C:nresults></C:limit>",
            "</C:addressbook-query>",
        );
        assert!(xml.ends_with(expected), "{xml}");
    }

    #[test]
    fn addressbook_multiget_body_lists_escaped_hrefs() {
        let hrefs = vec![
            "/dav/books/contacts/alice.vcf".to_string(),
            "/dav/books/contacts/a&b.vcf".to_string(),
        ];
        let body = addressbook_multiget_body(&hrefs, &[GETETAG]);
        let xml = core::str::from_utf8(&body).unwrap();
        assert!(xml.contains("<C:addressbook-multiget"));
        assert!(xml.contains("<D:href>/dav/books/contacts/alice.vcf</D:href>"));
        assert!(xml.contains("<D:href>/dav/books/contacts/a&amp;b.vcf</D:href>"));
    }
}
