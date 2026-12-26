//! # io-pim binding flows
//!
//! The capabilities of [`CarddavPimConfig`] run as an application runs them:
//! through io-pim's run and an endpoint, on a catalogue over io-net-std,
//! io-env-std, io-process-std and io-random-std. Those of CalDAV are in
//! [`caldav`].
//!
//! [`carddav`] works in an address book it creates and deletes, or in one of
//! the account for a provider refusing to create any:
//!
//! ```text
//! ADDRESSBOOK LIST, CREATE, CREATE again (duplicate), UPDATE, LIST
//!   → CARD ADD (x3), ADD again (duplicate UID)
//!   → CARD LIST whole, then page by page
//!   → CARD GET, UPDATE ungated, UPDATE stale (refused), UPDATE gated
//!   → CARD DELETE, GET (not found)
//!   → ADDRESSBOOK DELETE, then its cards (not found)
//! ```
//!
//! What a run creates is torn down on the failing path too, see
//! [`with_cleanup`].

pub mod caldav;

use std::collections::BTreeSet;

use io_free::app;
use io_pim::{
    backends::PimBackends,
    collection::{
        PimCollectionCreateParams, PimCollectionDeleteParams, PimCollectionListParams,
        PimCollectionUpdateParams, PimItem, PimItemAddParams, PimItemDeleteParams,
        PimItemGetParams, PimItemListParams, PimItemUpdateParams,
    },
    endpoint::PimEndpoint,
    error::{PimError, PimErrorCode},
    run::PimRun,
};
use io_webdav::pim::{WebdavPimAuth, WebdavPimRoot, carddav::CarddavPimConfig};
use pimalaya_config::secret::Secret;
use secrecy::SecretString;

use crate::common::live::{build_vcf, config, report_leftover, unique_suffix, with_cleanup};

/// The standard behaviours, all of them.
pub const PIM_CHECKS: PimChecks = PimChecks {
    duplicate: true,
    if_match: true,
    missing: true,
    todo: true,
};

/// An id no address book of an account carries.
const MISSING: &str = "io-webdav-pim-missing";

app! {
    net: io_net_std;
    env: io_env_std;
    process: io_process_std;
    random: io_random_std;
}

/// The standard behaviours the flow asserts, a provider known to deviate
/// skipping one.
#[derive(Clone, Copy, Debug)]
pub struct PimChecks {
    /// Expect a second item carrying the `UID` of another to be refused.
    pub duplicate: bool,
    /// Expect an update naming a stale version to be refused.
    pub if_match: bool,
    /// Expect the cards of an address book that does not exist to be not
    /// found.
    pub missing: bool,
    /// Expect a calendar created to hold a to-do beside events.
    pub todo: bool,
}

/// An application holding one account, and what a run created in it.
struct PimLive {
    app: App<'static>,
    backends: PimBackends<PimEndpoint<CarddavPimConfig>>,
    book: Option<String>,
    cards: Vec<(String, String)>,
}

impl PimLive {
    fn new(server: &str, auth: WebdavPimAuth, secret: Option<&str>) -> Self {
        let account = CarddavPimConfig {
            root: WebdavPimRoot::Server(server.into()),
            alpn: vec!["http/1.1".into()],
            auth,
            profile: Default::default(),
            warn: |warning| eprintln!("{warning}"),
        };
        let secret = secret.map(|secret| Secret::Raw(SecretString::from(secret)));
        let mut backends = PimBackends::new();
        backends.push("carddav", PimEndpoint::new(account, secret));

        Self {
            app: App::new(&config()),
            backends,
            book: None,
            cards: Vec::new(),
        }
    }

    /// Adds the card of `uid` to `book`, kept for the teardown.
    fn add(&mut self, book: &str, uid: &str, name: &str) -> String {
        let vcard = build_vcf(uid, name);
        let params = PimItemAddParams {
            collection: book,
            contents: vcard.as_bytes(),
        };
        let added = self.app.card_add(&mut self.backends, &params);
        let added = added.unwrap_or_else(|err| panic!("CARD ADD: {}", chain(&err)));
        self.cards.push((book.into(), added.id.clone()));
        added.id
    }

    /// The cards of `book` past `skip`, `take` at most, and whether others
    /// follow; none unreadable.
    fn list(&mut self, book: &str, skip: usize, take: Option<usize>) -> (Vec<PimItem>, bool) {
        let params = PimItemListParams {
            collection: book,
            skip,
            take,
        };
        let listed = self.app.card_list(&mut self.backends, &params);
        let listed = listed.unwrap_or_else(|err| panic!("CARD LIST: {}", chain(&err)));
        assert!(listed.errors.is_empty(), "{:?}", listed.errors);
        (listed.items, listed.more)
    }

