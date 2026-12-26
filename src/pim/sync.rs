//! # Sync
//!
//! What the bindings share of io-pim's `PimSync`: a collection enumerated
//! by `sync-collection` (RFC 6578), its token the checkpoint, and bodies
//! read by multiget.
//!
//! One page is one report. A server that truncated it (RFC 6578 section
//! 3.6) gives the token the rest is asked from, which is the cursor of the
//! next page. A server implementing no `sync-collection` is listed whole by
//! `PROPFIND`, with no checkpoint. An item is listed with its ETag alone:
//! only its body names it.
//!
//! A row naming a resource outside of the collection is skipped: Stalwart
//! lists the removals of a sibling, which a last segment alone would take
//! for those of a member of the same name.

use core::result;

use alloc::{
    collections::{BTreeMap, BTreeSet},
    format,
    string::String,
    vec::Vec,
};

use io_free::io::Io;
use io_net::NetIo;
use io_pim::{
    error::Result,
    sync::{
        PimSyncBodyIo, PimSyncContent, PimSyncItem, PimSyncListed, PimSyncListing, PimSyncPage,
        pim_sync_body,
    },
};
use log::debug;
use url::Url;

use crate::{
    client::{WebdavSession, error::WebdavClientError},
    rfc4918::{
        GETETAG, collection_id, decoded, id_from_location, resolve, resolve_href,
        typed::WebdavUnreadableEntry,
    },
    rfc6578::sync_collection::{
        SYNC_COLLECTION, WebdavSyncCollectionError, WebdavSyncCollectionOptions, WebdavSyncDelta,
        webdav_sync_collection,
    },
};

/// The collection a sync enumerates.
pub(crate) struct WebdavPimSync {
    /// The name of the service, as a user reads it.
    pub name: &'static str,
    /// The path of the collection.
    pub path: String,
    /// Whether the server may implement `sync-collection` for it.
    pub reports: bool,
    /// Told of each row skipped.
    pub warn: fn(&str),
}

impl WebdavPimSync {
    /// Reads one page of `listing`. The items asked alone are the
    /// binding's to read ([`WebdavPimBodies::listed`]).
    pub(crate) async fn enumerate<V: NetIo>(
        &self,
        io: Io<V>,
        session: &mut WebdavSession,
        listing: PimSyncListing<'_>,
    ) -> result::Result<PimSyncListed, WebdavClientError> {
        let (position, round, band) = match listing {
            PimSyncListing::Delta(checkpoint) => (checkpoint, checkpoint.is_empty(), false),
            PimSyncListing::Round { cursor, band } => (cursor.unwrap_or_default(), true, band),
            PimSyncListing::Head(_) => return Ok(PimSyncListed::NoHead),
            PimSyncListing::Items(_) => return Ok(PimSyncListed::Page(PimSyncPage::default())),
        };

        if !self.reports {
            return self.list(io, session).await;
        }

        let token = String::from_utf8_lossy(position);
        let token = (!token.is_empty()).then_some(&*token);

        match self.sync(io, session, token, false).await {
            Ok(delta) => {
                let mut page = self.page(session, delta, round);
                page.checkpoint = page.checkpoint.filter(|_| !band);
                Ok(PimSyncListed::Page(page))
            }
            Err(WebdavSyncCollectionError::InvalidSyncToken) if token.is_some() => {
                Ok(PimSyncListed::CursorRejected)
            }
            Err(WebdavSyncCollectionError::UnsupportedReport) => self.list(io, session).await,
            Err(err) => Err(err.into()),
        }
    }

    /// Lists the collection whole by `PROPFIND`.
    async fn list<V: NetIo>(
        &self,
        io: Io<V>,
        session: &mut WebdavSession,
    ) -> result::Result<PimSyncListed, WebdavClientError> {
        debug!("list WebDAV collection, its server has no sync-collection");
        let delta = self.sync(io, session, None, true).await?;
        let mut page = self.page(session, delta, true);
        page.gone.clear();
        page.checkpoint = None;
        page.truncated |= page.cursor.take().is_some();
        Ok(PimSyncListed::Page(page))
    }

    async fn sync<V: NetIo>(
        &self,
        io: Io<V>,
        session: &mut WebdavSession,
        token: Option<&str>,
        fallback: bool,
    ) -> result::Result<WebdavSyncDelta, WebdavSyncCollectionError> {
        let opts = WebdavSyncCollectionOptions { fallback };
        let sync = session.run(io, async |http, base, auth, ua| {
            let props = &[GETETAG];
            webdav_sync_collection(http, base, auth, ua, &self.path, token, props, opts).await
        });
        sync.await
    }

