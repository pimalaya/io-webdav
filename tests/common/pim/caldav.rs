//! # io-pim CalDAV binding flow
//!
//! The capabilities of [`CaldavPimConfig`] run as an application runs them.
//!
//! [`caldav`] works in a calendar it creates and deletes, or in one of the
//! account for a provider refusing to create any, which then holds events
//! alone:
//!
//! ```text
//! CALENDAR LIST, CREATE, CREATE again (duplicate), UPDATE, LIST
//!   → EVENT ADD (x3) and a to-do, ADD again (name, then UID)
//!   → EVENT LIST by kind, by window, by UID, then page by page
//!   → EVENT GET, UPDATE ungated, UPDATE stale (refused), UPDATE gated
//!   → EVENT DELETE, GET and UPDATE (not found)
//!   → CALENDAR DELETE, UPDATE (not found)
//! ```
//!
//! What a run creates is torn down on the failing path too, see
//! [`with_cleanup`].

use io_pim::{
    backends::PimBackends,
    calendar::{
        PimComponentKind, PimEventAddParams, PimEventDeleteParams, PimEventListParams,
        PimEventScope, PimEventUpdateParams, PimEventWindow,
    },
    collection::{
        PimCollection, PimCollectionCreateParams, PimCollectionDeleteParams,
        PimCollectionListParams, PimCollectionUpdateParams, PimItem, PimItemAddParams,
        PimItemAdded, PimItemDeleteParams, PimItemGetParams, PimItemUpdateParams,
    },
    endpoint::PimEndpoint,
    error::{PimError, PimErrorCode},
    run::PimRun,
};
use io_webdav::pim::{WebdavPimAuth, WebdavPimRoot, caldav::CaldavPimConfig};
use pimalaya_config::secret::Secret;
use secrecy::SecretString;

use crate::common::{
    live::{build_ics, config, report_leftover, unique_suffix, with_cleanup},
    pim::{App, PimChecks, assert_code, chain},
};

/// An application holding one account, and what a run created in it.
struct PimLive {
    app: App<'static>,
    backends: PimBackends<PimEndpoint<CaldavPimConfig>>,
    calendar: Option<String>,
    items: Vec<(String, String)>,
}

impl PimLive {
    fn new(server: &str, auth: WebdavPimAuth, secret: Option<&str>) -> Self {
        let account = CaldavPimConfig {
            root: WebdavPimRoot::Server(server.into()),
            alpn: vec!["http/1.1".into()],
            auth,
            profile: Default::default(),
            warn: |warning| eprintln!("{warning}"),
        };
        let secret = secret.map(|secret| Secret::Raw(SecretString::from(secret)));
        let mut backends = PimBackends::new();
        backends.push("caldav", PimEndpoint::new(account, secret));

        Self {
            app: App::new(&config()),
            backends,
            calendar: None,
            items: Vec::new(),
        }
    }

    fn calendars(&mut self) -> Result<Vec<PimCollection>, PimError> {
        let params = PimCollectionListParams;
        let listed = self.app.calendar_list(&mut self.backends, &params)?;
        Ok(listed.collections)
    }

    /// Adds `ical` to `calendar`, kept for the teardown.
    fn add(
        &mut self,
        calendar: &str,
        name: Option<&str>,
        ical: &str,
    ) -> Result<PimItemAdded, PimError> {
        let params = PimEventAddParams {
            item: PimItemAddParams {
                collection: calendar,
                contents: ical.as_bytes(),
            },
            name,
            send_updates: None,
        };
        let added = self.app.event_add(&mut self.backends, &params)?;
        self.items.push((calendar.into(), added.id.clone()));
        Ok(added)
    }

    /// The items of `calendar` of `kind` in `scope`, and whether others
    /// follow; none unreadable.
    fn list(
        &mut self,
        calendar: &str,
        kind: Option<PimComponentKind>,
        scope: PimEventScope<'_>,
    ) -> (Vec<PimItem>, bool) {
        let params = PimEventListParams {
            calendar,
            kind,
            scope,
        };
        let listed = self.app.event_list(&mut self.backends, &params);
        let listed = listed.unwrap_or_else(|err| panic!("EVENT LIST: {}", chain(&err)));
        assert!(listed.errors.is_empty(), "{:?}", listed.errors);
        (listed.items, listed.more)
    }