    fn get(&mut self, book: &str, id: &str) -> Result<PimItem, PimError> {
        let params = PimItemGetParams {
            collection: book,
            id,
        };
        let read = self.app.card_get(&mut self.backends, &params)?;
        Ok(read.item)
    }

    fn update(
        &mut self,
        book: &str,
        id: &str,
        vcard: &str,
        if_match: Option<&str>,
    ) -> Result<(), PimError> {
        let params = PimItemUpdateParams {
            collection: book,
            id,
            contents: vcard.as_bytes(),
            if_match,
            read: None,
        };
        self.app.card_update(&mut self.backends, &params)?;
        Ok(())
    }

    fn delete(&mut self, book: &str, id: &str, if_match: Option<&str>) -> Result<(), PimError> {
        let params = PimItemDeleteParams {
            collection: book,
            id,
            if_match,
        };
        self.app.card_delete(&mut self.backends, &params)?;
        Ok(())
    }

    /// Removes what the run left, then closes the session.
    fn cleanup(&mut self) {
        for (book, id) in std::mem::take(&mut self.cards) {
            match self.delete(&book, &id, None) {
                Ok(()) => {}
                Err(err) if matches!(err.code, PimErrorCode::CardNotFound) => {}
                Err(err) if matches!(err.code, PimErrorCode::AddressbookNotFound) => {}
                Err(err) => report_leftover("card", &id, &err),
            }
        }

        if let Some(id) = self.book.take() {
            let params = PimCollectionDeleteParams { id: &id };
            let deleted = self.app.addressbook_delete(&mut self.backends, &params);
            if let Err(err) = deleted {
                report_leftover("addressbook", &id, &err);
            }
        }

        self.app.close(&mut self.backends).expect("close");
    }
}

/// The error as a user reads it, outermost first.
fn chain(err: &PimError) -> String {
    let sources = err.sources.iter().map(String::as_str);
    let texts = [err.text.as_str()].into_iter().chain(sources);
    format!("{}: {}", err.code.name(), Vec::from_iter(texts).join(": "))
}

/// Asserts `result` failed under `code`.
fn assert_code<T>(result: Result<T, PimError>, code: PimErrorCode, what: &str) {
    match result {
        Ok(_) => panic!("{what}: expected {}", code.name()),
        Err(err) => assert_eq!(err.code.name(), code.name(), "{what}: {}", chain(&err)),
    }
}

/// Every capability on the account behind `server`, in the address book
/// `existing`, else in one created for the run.
pub fn carddav(
    server: &str,
    auth: WebdavPimAuth,
    secret: &str,
    existing: Option<&str>,
    checks: PimChecks,
) {
    let _ = env_logger::try_init();
    let mut live = PimLive::new(server, auth, Some(secret));

    with_cleanup(
        &mut live,
        |live| match existing {
            Some(book) => cards(live, book, false, checks),
            None => {
                let book = addressbook(live);
                cards(live, &book, true, checks);
                addressbook_delete(live, &book, checks);
            }
        },
        PimLive::cleanup,
    );
}

/// Creates an address book, refused twice, then updates it.
fn addressbook(live: &mut PimLive) -> String {
    let id = format!("io-webdav-pim-{}", unique_suffix());
    let params = PimCollectionCreateParams {
        id: Some(&id),
        name: "io-webdav PIM",
        description: Some("Created by a test"),
        color: None,
    };

    let created = live.app.addressbook_create(&mut live.backends, &params);
    let created = created.unwrap_or_else(|err| panic!("ADDRESSBOOK CREATE: {}", chain(&err)));
    assert_eq!(created.id, id);
    live.book = Some(id.clone());

    let again = live.app.addressbook_create(&mut live.backends, &params);
    assert_code(again, PimErrorCode::AddressbookDuplicate, "CREATE again");

    let params = PimCollectionUpdateParams {
        id: &id,
        name: Some("io-webdav PIM renamed"),
        description: Some(None),
        color: None,
    };
    let updated = live.app.addressbook_update(&mut live.backends, &params);
    updated.unwrap_or_else(|err| panic!("ADDRESSBOOK UPDATE: {}", chain(&err)));

    let listed = live
        .app
        .addressbook_list(&mut live.backends, &PimCollectionListParams);
    let listed = listed.unwrap_or_else(|err| panic!("ADDRESSBOOK LIST: {}", chain(&err)));
    let book = listed.collections.iter().find(|book| book.id == id);
    let book = book.expect("the address book created is not listed");
    assert_eq!(book.name, "io-webdav PIM renamed");
    assert_eq!(book.description, None);
    id
}