    /// The page `delta` makes. One naming an item in error gives no
    /// checkpoint: its token is past the change of that item.
    fn page(&self, session: &WebdavSession, delta: WebdavSyncDelta, round: bool) -> PimSyncPage {
        let collection = resolve(&session.base_url, &self.path);
        let member = |href: &str| {
            let member = is_member(&collection, href);
            if !member {
                let name = self.name;
                let path = &self.path;
                (self.warn)(&format!(
                    "{name} server listed {href} outside {path} in its listing, skipped"
                ));
            }
            member
        };

        let changed = delta.changed.into_iter();
        let changed = changed.filter(|change| member(&change.href));
        let items = changed.filter_map(|change| {
            Some(PimSyncItem {
                id: id_from_location(&change.href)?,
                flags: Vec::new(),
                revision: change.etag,
                content: PimSyncContent::Bare,
            })
        });
        let items = items.collect();

        let gone = delta.vanished.iter().filter(|href| member(href));
        let gone = gone.filter_map(|href| id_from_location(href)).collect();

        let errored = delta.unreadable.into_iter();
        let errored = errored.filter(|entry| member(&entry.href));
        let errored = Vec::from_iter(errored.map(|entry| (entry.id, entry.status)));

        let token = delta.sync_token.map(String::into_bytes);
        let (cursor, checkpoint) = match delta.truncated {
            true => (token, None),
            false => (None, token.filter(|_| errored.is_empty())),
        };

        PimSyncPage {
            items,
            gone,
            round,
            truncated: delta.truncated && cursor.is_none(),
            cursor,
            checkpoint,
            errored,
            ..Default::default()
        }
    }
}

/// What a multiget read.
pub(crate) struct WebdavPimBodies {
    /// The id, the ETag and the contents of each item.
    pub items: Vec<(String, Option<String>, Vec<u8>)>,
    /// The items that came without their contents.
    pub unreadable: Vec<WebdavUnreadableEntry>,
}

impl WebdavPimBodies {
    /// Hands each body over: the ids of the items gone. Another one that
    /// came without its contents goes unanswered.
    pub(crate) async fn hand_over<V: PimSyncBodyIo>(self, io: Io<V>) -> Result<Vec<String>> {
        for (id, etag, contents) in self.items {
            pim_sync_body(io, id, contents, etag).await?;
        }

        let gone = self.unreadable.into_iter().filter(is_gone);
        Ok(gone.map(|entry| entry.id).collect())
    }

    /// The items read, listed.
    pub(crate) fn listed(self) -> PimSyncListed {
        let items = self.items.into_iter().map(|(id, revision, _)| PimSyncItem {
            id,
            flags: Vec::new(),
            revision,
            content: PimSyncContent::Bare,
        });
        let errored = self.unreadable.into_iter();
        let errored = errored.filter(|entry| !is_gone(entry));

        PimSyncListed::Page(PimSyncPage {
            items: items.collect(),
            errored: errored.map(|entry| (entry.id, entry.status)).collect(),
            ..Default::default()
        })
    }
}

/// Whether a multiget found the item of `entry` gone.
fn is_gone(entry: &WebdavUnreadableEntry) -> bool {
    matches!(entry.status, Some(404 | 410))
}

/// Whether the server may implement `sync-collection` for `collection`, as
/// the reports a listing cached say. One not listed counts as if: the
/// server refuses the report itself.
pub(crate) fn may_sync(reports: &BTreeMap<String, BTreeSet<String>>, collection: &str) -> bool {
    let cached = reports.get(collection);
    let cached = cached.or_else(|| reports.get(&collection_id("", collection)));
    cached.is_none_or(|reports| reports.contains(SYNC_COLLECTION.local))
}