    /// Whether a listing of `calendar` holds the item `id`.
    fn lists(
        &mut self,
        calendar: &str,
        kind: Option<PimComponentKind>,
        scope: PimEventScope<'_>,
        id: &str,
    ) -> bool {
        let (items, _) = self.list(calendar, kind, scope);
        items.iter().any(|item| item.id == id)
    }

    fn get(&mut self, calendar: &str, id: &str) -> Result<PimItem, PimError> {
        let params = PimItemGetParams {
            collection: calendar,
            id,
        };
        let read = self.app.event_get(&mut self.backends, &params)?;
        Ok(read.item)
    }

    /// The version of the event `id`: what its GET states, else, Google
    /// stating none there, what the listing does.
    fn version(&mut self, calendar: &str, id: &str) -> String {
        let read = self.get(calendar, id);
        let read = read.unwrap_or_else(|err| panic!("EVENT GET: {}", chain(&err)));
        if let Some(etag) = read.etag {
            return etag;
        }

        let event = Some(PimComponentKind::Event);
        let (items, _) = self.list(calendar, event, page(0, None));
        let item = items.into_iter().find(|item| item.id == id);
        item.and_then(|item| item.etag).expect("etag")
    }

    fn update(
        &mut self,
        calendar: &str,
        id: &str,
        ical: &str,
        if_match: Option<&str>,
    ) -> Result<(), PimError> {
        let params = PimEventUpdateParams {
            item: PimItemUpdateParams {
                collection: calendar,
                id,
                contents: ical.as_bytes(),
                if_match,
                read: None,
            },
            send_updates: None,
        };
        self.app.event_update(&mut self.backends, &params)?;
        Ok(())
    }

    fn delete(&mut self, calendar: &str, id: &str, if_match: Option<&str>) -> Result<(), PimError> {
        let params = PimEventDeleteParams {
            item: PimItemDeleteParams {
                collection: calendar,
                id,
                if_match,
            },
            send_updates: None,
        };
        self.app.event_delete(&mut self.backends, &params)?;
        Ok(())
    }

    /// Removes what the run left, then closes the session.
    fn cleanup(&mut self) {
        for (calendar, id) in std::mem::take(&mut self.items) {
            match self.delete(&calendar, &id, None) {
                Ok(()) => {}
                Err(err) if matches!(err.code, PimErrorCode::EventNotFound) => {}
                Err(err) => report_leftover("item", &id, &err),
            }
        }

        if let Some(id) = self.calendar.take() {
            let params = PimCollectionDeleteParams { id: &id };
            let deleted = self.app.calendar_delete(&mut self.backends, &params);
            if let Err(err) = deleted {
                report_leftover("calendar", &id, &err);
            }
        }

        self.app.close(&mut self.backends).expect("close");
    }
}

/// Every capability on the account behind `server`, in the calendar
/// `existing`, else in one created for the run.
pub fn caldav(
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
            Some(calendar) => events(live, calendar, false, checks),
            None => {
                let calendar = calendar(live);
                events(live, &calendar, true, checks);
                calendar_delete(live, &calendar);
            }
        },
        PimLive::cleanup,
    );
}

/// Creates a calendar, refused twice, then updates it.
fn calendar(live: &mut PimLive) -> String {
    let id = format!("io-webdav-pim-{}", unique_suffix());
    let params = PimCollectionCreateParams {
        id: Some(&id),
        name: "io-webdav PIM",
        description: Some("Created by a test"),
        color: Some("#00ff00"),
    };

    let created = live.app.calendar_create(&mut live.backends, &params);
    let created = created.unwrap_or_else(|err| panic!("CALENDAR CREATE: {}", chain(&err)));
    live.calendar = Some(id.clone());
    assert_eq!(created.id, id);
    assert!(created.notes.is_empty(), "{:?}", created.notes);

    let again = live.app.calendar_create(&mut live.backends, &params);
    assert_code(again, PimErrorCode::CalendarDuplicate, "CREATE again");

    let params = PimCollectionUpdateParams {
        id: &id,
        name: Some("io-webdav PIM renamed"),
        description: Some(None),
        color: Some(Some("#0000ff")),
    };
    let updated = live.app.calendar_update(&mut live.backends, &params);
    updated.unwrap_or_else(|err| panic!("CALENDAR UPDATE: {}", chain(&err)));

    let listed = live.calendars();
    let listed = listed.unwrap_or_else(|err| panic!("CALENDAR LIST: {}", chain(&err)));
    let calendar = listed.iter().find(|calendar| calendar.id == id);
    let calendar = calendar.expect("the calendar created is not listed");
    assert_eq!(calendar.name, "io-webdav PIM renamed");
    assert_eq!(calendar.description, None);
    let color = calendar.color.as_deref().expect("colour");
    assert!(color.to_lowercase().starts_with("#0000ff"), "{color}");
    id
}