/// Deletes the address book, which then holds nothing to list nor delete.
fn addressbook_delete(live: &mut PimLive, id: &str, checks: PimChecks) {
    let params = PimCollectionDeleteParams { id };
    let deleted = live.app.addressbook_delete(&mut live.backends, &params);
    deleted.unwrap_or_else(|err| panic!("ADDRESSBOOK DELETE: {}", chain(&err)));
    live.book = None;

    let again = live.app.addressbook_delete(&mut live.backends, &params);
    assert_code(again, PimErrorCode::AddressbookNotFound, "DELETE again");

    if checks.missing {
        let params = PimItemListParams {
            collection: MISSING,
            skip: 0,
            take: None,
        };
        let listed = live.app.card_list(&mut live.backends, &params);
        assert_code(listed, PimErrorCode::AddressbookNotFound, "LIST missing");
    }
}

/// Every card capability in `book`, which holds the cards of the run alone
/// when it is `own`: another run may add to or remove from it otherwise,
/// between two pages.
fn cards(live: &mut PimLive, book: &str, own: bool, checks: PimChecks) {
    let suffix = unique_suffix();
    let uid = |n: usize| format!("io-webdav-pim-{suffix}-{n}");
    let ids = Vec::from_iter((0..3).map(|n| live.add(book, &uid(n), &format!("PIM {n}"))));

    if checks.duplicate {
        let vcard = build_vcf(&uid(0), "PIM duplicate");
        let params = PimItemAddParams {
            collection: book,
            contents: vcard.as_bytes(),
        };
        let added = live.app.card_add(&mut live.backends, &params);
        if let Ok(added) = &added {
            live.cards.push((book.into(), added.id.clone()));
        }
        assert_code(added, PimErrorCode::ItemDuplicate, "ADD a UID twice");
    }

    let (whole, more) = live.list(book, 0, None);
    assert!(!more);
    let listed = BTreeSet::from_iter(whole.iter().map(|card| card.id.as_str()));
    assert!(ids.iter().all(|id| listed.contains(id.as_str())));

    let (first, more) = live.list(book, 0, Some(2));
    assert_eq!(first.len(), 2);
    assert!(more);

    if own {
        let (last, more) = live.list(book, 2, Some(2));
        assert!(!more);
        assert_eq!(whole, Vec::from_iter(first.into_iter().chain(last)));
    }

    let id = ids[0].as_str();
    let read = live.get(book, id);
    let read = read.unwrap_or_else(|err| panic!("CARD GET: {}", chain(&err)));
    let vcard = String::from_utf8(read.contents.expect("contents")).unwrap();
    assert!(vcard.contains("PIM 0"), "{vcard}");
    let stale = read.etag.expect("etag");

    let renamed = vcard.replace("PIM 0", "PIM renamed");
    let updated = live.update(book, id, &renamed, None);
    updated.unwrap_or_else(|err| panic!("CARD UPDATE: {}", chain(&err)));

    if checks.if_match {
        let refused = live.update(book, id, &vcard, Some(&stale));
        assert_code(refused, PimErrorCode::PreconditionFailed, "UPDATE stale");
    }

    let read = live.get(book, id).expect("CARD GET after the update");
    let current = String::from_utf8(read.contents.expect("contents")).unwrap();
    assert!(current.contains("PIM renamed"), "{current}");
    let etag = read.etag.expect("etag");

    let again = current.replace("PIM renamed", "PIM again");
    let updated = live.update(book, id, &again, Some(&etag));
    updated.unwrap_or_else(|err| panic!("CARD UPDATE gated: {}", chain(&err)));

    let etag = live.get(book, id).expect("CARD GET").etag;
    let deleted = live.delete(book, id, etag.as_deref());
    deleted.unwrap_or_else(|err| panic!("CARD DELETE: {}", chain(&err)));
    assert_code(
        live.get(book, id),
        PimErrorCode::CardNotFound,
        "GET deleted",
    );
}

/// The openings a server refuses: a wrong password, and no credential, said
/// to be what the account configures.
pub fn carddav_refused(server: &str, username: &str) {
    let _ = env_logger::try_init();
    let basic = WebdavPimAuth::Basic {
        username: username.into(),
    };

    let mut live = PimLive::new(server, basic, Some("not the password"));
    let listed = live
        .app
        .addressbook_list(&mut live.backends, &PimCollectionListParams);
    assert_code(listed, PimErrorCode::Secret, "a wrong password");

    let mut live = PimLive::new(server, WebdavPimAuth::None, None);
    let listed = live
        .app
        .addressbook_list(&mut live.backends, &PimCollectionListParams);
    let err = listed.expect_err("no credential");
    assert_eq!(err.code.name(), "secret", "{}", chain(&err));
    assert!(err.text.contains("the account configures no `auth`"));
}