/// Whether `href` names a member of the collection at `collection`: its
/// parent is the collection, segment by segment, every escape decoded. An
/// href that is no reference is kept, as the listing named it, one whose path
/// is opaque never.
fn is_member(collection: &Url, href: &str) -> bool {
    let Some(href) = resolve_href(collection, href) else {
        return Url::parse(href).is_err();
    };

    let segments = |url: &Url| -> Vec<Vec<u8>> {
        let segments = url.path().split('/').filter(|segment| !segment.is_empty());
        segments.map(|segment| decoded(segment).collect()).collect()
    };

    let mut parent = segments(&href);
    parent.pop();
    parent == segments(collection)
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use io_net::connect::NetProfile;
    use io_pim::{
        capability::PimDomain,
        session::PimSessionOpen,
        sync::{
            PimSync, PimSyncFetchParams, PimSyncHead, PimSyncHeld, PimSyncParams, PimSyncScope,
        },
    };

    use crate::pim::{
        WebdavPimAuth, WebdavPimRoot, caldav::CaldavPimConfig, carddav::CarddavPimConfig, hand::*,
        sync::*,
    };

    const FIRST: PimSyncListing<'static> = PimSyncListing::Round {
        cursor: None,
        band: false,
    };

    fn config() -> CarddavPimConfig {
        CarddavPimConfig {
            root: WebdavPimRoot::Home(Url::parse("http://dav.x/books/").unwrap()),
            alpn: vec!["http/1.1".into()],
            auth: WebdavPimAuth::None,
            profile: NetProfile::default(),
            warn,
        }
    }

    fn session() -> WebdavSession {
        hand(&[], config().session_open(IO, None)).ok()
    }

    /// Enumerates the address book `a` as `listing` asks.
    fn enumerate(
        session: &mut WebdavSession,
        responses: &[Vec<u8>],
        listing: PimSyncListing<'_>,
    ) -> Ran<Result<PimSyncListed>> {
        let held = PimSyncHeld {
            ids: &BTreeSet::new(),
            checkpoint: None,
            coverage: None,
        };
        let params = PimSyncParams {
            domain: PimDomain::Contact,
            collection: "a",
            listing,
            scope: PimSyncScope::default(),
            held,
            size: 10,
        };
        let config = config();
        hand(responses, PimSync::enumerate(&config, IO, session, &params))
    }

    fn page(ran: Ran<Result<PimSyncListed>>) -> PimSyncPage {
        match ran.ok() {
            PimSyncListed::Page(page) => page,
            listed => panic!("{listed:?}"),
        }
    }

    fn etag(href: &str, etag: &str) -> String {
        found(href, &format!("<d:getetag>\"{etag}\"</d:getetag>"))
    }

    fn row(href: &str, status: &str) -> String {
        format!(
            "<d:response><d:href>{href}</d:href><d:status>HTTP/1.1 {status}</d:status></d:response>"
        )
    }

    fn token(token: &str) -> String {
        format!("<d:sync-token>{token}</d:sync-token>")
    }

    fn ids(page: &PimSyncPage) -> Vec<(&str, Option<&str>)> {
        let items = page.items.iter();
        items
            .map(|item| (item.id.as_str(), item.revision.as_deref()))
            .collect()
    }

    #[test]
    fn a_round_is_drained_a_report_a_page() {
        let mut session = session();
        let cut = row("/books/a/", "507 Insufficient Storage");
        let first = multistatus(&(etag("/books/a/1.vcf", "e1") + &cut + &token("t1")));
        let last = multistatus(&(etag("/books/a/2.vcf", "e2") + &token("t2")));

        let ran = enumerate(&mut session, &[first], FIRST);
        assert_eq!(ran.lines(), ["REPORT /books/a/"]);
        assert!(ran.requests[0].contains("<D:sync-token/>"));
        let page1 = page(ran);
        assert_eq!(ids(&page1), [("1.vcf", Some("e1"))]);
        assert!(page1.round && !page1.truncated);
        assert_eq!(page1.cursor.as_deref(), Some(&b"t1"[..]));
        assert_eq!(page1.checkpoint, None);

        let next = PimSyncListing::Round {
            cursor: page1.cursor.as_deref(),
            band: false,
        };
        let ran = enumerate(&mut session, &[last], next);
        assert!(ran.requests[0].contains("<D:sync-token>t1</D:sync-token>"));
        let page2 = page(ran);
        assert_eq!(ids(&page2), [("2.vcf", Some("e2"))]);
        assert!(page2.round);
        assert_eq!(page2.cursor, None);
        assert_eq!(page2.checkpoint.as_deref(), Some(&b"t2"[..]));
    }

    #[test]
    fn a_delta_states_what_changed_and_what_is_gone() {
        let mut session = session();
        let rows = etag("/books/a/1.vcf", "e2") + &row("/books/a/2%20b.vcf", "404 Not Found");
        let delta = multistatus(&(rows + &token("t2")));

        let page = page(enumerate(
            &mut session,
            &[delta],
            PimSyncListing::Delta(b"t1"),
        ));
        assert!(!page.round);
        assert_eq!(ids(&page), [("1.vcf", Some("e2"))]);
        assert_eq!(page.gone, ["2 b.vcf"]);
        assert_eq!(page.checkpoint.as_deref(), Some(&b"t2"[..]));
    }

    /// A cut with no token to go on from leaves the listing short.
    #[test]
    fn a_cut_without_a_token_is_told() {
        let mut session = session();
        let cut = row("/books/a/", "507 Insufficient Storage");
        let page = page(enumerate(&mut session, &[multistatus(&cut)], FIRST));
        assert!(page.truncated);
        assert_eq!((page.cursor, page.checkpoint), (None, None));
    }

    #[test]
    fn an_item_in_error_holds_the_checkpoint_back() {
        let mut session = session();
        let rows = etag("/books/a/1.vcf", "e1") + &row("/books/a/2.vcf", "403 Forbidden");
        let page = page(enumerate(
            &mut session,
            &[multistatus(&(rows + &token("t1")))],
            FIRST,
        ));
        assert_eq!(page.errored, [("2.vcf".into(), Some(403))]);
        assert_eq!(page.checkpoint, None);
    }

    /// Stalwart lists the removals of a sibling in a delta.
    #[test]
    fn a_row_of_another_collection_is_skipped() {
        warned();
        let mut session = session();
        let rows = row("/books/b/1.vcf", "404 Not Found") + &row("/books/%61/2.vcf", "404 Gone");
        let delta = multistatus(&(rows + &token("t2")));
        let page = page(enumerate(
            &mut session,
            &[delta],
            PimSyncListing::Delta(b"t1"),
        ));
        assert_eq!(page.gone, ["2.vcf"]);
        let skipped =
            "CardDAV server listed /books/b/1.vcf outside /books/a/ in its listing, skipped";
        assert_eq!(warned(), [skipped]);
    }

    /// An href whose path is opaque, here a whole URL, is neither listed,
    /// nor gone, nor in error: it names nothing of the collection.
    #[test]
    fn a_row_of_an_opaque_href_is_skipped() {
        warned();
        let mut session = session();
        let rows = etag("x:http://other.example/1.vcf", "e1")
            + &row("x:http://other.example/2.vcf", "404 Not Found")
            + &row("x:http://other.example/3.vcf", "403 Forbidden")
            + &etag("x:books/a/4.vcf", "e4");
        let delta = multistatus(&(rows + &token("t2")));
        let page = page(enumerate(
            &mut session,
            &[delta],
            PimSyncListing::Delta(b"t1"),
        ));
        assert_eq!((page.items.len(), page.gone.len()), (0, 0));
        assert_eq!(page.errored, []);
        assert_eq!(page.checkpoint.as_deref(), Some(&b"t2"[..]));
        assert_eq!(warned().len(), 4);
    }

    #[test]
    fn an_href_that_is_no_reference_is_kept() {
        let collection = Url::parse("http://dav.x/books/a/").unwrap();
        assert!(is_member(&collection, "http://dav x/books/b/1.vcf"));
        assert!(!is_member(&collection, "http://dav.x/books/b/1.vcf"));
    }

    #[test]
    fn a_rejected_token_starts_a_round_again() {
        let mut session = session();
        let body = r#"<d:error xmlns:d="DAV:"><d:valid-sync-token/></d:error>"#;
        let refused = response("403 Forbidden", "", body);
        let ran = enumerate(
            &mut session,
            core::slice::from_ref(&refused),
            PimSyncListing::Delta(b"old"),
        );
        assert!(matches!(ran.ok(), PimSyncListed::CursorRejected));

        let ran = enumerate(&mut session, &[refused], FIRST);
        assert!(ran.err().origin.is_some());
    }

    /// A server without the report is listed by `PROPFIND`, at once when a
    /// listing said so, whatever the checkpoint.
    #[test]
    fn a_server_without_the_report_is_listed_whole() {
        let mut session = session();
        let body = r#"<d:error xmlns:d="DAV:"><d:supported-report/></d:error>"#;
        let refused = response("403 Forbidden", "", body);
        let rows = etag("/books/a/", "self") + &etag("/books/a/1.vcf", "e1");
        let listed = multistatus(&rows);
        let delta = PimSyncListing::Delta(b"t1");

        let ran = enumerate(&mut session, &[refused, listed.clone()], delta);
        assert_eq!(ran.lines(), ["REPORT /books/a/", "PROPFIND /books/a/"]);
        let page1 = page(ran);
        assert!(page1.round);
        assert_eq!(ids(&page1), [("1.vcf", Some("e1"))]);
        assert_eq!(page1.checkpoint, None);

        let reports = BTreeSet::from(["addressbook-query".into()]);
        session.addressbook_reports.insert("a".into(), reports);
        let ran = enumerate(&mut session, &[listed], delta);
        assert_eq!(ran.lines(), ["PROPFIND /books/a/"]);
        assert!(page(ran).round);
    }

    /// The reports are cached under the decoded id, a caller may address
    /// the collection by the segment as served.
    #[test]
    fn the_reports_are_found_under_either_spelling() {
        let reports = BTreeMap::from([("My Cal".into(), BTreeSet::new())]);
        assert!(!may_sync(&reports, "My Cal"));
        assert!(!may_sync(&reports, "My%20Cal"));
        assert!(may_sync(&reports, "other"));
    }

    #[test]
    fn no_head_is_listed() {
        let head = PimSyncListing::Head(PimSyncHead::Delta(b"t1"));
        let ran = enumerate(&mut session(), &[], head);
        assert!(matches!(ran.ok(), PimSyncListed::NoHead));
    }

    #[test]
    fn items_are_listed_alone() {
        let card = "<d:getetag>\"e1\"</d:getetag><c:address-data>one</c:address-data>";
        let rows = found("/books/a/1.vcf", card)
            + &row("/books/a/2.vcf", "404 Not Found")
            + &row("/books/a/3.vcf", "403 Forbidden");
        let items = PimSyncListing::Items(&["1.vcf", "2.vcf", "3.vcf"]);
        let page = page(enumerate(&mut session(), &[multistatus(&rows)], items));
        assert_eq!(ids(&page), [("1.vcf", Some("e1"))]);
        assert_eq!(page.errored, [("3.vcf".into(), Some(403))]);
    }

    /// Each body goes over with its ETag; a 404 is gone, another refusal
    /// unanswered.
    #[test]
    fn a_fetch_hands_the_bodies_over() {
        let config = config();
        let card = "<d:getetag>\"e1\"</d:getetag><c:address-data>one</c:address-data>";
        let rows = found("/books/a/1.vcf", card)
            + &row("/books/a/2.vcf", "404 Not Found")
            + &row("/books/a/3.vcf", "403 Forbidden");
        let mut session = session();
        let params = |ids| PimSyncFetchParams {
            domain: PimDomain::Contact,
            collection: "a",
            ids,
        };

        let asked = params(&["1.vcf", "2.vcf", "3.vcf"]);
        let fetch = PimSync::fetch(&config, IO, &mut session, &asked);
        let ran = hand(&[multistatus(&rows)], fetch);
        assert_eq!(ran.bodies, ["1.vcf: one @e1"]);
        assert_eq!(ran.ok(), ["2.vcf"]);

        let nothing = params(&[]);
        let ran = hand(&[], PimSync::fetch(&config, IO, &mut session, &nothing));
        assert!(ran.ok().is_empty());

        let climbing = params(&["../b/1.vcf"]);
        let ran = hand(&[], PimSync::fetch(&config, IO, &mut session, &climbing));
        assert!(ran.err().origin.is_some());
    }

    /// CalDAV reads its own home set, reports and multiget.
    #[test]
    fn a_calendar_is_synced_alike() {
        let config = CaldavPimConfig {
            root: WebdavPimRoot::Home(Url::parse("http://dav.x/cal/").unwrap()),
            alpn: Vec::new(),
            auth: WebdavPimAuth::Header,
            profile: NetProfile::default(),
            warn,
        };
        let secret = Some("Custom abc".into());
        let mut session = hand(&[], config.session_open(IO, secret)).ok();
        let params = PimSyncParams {
            domain: PimDomain::Calendar,
            collection: "w",
            listing: FIRST,
            scope: PimSyncScope::default(),
            held: PimSyncHeld {
                ids: &BTreeSet::new(),
                checkpoint: None,
                coverage: None,
            },
            size: 10,
        };
        let rows = etag("/cal/w/1.ics", "e1") + &token("t1");
        let listed = PimSync::enumerate(&config, IO, &mut session, &params);
        let ran = hand(&[multistatus(&rows)], listed);
        assert_eq!(ran.lines(), ["REPORT /cal/w/"]);
        assert_eq!(ran.header(0, "authorization"), Some("Custom abc"));
        assert_eq!(ids(&page(ran)), [("1.ics", Some("e1"))]);

        let item = "<d:getetag>\"e1\"</d:getetag><l:calendar-data>one</l:calendar-data>";
        let params = PimSyncFetchParams {
            domain: PimDomain::Calendar,
            collection: "w",
            ids: &["1.ics"],
        };
        let fetch = PimSync::fetch(&config, IO, &mut session, &params);
        let ran = hand(&[multistatus(&found("/cal/w/1.ics", item))], fetch);
        assert_eq!(ran.bodies, ["1.ics: one @e1"]);
    }
}