/// Deletes the calendar, which is then not there to update.
fn calendar_delete(live: &mut PimLive, id: &str) {
    let params = PimCollectionDeleteParams { id };
    let deleted = live.app.calendar_delete(&mut live.backends, &params);
    deleted.unwrap_or_else(|err| panic!("CALENDAR DELETE: {}", chain(&err)));
    live.calendar = None;
    live.items.clear();

    let params = PimCollectionUpdateParams {
        id,
        name: Some("io-webdav PIM gone"),
        description: None,
        color: None,
    };
    let updated = live.app.calendar_update(&mut live.backends, &params);
    assert_code(updated, PimErrorCode::CalendarNotFound, "UPDATE deleted");
}

/// Every event capability in `calendar`, which holds the items of the run
/// alone when it is `own`: a to-do is then added too, and the pages are
/// compared to the whole.
fn events(live: &mut PimLive, calendar: &str, own: bool, checks: PimChecks) {
    let suffix = unique_suffix();
    let uid = |n: usize| format!("io-webdav-pim-{suffix}-{n}");
    let name = format!("{}.ics", uid(0));
    let event = Some(PimComponentKind::Event);

    let ids = Vec::from_iter((0..3).map(|n| {
        let name = (n == 0).then_some(name.as_str());
        let added = live.add(calendar, name, &build_ics(&uid(n), &format!("PIM {n}")));
        added
            .unwrap_or_else(|err| panic!("EVENT ADD: {}", chain(&err)))
            .id
    }));

    if checks.duplicate {
        assert_eq!(ids[0], name);
        let ical = build_ics(&uid(0), "PIM duplicate");
        let added = live.add(calendar, Some(&name), &ical);
        assert_code(added, PimErrorCode::ItemDuplicate, "ADD a name twice");
        let added = live.add(calendar, None, &ical);
        assert_code(added, PimErrorCode::ItemDuplicate, "ADD a UID twice");
    }

    let (whole, more) = live.list(calendar, event, page(0, None));
    assert!(!more);
    for id in &ids {
        assert!(whole.iter().any(|item| item.id == *id), "{id} not listed");
    }

    let (first, more) = live.list(calendar, event, page(0, Some(2)));
    assert_eq!(first.len(), 2);
    assert!(more);

    if own {
        assert_eq!(whole.len(), 3);
        let (last, more) = live.list(calendar, event, page(2, Some(2)));
        assert!(!more);
        assert_eq!(whole, Vec::from_iter(first.into_iter().chain(last)));
        if checks.todo {
            kinds(live, calendar, &uid(3));
        }
    }

    let id = ids[0].as_str();
    windows(live, calendar, id);
    assert!(live.lists(calendar, event, PimEventScope::Uid(&uid(0)), id));

    let stale = live.version(calendar, id);
    let read = live.get(calendar, id);
    let read = read.unwrap_or_else(|err| panic!("EVENT GET: {}", chain(&err)));
    let ical = String::from_utf8(read.contents.expect("contents")).unwrap();
    assert!(ical.contains("PIM 0"), "{ical}");

    let renamed = ical.replace("PIM 0", "PIM renamed");
    let updated = live.update(calendar, id, &renamed, None);
    updated.unwrap_or_else(|err| panic!("EVENT UPDATE: {}", chain(&err)));

    if checks.if_match {
        let refused = live.update(calendar, id, &ical, Some(&stale));
        assert_code(refused, PimErrorCode::PreconditionFailed, "UPDATE stale");
    }

    let read = live.get(calendar, id).expect("EVENT GET after the update");
    let current = String::from_utf8(read.contents.expect("contents")).unwrap();
    assert!(current.contains("PIM renamed"), "{current}");
    let etag = live.version(calendar, id);

    let again = current.replace("PIM renamed", "PIM again");
    let updated = live.update(calendar, id, &again, Some(&etag));
    updated.unwrap_or_else(|err| panic!("EVENT UPDATE gated: {}", chain(&err)));

    let etag = live.version(calendar, id);
    let deleted = live.delete(calendar, id, Some(&etag));
    deleted.unwrap_or_else(|err| panic!("EVENT DELETE: {}", chain(&err)));
    let gone = live.get(calendar, id);
    assert_code(gone, PimErrorCode::EventNotFound, "GET deleted");

    if checks.missing {
        let updated = live.update(calendar, id, &again, None);
        assert_code(updated, PimErrorCode::EventNotFound, "UPDATE deleted");
        let gone = live.get(calendar, id);
        assert_code(gone, PimErrorCode::EventNotFound, "GET after the UPDATE");
    }
}

/// A to-do among three events, listed under its kind and under none.
fn kinds(live: &mut PimLive, calendar: &str, uid: &str) {
    let todo = build_ics(uid, "PIM to-do");
    let todo = todo.replace("VEVENT", "VTODO").replace("DTEND", "DUE");
    let id = live.add(calendar, None, &todo);
    let id = id
        .unwrap_or_else(|err| panic!("TO-DO ADD: {}", chain(&err)))
        .id;

    let rows = [
        (None, 4),
        (Some(PimComponentKind::Event), 3),
        (Some(PimComponentKind::Todo), 1),
        (Some(PimComponentKind::Journal), 0),
        (Some(PimComponentKind::Other), 0),
    ];
    for (kind, count) in rows {
        let (items, _) = live.list(calendar, kind, page(0, None));
        assert_eq!(items.len(), count, "{kind:?}");
        let (paged, more) = live.list(calendar, kind, page(0, Some(4)));
        assert_eq!((paged, more), (items, false), "{kind:?}");
    }

    let todo = Some(PimComponentKind::Todo);
    assert!(live.lists(calendar, todo, page(0, None), &id));
    let within = window(Some("2026-01-01T12:30:00Z"), None);
    assert!(live.lists(calendar, todo, within, &id));
}

/// The event `id`, from 12:00 to 13:00 UTC on 2026-01-01, is in the windows
/// it overlaps, both ends excluded.
fn windows(live: &mut PimLive, calendar: &str, id: &str) {
    let rows = [
        (Some("2026-01-01T12:59:00Z"), None, true),
        (None, Some("2026-01-01T12:01:00Z"), true),
        (
            Some("2026-01-01T12:15:00Z"),
            Some("2026-01-01T12:30:00Z"),
            true,
        ),
        (
            Some("2026-01-01T13:00:00Z"),
            Some("2026-01-02T00:00:00Z"),
            false,
        ),
        (
            Some("2025-12-31T00:00:00Z"),
            Some("2026-01-01T12:00:00Z"),
            false,
        ),
    ];

    for (start, end, held) in rows {
        let event = Some(PimComponentKind::Event);
        let listed = live.lists(calendar, event, window(start, end), id);
        assert_eq!(listed, held, "{start:?} {end:?}");
    }
}

fn page<'a>(skip: usize, take: Option<usize>) -> PimEventScope<'a> {
    PimEventScope::Page { skip, take }
}

fn window<'a>(start: Option<&str>, end: Option<&str>) -> PimEventScope<'a> {
    let read = |bound: Option<&str>| bound.map(|bound| bound.parse().expect("an instant"));
    PimEventScope::Window(PimEventWindow {
        start: read(start),
        end: read(end),
        zone: None,
    })
}

/// The openings a server refuses: a wrong password, and no credential, said
/// to be what the account configures.
pub fn caldav_refused(server: &str, username: &str) {
    let _ = env_logger::try_init();
    let basic = WebdavPimAuth::Basic {
        username: username.into(),
    };

    let mut live = PimLive::new(server, basic, Some("not the password"));
    assert_code(live.calendars(), PimErrorCode::Secret, "a wrong password");

    let mut live = PimLive::new(server, WebdavPimAuth::None, None);
    let err = live.calendars().expect_err("no credential");
    assert_eq!(err.code.name(), "secret", "{}", chain(&err));
    assert!(err.text.contains("the account configures no `auth`"));
}
