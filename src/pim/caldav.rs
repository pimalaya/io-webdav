//! # CalDAV
//!
//! CalDAV (RFC 4791) as a backend of io-pim's contract:
//! [`CaldavPimConfig`] lists, creates, updates and deletes the calendars of
//! an account, and lists, reads, adds, updates and deletes the items they
//! hold, on the [`WebdavSession`] its caller lends.
//!
//! It opens the session with the secret given in clear, discovering the
//! calendar home set from a server or taking it as given, and closes it by
//! closing its connections (`PimSessionOpen`); the HTTP layer reconnecting
//! itself, the session is never lost. The caller may also run any command
//! of [`WebdavRun`](crate::client::WebdavRun) on it.
//!
//! The server filters a listing by kind and by window of time. It chooses
//! by itself whom it mails about a write (RFC 6638): the `send_updates` of
//! a write is not read. It searches no event.
//!
//! An id that names no resource is refused before any request. A caller
//! keeping its session behind an endpoint, which opens one first, refuses
//! it before connecting with [`caldav_calendar_id_check`],
//! [`caldav_calendar_new_id_check`] and [`caldav_event_id_check`].

use core::result;

use alloc::{
    collections::BTreeSet,
    format,
    string::{String, ToString},
    vec::Vec,
};

use io_free::io::Io;
use io_net::{NetIo, connect::NetProfile};
use io_pim::{
    calendar::{
        PimCalendarCreate, PimCalendarDelete, PimCalendarList, PimCalendarUpdate, PimComponentKind,
        PimEventAdd, PimEventAddParams, PimEventDelete, PimEventDeleteParams, PimEventGet,
        PimEventList, PimEventListParams, PimEventScope, PimEventSearch, PimEventUpdate,
        PimEventUpdateParams, PimEventWindow, pim_component_kind_may_hold,
    },
    capability::{
        PimCapabilities, PimCapability as C,
        PimSupport::{self, Full, Server},
    },
    collection::{
        PimCollection, PimCollectionCreateParams, PimCollectionCreated, PimCollectionDeleteParams,
        PimCollectionDeleted, PimCollectionListParams, PimCollectionUpdateParams,
        PimCollectionUpdated, PimCollections, PimItem, PimItemAdded, PimItemDeleteParams,
        PimItemDeleted, PimItemGetParams, PimItemRead, PimItemUpdateParams, PimItemUpdated,
        PimItems, PimNote,
    },
    error::{PimError, PimErrorCode, Result},
    session::{PimBackend, PimSessionOpen},
    sync::{
        PimSync, PimSyncBodyIo, PimSyncFetchParams, PimSyncListed, PimSyncListing, PimSyncParams,
    },
};
use io_random::RandomIo;
use secrecy::SecretString;

use crate::{
    client::{
        WebdavSession, check_properties_accepted, check_resource_ids, error::WebdavClientError,
    },
    pim::{
        WebdavPimAuth, WebdavPimListed, WebdavPimRoot, WebdavPimService, is_missing, item, refused,
        sync::{WebdavPimBodies, WebdavPimSync, may_sync},
        uuid_v4,
    },
    rfc4791::{
        calendar::{
            CaldavCalendar, CaldavCalendarPatch, create::caldav_calendar_create,
            delete::caldav_calendar_delete, list::caldav_calendar_list,
            update::caldav_calendar_update,
        },
        item::{
            create::caldav_item_create,
            delete::caldav_item_delete,
            enumerate::caldav_item_enum,
            list::caldav_item_list,
            multiget::{CaldavItemMultigetOk, caldav_item_multiget},
            read::{CaldavItemBody, caldav_item_read},
            update::caldav_item_update,
        },
    },
    rfc4918::{
        check_collection_id, check_resource_id, collection_path, send::WebdavSendError,
        typed::WebdavUnreadableEntry,
    },
};

/// What tells CalDAV from another service.
const CALDAV: WebdavPimService = WebdavPimService {
    name: "CalDAV",
    well_known: "caldav",
    item: "item",
    unreadable: PimErrorCode::EventUnreadable,
    invalid: PimErrorCode::EventInvalid,
    refusals: &[
        "supported-calendar-data",
        "valid-calendar-data",
        "valid-calendar-object-resource",
        "supported-calendar-component",
        "icalendar",
        "vcalendar",
    ],
};

/// The CalDAV account: where its calendars are, the protocols an `https`
/// connection offers through ALPN and how every request authenticates. It
/// serves the capabilities on the session its caller lends, on which the
/// caller may also run any WebDAV command.
#[derive(Clone, Debug)]
pub struct CaldavPimConfig {
    /// Where the calendars are.
    pub root: WebdavPimRoot,
    /// The protocols an `https` connection offers through ALPN.
    pub alpn: Vec<String>,
    /// How every request authenticates.
    pub auth: WebdavPimAuth,
    /// The network settings (TLS, proxy) every request connects with, as
    /// the application numbers them in its net module: the session opened
    /// carries it ([`WebdavSession::profile`]).
    pub profile: NetProfile,
    /// Told each thing a user must know, as it happens: the discovery moved
    /// the server to another origin, which now receives the credential, or
    /// ignored a redirect; a sync skipped a row naming no member.
    pub warn: fn(&str),
}

impl CaldavPimConfig {
    /// The error of a command the caller ran itself on the session, coded
    /// and worded as those of the capabilities are.
    pub fn error(&self, err: WebdavClientError) -> PimError {
        CALDAV.explained(&self.auth, CALDAV.failed(err))
    }

    /// The code [`error`](Self::error) gives `err`, read without taking
    /// it: `event-invalid` when the server refuses the contents of an item
    /// and not the request.
    pub fn error_code(err: &WebdavClientError) -> PimErrorCode {
        CALDAV.error_code(err)
    }

    /// The id and the error of an item a multistatus the caller asked
    /// itself lists without its data, as a listing of the capabilities
    /// gives them.
    ///
    /// The code is that of the status of the item, else of the first
    /// property refused naming one, else `event-unreadable`; each property
    /// refused is a source.
    pub fn unreadable_error(entry: WebdavUnreadableEntry) -> (Option<String>, PimError) {
        CALDAV.unreadable(entry)
    }

    /// The failure of a request on an item, coded not found when the server
    /// holds no such item, in the words of the server.
    fn event_error(&self, err: WebdavClientError) -> PimError {
        let missing = is_missing(&err);
        let mut err = self.error(err);

        if missing {
            err.code = PimErrorCode::EventNotFound;
        }

        err
    }

    /// The failure of the read of the item `id`: not found as
    /// [`lacks_event`] tells, in the words of the server.
    fn read_error(&self, calendar: &str, id: &str, err: WebdavClientError) -> PimError {
        let missing = lacks_event(&err);
        let mut err = CALDAV.failed(err);

        if missing {
            err.code = PimErrorCode::EventNotFound;
            return err;
        }

        let code = err.code;
        let text = format!("Read item `{id}` from calendar `{calendar}`");
        CALDAV.explained(&self.auth, err.wrap(code, text))
    }

    /// The failure of a `PUT`, a refused iCalendar said so over the answer
    /// of the server.
    fn write_error(&self, err: WebdavClientError) -> PimError {
        let invalid = CALDAV.is_invalid(&err);
        let err = self.error(err);

        match invalid {
            true => {
                let code = err.code;
                err.wrap(code, "The server rejected the iCalendar as invalid")
            }
            false => err,
        }
    }

    /// The failure of the `PUT` adding the item `id`, a duplicate when the
    /// calendar holds a resource of that name (412 to `If-None-Match: *`).
    fn add_error(&self, calendar: &str, id: &str, err: WebdavClientError) -> PimError {
        match is_stale(&err) {
            true => {
                let text =
                    format!("Calendar `{calendar}` already holds `{id}`; update that item instead");
                self.error(err).wrap(PimErrorCode::ItemDuplicate, text)
            }
            false => self.write_error(err),
        }
    }

    /// The failure of the `PUT` replacing an item.
    fn update_error(&self, err: WebdavClientError) -> PimError {
        match is_missing(&err) {
            true => self.event_error(err),
            false => self.write_error(err),
        }
    }

    /// A page of the items `filter` keeps in the calendar at `path`: every
    /// item is enumerated, then the bodies of the page read at once.
    ///
    /// One place past the page is read too: it tells whether others follow.
    async fn event_page<V: NetIo>(
        &self,
        io: Io<V>,
        session: &mut WebdavSession,
        calendar: &str,
        filter: &str,
        (skip, take): (usize, usize),
    ) -> result::Result<PimItems, WebdavClientError> {
        let path = session.calendar_path(calendar)?;
        let enumerate = session.run(io, async |http, base, auth, ua| {
            caldav_item_enum(http, base, auth, ua, &path, filter).await
        });

        let listed = enumerate.await?;
        let refs = listed.refs.into_iter().skip(skip);
        let refs = refs.take(take.saturating_add(1));
        let places = Vec::from_iter(refs.map(|reference| reference.id));
        let mut errors = Vec::new();

        if listed.truncated && skip == 0 {
            errors.push(CALDAV.truncated());
        }

        if places.is_empty() {
            return Ok(PimItems {
                errors,
                ..Default::default()
            });
        }

        let ids = Vec::from_iter(places.iter().map(String::as_str));
        check_resource_ids(&ids)?;
        let multiget = session.run(io, async |http, base, auth, ua| {
            caldav_item_multiget(http, base, auth, ua, &path, &ids).await
        });

        let (mut items, refused) = placed(calendar, &places, multiget.await?);
        errors.extend(refused);

        let past = places.get(take);
        if past.is_some() {
            items.retain(|item| past != Some(&item.id));
            errors.retain(|(id, _)| id.as_ref() != past);
        }

        Ok(PimItems {
            items,
            more: past.is_some(),
            errors,
            ..Default::default()
        })
    }

    /// Every item `filter` keeps in the calendar, read at once.
    async fn events<V: NetIo>(
        &self,
        io: Io<V>,
        session: &mut WebdavSession,
        calendar: &str,
        filter: &str,
    ) -> result::Result<WebdavPimListed, WebdavClientError> {
        let path = session.calendar_path(calendar)?;
        let list = session.run(io, async |http, base, auth, ua| {
            caldav_item_list(http, base, auth, ua, &path, filter).await
        });

        let listed = list.await?;
        let items = listed.items.into_iter();
        let items = items.map(|entry| item(calendar, entry.id, entry.etag, entry.data));

        Ok(WebdavPimListed {
            items: items.collect(),
            unreadable: listed.unreadable,
            truncated: listed.truncated,
        })
    }
}

impl PimBackend for CaldavPimConfig {
    type Session = WebdavSession;
}

impl<V: NetIo> PimSessionOpen<V> for CaldavPimConfig {
    /// Builds the session on the header [`WebdavPimAuth`] makes of
    /// `secret`. The home set is discovered from a server, a failure
    /// closing the connections; one given is taken as it is, no request
    /// sent.
    async fn session_open(&self, io: Io<V>, secret: Option<SecretString>) -> Result<WebdavSession> {
        let http_auth = self.auth.header(secret).map_err(|err| {
            let text = "Cannot authenticate to CalDAV with Basic";
            err.wrap(PimErrorCode::Backend, text)
        })?;
        let mut session = CALDAV.session(&self.root, http_auth)?;
        session.layer.alpn = self.alpn.clone();
        session.profile = self.profile;

        if let WebdavPimRoot::Home(home) = &self.root {
            session.calendar_home_set = Some(home.clone());
            return Ok(session);
        }

        if let WebdavPimRoot::Server(_) = &self.root {
            CALDAV.probe(io, &mut session, self.warn).await;
        }

        if let Err(err) = session.calendar_home_discover(io).await {
            let _ = session.layer.close(io).await;
            return Err(self.error(err));
        }

        Ok(session)
    }

    /// Nothing: the HTTP layer reconnects itself.
    async fn session_keep(&self, _io: Io<V>, _session: &mut WebdavSession) -> Result<()> {
        Ok(())
    }

    /// Closes every connection of the HTTP layer.
    async fn session_close(&self, io: Io<V>, mut session: WebdavSession) -> Result<()> {
        let closed = session.layer.close(io).await;
        closed.map_err(|err| PimError::caused(PimErrorCode::Session, &err))
    }
}

/// CalDAV (RFC 4791).
impl PimCapabilities for CaldavPimConfig {
    const CAPABILITIES: &'static [(C, PimSupport)] = &[
        (C::CalendarList, Full),
        (
            C::CalendarCreate,
            Server("the server may refuse to create a calendar"),
        ),
        (C::CalendarCreateId, Full),
        (C::CalendarUpdate, Full),
        (
            C::CalendarDelete,
            Server("the server may refuse to delete a calendar"),
        ),
        (C::CalendarUpdateDescription, Full),
        (C::CalendarUpdateColor, Full),
        (C::EventList, Full),
        (C::EventRead, Full),
        (C::EventAdd, Full),
        (C::EventUpdate, Full),
        (C::EventDelete, Full),
        (C::EventUpdateIfMatch, Full),
        (C::EventDeleteIfMatch, Full),
    ];
}

impl<V: NetIo> PimCalendarList<V> for CaldavPimConfig {
    /// Every calendar under the home set, by id, its id standing for a name
    /// the server does not give. None is the default one.
    async fn calendar_list(
        &self,
        io: Io<V>,
        session: &mut WebdavSession,
        _params: &PimCollectionListParams,
    ) -> Result<PimCollections> {
        let listed = calendars(io, session).await;
        let listed = listed.map_err(|err| self.error(err))?;
        let collections = listed.into_iter().map(|calendar| PimCollection {
            name: calendar.display_name.unwrap_or_else(|| calendar.id.clone()),
            id: calendar.id,
            description: calendar.description,
            color: calendar.color,
            default: false,
        });

        Ok(PimCollections {
            collections: collections.collect(),
        })
    }
}

impl<V: NetIo + RandomIo> PimCalendarCreate<V> for CaldavPimConfig {
    /// Creates the collection under the id given, else under a random UUID:
    /// a name may hold what a path cannot. A refusal that may be a
    /// duplicate reads the home set to tell, and a colour is read back from
    /// it, a server dropping one without a word.
    async fn calendar_create(
        &self,
        io: Io<V>,
        session: &mut WebdavSession,
        params: &PimCollectionCreateParams<'_>,
    ) -> Result<PimCollectionCreated> {
        let id = match params.id {
            Some(id) => {
                caldav_calendar_new_id_check(id)?;
                id.to_string()
            }
            None => uuid_v4(io).await?,
        };

        let home = session.calendar_home().map_err(|err| self.error(err))?;
        let new = CaldavCalendar {
            id: id.clone(),
            display_name: Some(params.name.to_string()),
            description: params.description.map(ToString::to_string),
            color: params.color.map(ToString::to_string),
            ..Default::default()
        };
        let create = session.run(io, async |http, base, auth, ua| {
            caldav_calendar_create(http, base, auth, ua, &home, &new).await
        });

        if let Err(err) = create.await {
            let err = WebdavClientError::from(err);
            let duplicate = match refused(&err) {
                Some((_, body)) if body.contains("resource-must-be-null") => true,
                Some((405 | 412, _)) => matches!(calendar(io, session, &id).await, Ok(Some(_))),
                _ => false,
            };
            let err = self.error(err);

            return Err(match duplicate {
                true => {
                    let text = format!("Cannot create calendar `{id}`: it exists already");
                    err.wrap(PimErrorCode::CalendarDuplicate, text)
                }
                false => err,
            });
        }

        let mut notes = Vec::new();

        if params.color.is_some() {
            match calendar(io, session, &id).await {
                Ok(Some(CaldavCalendar { color: Some(_), .. })) => {}
                Ok(_) => notes.push(PimNote::ColorDropped),
                Err(err) => notes.push(PimNote::ColorUnread(err.to_string())),
            }
        }

        Ok(PimCollectionCreated { id, notes })
    }
}

impl<V: NetIo> PimCalendarUpdate<V> for CaldavPimConfig {
    /// Writes the properties given and removes those cleared, on a calendar
    /// the home set lists.
    ///
    /// The colour goes first, in a `PROPPATCH` of its own: a server may
    /// keep the rest of one while it ignores a colour, so a colour refused
    /// leaves the calendar as it was.
    async fn calendar_update(
        &self,
        io: Io<V>,
        session: &mut WebdavSession,
        params: &PimCollectionUpdateParams<'_>,
    ) -> Result<PimCollectionUpdated> {
        let id = params.id;
        caldav_calendar_id_check(id)?;

        let listed = calendar(io, session, id).await;
        if listed.map_err(|err| self.error(err))?.is_none() {
            let text = format!("Calendar `{id}` not found");
            return Err(PimError::new(PimErrorCode::CalendarNotFound, text));
        }

        let owned = |value: Option<&str>| value.map(ToString::to_string);

        if let Some(color) = params.color {
            let patch = CaldavCalendarPatch {
                id: id.to_string(),
                color: Some(owned(color)),
                ..Default::default()
            };
            let patched = calendar_patch(io, session, &patch).await;
            patched.map_err(|err| {
                let err = CALDAV.failed(err);
                let code = err.code;
                let text = format!("Write the colour of calendar `{id}`, nothing else written");
                CALDAV.explained(&self.auth, err.wrap(code, text))
            })?;
        }

        if params.name.is_some() || params.description.is_some() {
            let patch = CaldavCalendarPatch {
                id: id.to_string(),
                display_name: params.name.map(|name| Some(name.to_string())),
                description: params.description.map(owned),
                ..Default::default()
            };
            let patched = calendar_patch(io, session, &patch).await;
            patched.map_err(|err| self.error(err))?;
        }

        Ok(PimCollectionUpdated)
    }
}

impl<V: NetIo> PimCalendarDelete<V> for CaldavPimConfig {
    async fn calendar_delete(
        &self,
        io: Io<V>,
        session: &mut WebdavSession,
        params: &PimCollectionDeleteParams<'_>,
    ) -> Result<PimCollectionDeleted> {
        let id = params.id;
        caldav_calendar_id_check(id)?;

        let home = session.calendar_home().map_err(|err| self.error(err))?;
        let delete = session.run(io, async |http, base, auth, ua| {
            caldav_calendar_delete(http, base, auth, ua, &home, id).await
        });

        delete.await.map_err(|err| self.error(err.into()))?;
        Ok(PimCollectionDeleted)
    }
}

impl<V: NetIo> PimEventList<V> for CaldavPimConfig {
    /// Lists the items the server keeps of the kind asked, by id.
    ///
    /// A page is cut over an enumeration, an item that could not be read
    /// holding its place. A window is asked of the server within the kind,
    /// where a `time-range` belongs: without a kind, every item is listed.
    /// The items of a `UID` are every one of the kind. No filter names
    /// [`PimComponentKind::Other`]: every item is read, those of another
    /// kind left out, then the page cut.
    async fn event_list(
        &self,
        io: Io<V>,
        session: &mut WebdavSession,
        params: &PimEventListParams<'_>,
    ) -> Result<PimItems> {
        let calendar = params.calendar;
        caldav_calendar_id_check(calendar)?;

        let other = params.kind == Some(PimComponentKind::Other);
        let filter = comp_filter(params);
        let (skip, take) = match params.scope {
            PimEventScope::Page { skip, take } => (skip, take),
            PimEventScope::Window(_) | PimEventScope::Uid(_) => (0, None),
        };

        if let Some(take) = take
            && !other
        {
            let page = self.event_page(io, session, calendar, &filter, (skip, take));
            return page.await.map_err(|err| self.error(err));
        }

        let listed = self.events(io, session, calendar, &filter).await;
        let mut listed = listed.map_err(|err| self.error(err))?;

        if other {
            listed.items.retain(|item| {
                let contents = item.contents.as_deref().unwrap_or_default();
                pim_component_kind_may_hold(contents, PimComponentKind::Other)
            });
        }

        Ok(CALDAV.page(listed, skip, take))
    }
}

impl<V: NetIo> PimEventGet<V> for CaldavPimConfig {
    async fn event_get(
        &self,
        io: Io<V>,
        session: &mut WebdavSession,
        params: &PimItemGetParams<'_>,
    ) -> Result<PimItemRead> {
        let PimItemGetParams { collection, id } = *params;
        caldav_event_id_check(collection, id)?;

        let body = event(io, session, collection, id).await;
        let body = body.map_err(|err| self.read_error(collection, id, err))?;

        Ok(PimItemRead {
            item: item(collection, id.to_string(), body.etag, body.data),
            ..Default::default()
        })
    }
}

impl<V: NetIo + RandomIo> PimEventAdd<V> for CaldavPimConfig {
    /// Creates the resource under the name given, its extension included,
    /// else under a random UUID followed by `.ics`. The id answered is the
    /// one the server names it by when it says so.
    async fn event_add(
        &self,
        io: Io<V>,
        session: &mut WebdavSession,
        params: &PimEventAddParams<'_>,
    ) -> Result<PimItemAdded> {
        let calendar = params.item.collection;
        caldav_calendar_id_check(calendar)?;

        let id = match params.name {
            Some(name) => name.to_string(),
            None => format!("{}.ics", uuid_v4(io).await?),
        };
        check_resource_id(&id).map_err(|err| self.error(err.into()))?;

        let path = session.calendar_path(calendar);
        let path = path.map_err(|err| self.error(err))?;
        let ical = params.item.contents.to_vec();
        let create = session.run(io, async |http, base, auth, ua| {
            caldav_item_create(http, base, auth, ua, &path, &id, ical).await
        });

        let created = create.await;
        let created = created.map_err(|err| self.add_error(calendar, &id, err.into()))?;

        Ok(PimItemAdded {
            id: created.id,
            etag: created.etag,
            ..Default::default()
        })
    }
}

impl<V: NetIo> PimEventUpdate<V> for CaldavPimConfig {
    /// Writes the item over the version given, else over any (`If-Match:
    /// *`), so that a missing item is not created.
    ///
    /// iCloud answers 412 to `*` whatever it holds: the item is then read,
    /// and written over the version read.
    async fn event_update(
        &self,
        io: Io<V>,
        session: &mut WebdavSession,
        params: &PimEventUpdateParams<'_>,
    ) -> Result<PimItemUpdated> {
        let item = &params.item;
        let PimItemUpdateParams { collection, id, .. } = *item;
        caldav_event_id_check(collection, id)?;

        let written = event_put(io, session, item, item.if_match.unwrap_or("*")).await;
        let refused = match written {
            Ok(updated) => return Ok(updated),
            Err(err) if item.if_match.is_none() && is_stale(&err) => err,
            Err(err) => return Err(self.update_error(err)),
        };

        let etag = match event(io, session, collection, id).await {
            Ok(CaldavItemBody {
                etag: Some(etag), ..
            }) => etag,
            Ok(_) => return Err(self.update_error(refused)),
            Err(err) if lacks_event(&err) => {
                let text = format!("Item `{id}` not found in `{collection}`");
                let err = self.error(refused);
                return Err(err.wrap(PimErrorCode::EventNotFound, text));
            }
            Err(err) => return Err(self.error(err)),
        };

        let written = event_put(io, session, item, &etag).await;
        written.map_err(|err| self.update_error(err))
    }
}

impl<V: NetIo> PimEventDelete<V> for CaldavPimConfig {
    async fn event_delete(
        &self,
        io: Io<V>,
        session: &mut WebdavSession,
        params: &PimEventDeleteParams<'_>,
    ) -> Result<PimItemDeleted> {
        let PimItemDeleteParams {
            collection,
            id,
            if_match,
        } = params.item;
        caldav_event_id_check(collection, id)?;

        let path = session.calendar_path(collection);
        let path = path.map_err(|err| self.error(err))?;
        let delete = session.run(io, async |http, base, auth, ua| {
            caldav_item_delete(http, base, auth, ua, &path, id, if_match).await
        });

        delete.await.map_err(|err| self.event_error(err.into()))?;
        Ok(PimItemDeleted::default())
    }
}

/// Unsupported: a caller matches the events it lists.
impl<V> PimEventSearch<V> for CaldavPimConfig {}

/// By `sync-collection` (RFC 6578), else by `PROPFIND`, bodies by multiget.
/// It lists no head: what arrives during a round is in the next delta.
impl<V: NetIo + PimSyncBodyIo> PimSync<V> for CaldavPimConfig {
    async fn enumerate(
        &self,
        io: Io<V>,
        session: &mut WebdavSession,
        params: &PimSyncParams<'_>,
    ) -> Result<PimSyncListed> {
        let collection = params.collection;
        let failed = |err| self.error(err);

        if let PimSyncListing::Items(ids) = params.listing {
            let bodies = bodies(io, session, collection, ids).await;
            return bodies.map(WebdavPimBodies::listed).map_err(failed);
        }

        let sync = WebdavPimSync {
            name: CALDAV.name,
            path: session.calendar_path(collection).map_err(failed)?,
            reports: may_sync(&session.calendar_reports, collection),
            warn: self.warn,
        };
        let listed = sync.enumerate(io, session, params.listing).await;
        listed.map_err(failed)
    }

    async fn fetch(
        &self,
        io: Io<V>,
        session: &mut WebdavSession,
        params: &PimSyncFetchParams<'_>,
    ) -> Result<Vec<String>> {
        let bodies = bodies(io, session, params.collection, params.ids).await;
        let bodies = bodies.map_err(|err| self.error(err))?;
        bodies.hand_over(io).await
    }
}

/// Refuses a calendar id no collection can have (empty, or holding an
/// empty, `.` or `..` segment), not found.
pub fn caldav_calendar_id_check(id: &str) -> Result<()> {
    check_collection_id(id).map_err(|err| {
        let text = format!("Calendar `{id}` not found");
        let err = CALDAV.failed(err.into());
        err.wrap(PimErrorCode::CalendarNotFound, text)
    })
}

/// Refuses the id of a calendar to create that no collection can have.
pub fn caldav_calendar_new_id_check(id: &str) -> Result<()> {
    check_collection_id(id).map_err(|err| {
        let text = format!("Calendar id `{id}` names no CalDAV collection");
        CALDAV.failed(err.into()).wrap(PimErrorCode::Backend, text)
    })
}

/// Refuses a calendar id no collection can have, then an item id no
/// resource can have, not found.
pub fn caldav_event_id_check(calendar: &str, id: &str) -> Result<()> {
    caldav_calendar_id_check(calendar)?;
    check_resource_id(id).map_err(|err| {
        let text = format!("Item `{id}` not found");
        let err = CALDAV.failed(err.into());
        err.wrap(PimErrorCode::EventNotFound, text)
    })
}

/// Whether a write gated on a version, or on none, was refused for it.
fn is_stale(err: &WebdavClientError) -> bool {
    matches!(
        err,
        WebdavClientError::Send(WebdavSendError::HttpStatus { status: 412, .. })
    )
}

/// Whether a read found no item: a 404 or a 410, or the 400 iCloud answers
/// a name it does not take (`<uid>` without `.ics`), a `GET` sending no
/// body to refuse.
fn lacks_event(err: &WebdavClientError) -> bool {
    let refused = matches!(
        err,
        WebdavClientError::Send(WebdavSendError::HttpStatus { status: 400, .. })
    );
    refused || is_missing(err)
}

/// The child filter of the calendar a listing sends, empty to list every
/// kind: the kind, and within it the window, compared to the times of the
/// component it is in (RFC 4791 section 9.7.1).
fn comp_filter(params: &PimEventListParams<'_>) -> String {
    let name = match params.kind {
        Some(PimComponentKind::Event) => "VEVENT",
        Some(PimComponentKind::Todo) => "VTODO",
        Some(PimComponentKind::Journal) => "VJOURNAL",
        Some(PimComponentKind::Other) | None => return String::new(),
    };
    let range = match &params.scope {
        PimEventScope::Window(window) => time_range(window),
        PimEventScope::Page { .. } | PimEventScope::Uid(_) => String::new(),
    };

    format!("<C:comp-filter name=\"{name}\">{range}</C:comp-filter>")
}

/// The `time-range` of `window` (RFC 4791 section 9.9), empty when it has
/// no bound, one of them being required.
fn time_range(window: &PimEventWindow<'_>) -> String {
    let bounds = [("start", window.start), ("end", window.end)];
    let bounds = bounds.into_iter().filter_map(|(name, bound)| {
        let bound = bound?.format("%Y%m%dT%H%M%SZ");
        Some(format!(" {name}=\"{bound}\""))
    });

    match String::from_iter(bounds) {
        bounds if bounds.is_empty() => bounds,
        bounds => format!("<C:time-range{bounds} />"),
    }
}

/// The items and the errors of the bodies fetched for `places`, both in the
/// order of the places: a body of no place is left out, and a place the
/// server answered nothing for is an error too.
fn placed(
    calendar: &str,
    places: &[String],
    fetched: CaldavItemMultigetOk,
) -> (Vec<PimItem>, Vec<(Option<String>, PimError)>) {
    let place = |id: &String| places.iter().position(|place| place == id);

    let items = fetched.items.into_iter();
    let items = items.filter(|entry| places.contains(&entry.id));
    let items = items.map(|entry| item(calendar, entry.id, entry.etag, entry.data));
    let mut items = Vec::from_iter(items);
    items.sort_by_key(|item| place(&item.id));

    let unreadable = fetched.unreadable.into_iter();
    let mut errors = Vec::from_iter(unreadable.map(|entry| CALDAV.unreadable(entry)));

    for id in places {
        let read = items.iter().any(|item| item.id == *id);
        let named = errors.iter().any(|(named, _)| named.as_ref() == Some(id));

        if !read && !named {
            let text = "The server sent nothing for the item";
            let err = PimError::new(PimErrorCode::EventUnreadable, text);
            errors.push((Some(id.clone()), err));
        }
    }
    errors.sort_by_key(|(id, _)| id.as_ref().and_then(place));

    (items, errors)
}

/// Every calendar of the home set, the reports of each cached.
async fn calendars<V: NetIo>(
    io: Io<V>,
    session: &mut WebdavSession,
) -> result::Result<BTreeSet<CaldavCalendar>, WebdavClientError> {
    let home = session.calendar_home()?;
    let list = session.run(io, async |http, base, auth, ua| {
        caldav_calendar_list(http, base, auth, ua, &home).await
    });

    let calendars = list.await?;
    session.cache_calendar_reports(&calendars);
    Ok(calendars)
}

/// The calendar `id` addresses among those the home set lists, if any.
///
/// Ids compare by the path each addresses, the listed `My Cal` and the
/// served `My%20Cal` naming one calendar.
async fn calendar<V: NetIo>(
    io: Io<V>,
    session: &mut WebdavSession,
    id: &str,
) -> result::Result<Option<CaldavCalendar>, WebdavClientError> {
    let listed = calendars(io, session).await?;
    let home = session.calendar_home()?;
    let path = collection_path(&home, id);
    let mut listed = listed.into_iter();
    Ok(listed.find(|calendar| collection_path(&home, &calendar.id) == path))
}

/// Applies `patch`, a property the server refuses or ignores failing it.
async fn calendar_patch<V: NetIo>(
    io: Io<V>,
    session: &mut WebdavSession,
    patch: &CaldavCalendarPatch,
) -> result::Result<(), WebdavClientError> {
    let home = session.calendar_home()?;
    let update = session.run(io, async |http, base, auth, ua| {
        caldav_calendar_update(http, base, auth, ua, &home, patch).await
    });

    check_properties_accepted(update.await?)
}

/// The item `id` of `calendar`, with its version.
async fn event<V: NetIo>(
    io: Io<V>,
    session: &mut WebdavSession,
    calendar: &str,
    id: &str,
) -> result::Result<CaldavItemBody, WebdavClientError> {
    let path = session.calendar_path(calendar)?;
    let read = session.run(io, async |http, base, auth, ua| {
        caldav_item_read(http, base, auth, ua, &path, id).await
    });

    Ok(read.await?)
}

/// Writes the contents of `item` over its version `etag`.
async fn event_put<V: NetIo>(
    io: Io<V>,
    session: &mut WebdavSession,
    item: &PimItemUpdateParams<'_>,
    etag: &str,
) -> result::Result<PimItemUpdated, WebdavClientError> {
    let path = session.calendar_path(item.collection)?;
    let ical = item.contents.to_vec();
    let update = session.run(io, async |http, base, auth, ua| {
        caldav_item_update(http, base, auth, ua, &path, item.id, ical, Some(etag)).await
    });

    Ok(PimItemUpdated {
        etag: update.await?.etag,
        ..Default::default()
    })
}

/// Reads the items `ids` at once, no request sent for none.
async fn bodies<V: NetIo>(
    io: Io<V>,
    session: &mut WebdavSession,
    calendar: &str,
    ids: &[&str],
) -> result::Result<WebdavPimBodies, WebdavClientError> {
    let path = session.calendar_path(calendar)?;
    check_resource_ids(ids)?;

    if ids.is_empty() {
        return Ok(WebdavPimBodies {
            items: Vec::new(),
            unreadable: Vec::new(),
        });
    }

    let multiget = session.run(io, async |http, base, auth, ua| {
        caldav_item_multiget(http, base, auth, ua, &path, ids).await
    });
    let read = multiget.await?;
    let items = read.items.into_iter();

    Ok(WebdavPimBodies {
        items: items.map(|item| (item.id, item.etag, item.data)).collect(),
        unreadable: read.unreadable,
    })
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use io_pim::{
        calendar::{PimEventSearchParams, PimSendUpdates},
        collection::{PimItemAddParams, PimItemSearchParams},
        session::PimSession,
    };
    use url::Url;

    use crate::{
        pim::{caldav::*, hand::*},
        rfc4918::WebdavPropFailure,
    };

    const EVENT: &[u8] = b"BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:e1\r\n\
        DTSTART:20261221T090000Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    /// The UUID the random bytes of [`hand`] give.
    const MINTED: &str = "ffffffff-ffff-4fff-bfff-ffffffffffff";

    /// Ids addressing the collection of an item, its parent or the root.
    const CLIMBING: &[&str] = &["", ".", "..", "a/../..", "a//b", "%2e%2e"];

    /// The entry of a listing cut short.
    const TRUNCATED: &str = "<d:response><d:href>/cal/a/</d:href>\
        <d:status>HTTP/1.1 507 Insufficient Storage</d:status></d:response>";

    const ADD: PimEventAddParams<'static> = PimEventAddParams {
        item: PimItemAddParams {
            collection: "a",
            contents: EVENT,
        },
        name: Some("e1%40x.org.ics"),
        send_updates: None,
    };

    const GET: PimItemGetParams<'static> = PimItemGetParams {
        collection: "a",
        id: "e.ics",
    };

    const CREATE: PimCollectionCreateParams<'static> = PimCollectionCreateParams {
        id: Some("w"),
        name: "Work",
        description: None,
        color: None,
    };

    const KEEP: PimCollectionUpdateParams<'static> = PimCollectionUpdateParams {
        id: "a",
        name: None,
        description: None,
        color: None,
    };

    fn config(root: WebdavPimRoot) -> CaldavPimConfig {
        CaldavPimConfig {
            root,
            alpn: vec!["http/1.1".into()],
            auth: WebdavPimAuth::Basic {
                username: "alice".into(),
            },
            profile: NetProfile(7),
            warn,
        }
    }

    fn server(server: &str) -> CaldavPimConfig {
        config(WebdavPimRoot::Server(server.into()))
    }

    /// A configuration naming its home set, and the session it opens.
    fn home() -> (CaldavPimConfig, WebdavSession) {
        let home = Url::parse("http://dav.x/cal/").unwrap();
        let config = config(WebdavPimRoot::Home(home));
        let session = hand(&[], open(&config)).ok();
        (config, session)
    }

    async fn open(config: &CaldavPimConfig) -> Result<WebdavSession> {
        let secret = Some(SecretString::from("p"));
        config.session_open(IO, secret).await
    }

    fn principal() -> Vec<u8> {
        let href = "<d:href>/p/alice/</d:href>";
        let props = format!("<d:current-user-principal>{href}</d:current-user-principal>");
        multistatus(&found("/", &props))
    }

    fn home_set() -> Vec<u8> {
        let href = "<d:href>/cal/</d:href>";
        let props = format!("<l:calendar-home-set>{href}</l:calendar-home-set>");
        multistatus(&found("/p/alice/", &props))
    }

    /// The listing entry of the calendar served at `segment`.
    fn listed(segment: &str, props: &str) -> String {
        let kind = "<d:resourcetype><d:collection/><l:calendar/></d:resourcetype>";
        found(&format!("/cal/{segment}/"), &format!("{kind}{props}"))
    }

    /// The enumeration entry of the item `id`.
    fn reference(id: &str) -> String {
        let etag = format!("<d:getetag>\"e-{id}\"</d:getetag>");
        found(&format!("/cal/a/{id}"), &etag)
    }

    /// The entry of the item `id` with its data.
    fn body(id: &str, data: &str) -> String {
        let props =
            format!("<d:getetag>\"e-{id}\"</d:getetag><l:calendar-data>{data}</l:calendar-data>");
        found(&format!("/cal/a/{id}"), &props)
    }

    /// The entry of the item `id` the server refuses.
    fn refusal(id: &str) -> String {
        format!(
            "<d:response><d:href>/cal/a/{id}</d:href>\
             <d:status>HTTP/1.1 403 Forbidden</d:status></d:response>"
        )
    }

    /// The body of a refusal naming the precondition `name`.
    fn precondition(name: &str) -> String {
        format!(
            "<d:error xmlns:d=\"DAV:\" xmlns:l=\"urn:ietf:params:xml:ns:caldav\">{name}</d:error>"
        )
    }

    fn empty(status: &str) -> Vec<u8> {
        response(status, "", "")
    }

    fn list(kind: Option<PimComponentKind>, scope: PimEventScope<'_>) -> PimEventListParams<'_> {
        PimEventListParams {
            calendar: "a",
            kind,
            scope,
        }
    }

    fn page<'a>(skip: usize, take: Option<usize>) -> PimEventScope<'a> {
        PimEventScope::Page { skip, take }
    }

    fn update(if_match: Option<&str>) -> PimEventUpdateParams<'_> {
        PimEventUpdateParams {
            item: PimItemUpdateParams {
                collection: "a",
                id: "e.ics",
                contents: EVENT,
                if_match,
                read: None,
            },
            send_updates: None,
        }
    }

    fn delete(if_match: Option<&str>) -> PimEventDeleteParams<'_> {
        PimEventDeleteParams {
            item: PimItemDeleteParams {
                collection: "a",
                id: "e.ics",
                if_match,
            },
            send_updates: None,
        }
    }

    fn ids(items: &PimItems) -> Vec<&str> {
        items.items.iter().map(|item| item.id.as_str()).collect()
    }

    /// The ids and the codes of the errors of a listing.
    fn errors(items: &PimItems) -> Vec<(Option<&str>, &str)> {
        let errors = items.errors.iter();
        errors
            .map(|(id, err)| (id.as_deref(), err.code.name()))
            .collect()
    }

    #[test]
    fn a_home_opens_with_no_request() {
        let home = Url::parse("https://dav.x/cal/").unwrap();
        let config = config(WebdavPimRoot::Home(home.clone()));
        let ran = hand(&[], open(&config));
        assert!(ran.connects.is_empty());

        let session = ran.ok();
        assert_eq!(session.calendar_home_set, Some(home.clone()));
        assert_eq!(session.base_url, home);
        assert_eq!(session.profile, NetProfile(7));
        assert_eq!(session.layer.alpn, ["http/1.1"]);
    }

    #[test]
    fn a_server_opens_on_the_home_set_it_discovers() {
        let config = server("http://dav.x/");
        let ran = hand(&[principal(), home_set()], open(&config));
        assert_eq!(ran.lines(), ["PROPFIND /", "PROPFIND /p/alice/"]);
        assert_eq!(ran.header(0, "authorization"), Some("Basic YWxpY2U6cA=="));

        let session = ran.ok();
        let home = session.calendar_home_set.as_ref();
        assert_eq!(home.unwrap().as_str(), "http://dav.x/cal/");
        assert!(!session.handles().is_empty());

        let ran = hand(&[], config.session_close(IO, session));
        assert_eq!(ran.closed, 1);
        ran.ok();
    }

    #[test]
    fn a_bare_https_origin_is_probed_for_its_calendars() {
        let config = server("x.org");
        let moved = response(
            "301 Moved Permanently",
            "Location: https://dav.x.org/dav/\r\n",
            "",
        );
        let ran = hand(&[moved, principal(), home_set()], open(&config));
        assert_eq!(
            ran.lines(),
            [
                "GET /.well-known/caldav",
                "PROPFIND /dav/",
                "PROPFIND /p/alice/"
            ]
        );
        assert_eq!(ran.header(0, "authorization"), None);
        assert_eq!(
            warned(),
            [
                "the .well-known/caldav probe moved the DAV root from https://x.org to \
                 https://dav.x.org, which now receives the credential"
            ]
        );
        ran.ok();
    }

    /// The probe moves where the credential goes: a server naming its path
    /// is taken at its word, and a plain port answers no TLS.
    #[test]
    fn a_bare_http_origin_or_a_server_naming_a_path_is_not_probed() {
        let servers = [
            ("http://dav.x/", "PROPFIND /"),
            ("https://dav.x/dav/", "PROPFIND /dav/"),
            ("dav.x/dav", "PROPFIND /dav"),
        ];

        for (name, first) in servers {
            let config = server(name);
            let ran = hand(&[principal(), home_set()], open(&config));
            assert_eq!(ran.lines(), [first, "PROPFIND /p/alice/"]);
            assert_eq!(ran.header(0, "host"), Some("dav.x"));
            assert!(ran.header(0, "authorization").is_some());
            assert!(warned().is_empty());
            ran.ok();
        }
    }

    #[test]
    fn a_credential_refused_on_opening_is_coded_secret() {
        let refused = [empty("401 Unauthorized")];
        let mut config = server("http://dav.x/dav/");
        config.auth = WebdavPimAuth::None;

        let ran = hand(&refused, open(&config));
        assert_eq!(ran.closed, 1);
        let err = ran.err();
        assert_eq!(err.code.name(), "secret");
        assert_eq!(
            err.text,
            "CalDAV server answered 401: it asks for credentials, \
             and the account configures no `auth`"
        );
        assert_eq!(err.sources.len(), 1);
    }

    #[test]
    fn a_user_name_basic_cannot_send_fails_the_opening() {
        let mut config = server("ftp://dav.x/");
        config.auth = WebdavPimAuth::Basic {
            username: "a:b".into(),
        };
        let err = hand(&[], open(&config)).err();
        assert_eq!(err.text, "Cannot authenticate to CalDAV with Basic");
        assert_eq!(err.sources.len(), 1);
    }

    #[test]
    fn calendars_are_listed_by_id_with_an_id_for_a_missing_name() {
        let (config, mut session) = home();
        let named = "<d:displayname>Work</d:displayname>\
                     <l:calendar-description>Office</l:calendar-description>\
                     <a:calendar-color>#ff0000</a:calendar-color>";
        let answer = multistatus(&format!("{}{}", listed("b", named), listed("a", "")));
        let list = config.calendar_list(IO, &mut session, &PimCollectionListParams);
        let ran = hand(&[answer], list);
        assert_eq!(ran.lines(), ["PROPFIND /cal/"]);

        let listed = ran.ok().collections;
        assert_eq!(listed.len(), 2);
        assert_eq!((&*listed[0].id, &*listed[0].name), ("a", "a"));
        assert_eq!((&*listed[1].id, &*listed[1].name), ("b", "Work"));
        assert_eq!(listed[1].description.as_deref(), Some("Office"));
        assert_eq!(listed[1].color.as_deref(), Some("#ff0000"));
        assert!(listed.iter().all(|calendar| !calendar.default));
        assert!(session.calendar_reports.contains_key("a"));
    }

    #[test]
    fn a_calendar_is_created_under_its_id_else_a_random_one() {
        let (config, mut session) = home();
        let created = [empty("201 Created")];

        let ran = hand(&created, config.calendar_create(IO, &mut session, &CREATE));
        assert_eq!(ran.lines(), ["MKCALENDAR /cal/w/"]);
        assert!(ran.requests[0].contains("Work"));
        let output = ran.ok();
        assert_eq!(output.id, "w");
        assert!(output.notes.is_empty());

        let params = PimCollectionCreateParams { id: None, ..CREATE };
        let ran = hand(&created, config.calendar_create(IO, &mut session, &params));
        assert_eq!(ran.lines(), [format!("MKCALENDAR /cal/{MINTED}/")]);
        assert_eq!(ran.ok().id, MINTED);
    }

    #[test]
    fn a_colour_is_read_back_from_the_calendar_created() {
        let params = PimCollectionCreateParams {
            color: Some("#00ff00"),
            ..CREATE
        };
        let kept = "<a:calendar-color>#00ff00</a:calendar-color>";
        let answers = [
            (multistatus(&listed("w", kept)), vec![]),
            (multistatus(&listed("w", "")), vec![PimNote::ColorDropped]),
            (multistatus(""), vec![PimNote::ColorDropped]),
        ];

        for (answer, notes) in answers {
            let (config, mut session) = home();
            let create = config.calendar_create(IO, &mut session, &params);
            let ran = hand(&[empty("201 Created"), answer], create);
            assert_eq!(ran.lines(), ["MKCALENDAR /cal/w/", "PROPFIND /cal/"]);
            assert_eq!(ran.ok().notes, notes);
        }

        let (config, mut session) = home();
        let answers = [empty("201 Created"), empty("500 Internal Server Error")];
        let create = config.calendar_create(IO, &mut session, &params);
        let notes = hand(&answers, create).ok().notes;
        let [PimNote::ColorUnread(text)] = notes.as_slice() else {
            panic!("{notes:?}");
        };
        assert!(text.contains("500"), "{text}");
    }

    #[test]
    fn a_calendar_created_twice_is_a_duplicate() {
        let named = precondition("<d:resource-must-be-null/>");
        let held = multistatus(&listed("w", ""));
        let refusals = [
            vec![response("403 Forbidden", "", &named)],
            vec![empty("405 Method Not Allowed"), held.clone()],
            vec![empty("412 Precondition Failed"), held],
        ];

        for responses in refusals {
            let (config, mut session) = home();
            let create = config.calendar_create(IO, &mut session, &CREATE);
            let err = hand(&responses, create).err();
            assert_eq!(err.code.name(), "calendar-duplicate");
            assert_eq!(err.text, "Cannot create calendar `w`: it exists already");
            assert_eq!(err.sources.len(), 1);
        }
    }

    #[test]
    fn a_calendar_created_twice_is_a_duplicate_however_it_is_spelled() {
        for id in ["My Cal", "My%20Cal"] {
            let (config, mut session) = home();
            let params = PimCollectionCreateParams {
                id: Some(id),
                ..CREATE
            };
            let responses = [
                empty("405 Method Not Allowed"),
                multistatus(&listed("My%20Cal", "")),
            ];
            let create = config.calendar_create(IO, &mut session, &params);
            let ran = hand(&responses, create);
            assert_eq!(ran.lines()[0], "MKCALENDAR /cal/My%20Cal/");
            assert_eq!(ran.err().code.name(), "calendar-duplicate");
        }
    }

    #[test]
    fn a_creation_refused_whose_listing_fails_stays_the_refusal() {
        for (status, code) in [
            ("405 Method Not Allowed", "backend"),
            ("412 Precondition Failed", "precondition-failed"),
        ] {
            let (config, mut session) = home();
            let responses = [empty(status), empty("500 Internal Server Error")];
            let create = config.calendar_create(IO, &mut session, &CREATE);
            let ran = hand(&responses, create);
            assert_eq!(ran.lines(), ["MKCALENDAR /cal/w/", "PROPFIND /cal/"]);

            let err = ran.err();
            assert_eq!(err.code.name(), code);
            assert!(err.text.contains(&status[..3]), "{}", err.text);
            assert!(err.sources.is_empty());
        }
    }

    /// A server making no calendar answers 405 too, and a bare 403 asks no
    /// listing.
    #[test]
    fn a_creation_refused_otherwise_stays_the_refusal() {
        let other = multistatus(&listed("other", ""));
        let refusals = [
            (vec![empty("405 Method Not Allowed"), other], "backend"),
            (vec![empty("403 Forbidden")], "permission-denied"),
            (vec![empty("507 Insufficient Storage")], "quota-exceeded"),
        ];

        for (responses, code) in refusals {
            let (config, mut session) = home();
            let create = config.calendar_create(IO, &mut session, &CREATE);
            let err = hand(&responses, create).err();
            assert_eq!(err.code.name(), code);
            assert!(err.sources.is_empty());
        }
    }

    #[test]
    fn a_calendar_update_writes_the_colour_first_and_alone() {
        let (config, mut session) = home();
        let params = PimCollectionUpdateParams {
            name: Some("Office"),
            description: Some(None),
            color: Some(Some("#123456")),
            ..KEEP
        };
        let responses = [
            multistatus(&listed("a", "")),
            multistatus(&found("/cal/a/", "<a:calendar-color/>")),
            multistatus(&found(
                "/cal/a/",
                "<d:displayname/><l:calendar-description/>",
            )),
        ];
        let update = config.calendar_update(IO, &mut session, &params);
        let ran = hand(&responses, update);

        assert_eq!(
            ran.lines(),
            ["PROPFIND /cal/", "PROPPATCH /cal/a/", "PROPPATCH /cal/a/"]
        );
        assert!(ran.requests[1].contains("#123456"));
        assert!(!ran.requests[1].contains("Office"));
        let (set, removed) = ran.requests[2].split_once("remove>").unwrap();
        assert!(set.contains("Office") && !set.contains("color"));
        assert!(removed.contains("calendar-description"));
        ran.ok();
    }

    #[test]
    fn a_colour_alone_is_the_one_property_written() {
        let (config, mut session) = home();
        let params = PimCollectionUpdateParams {
            color: Some(None),
            ..KEEP
        };
        let responses = [
            multistatus(&listed("a", "")),
            multistatus(&found("/cal/a/", "<a:calendar-color/>")),
        ];
        let update = config.calendar_update(IO, &mut session, &params);
        let ran = hand(&responses, update);
        assert_eq!(ran.lines(), ["PROPFIND /cal/", "PROPPATCH /cal/a/"]);
        ran.ok();
    }

    #[test]
    fn a_colour_ignored_writes_nothing_else() {
        let (config, mut session) = home();
        let params = PimCollectionUpdateParams {
            name: Some("Office"),
            color: Some(None),
            ..KEEP
        };
        let responses = [
            multistatus(&listed("a", "")),
            multistatus(&found("/cal/a/", "")),
        ];
        let update = config.calendar_update(IO, &mut session, &params);
        let err = hand(&responses, update).err();
        assert_eq!(err.code.name(), "backend");
        assert_eq!(
            err.text,
            "Write the colour of calendar `a`, nothing else written"
        );
        assert_eq!(
            err.sources,
            ["WebDAV server ignored the property update: calendar-color"]
        );
    }

    /// A calendar is updated under either spelling of its id, one the home
    /// set does not list before anything is written.
    #[test]
    fn an_update_reads_the_calendar_from_the_home_set() {
        let (config, mut session) = home();
        let answer = [multistatus(&listed("My%20Cal", ""))];

        for id in ["My Cal", "My%20Cal"] {
            let params = PimCollectionUpdateParams { id, ..KEEP };
            let update = config.calendar_update(IO, &mut session, &params);
            hand(&answer, update).ok();
        }

        let params = PimCollectionUpdateParams {
            name: Some("x"),
            ..KEEP
        };
        let update = config.calendar_update(IO, &mut session, &params);
        let err = hand(&answer, update).err();
        assert_eq!(err.code.name(), "calendar-not-found");
        assert_eq!(err.text, "Calendar `a` not found");
        assert!(err.sources.is_empty());
    }

    /// A segment kept as served is not found under its decoded `/`, which
    /// addresses another path.
    #[test]
    fn a_decoded_slash_is_another_calendar() {
        let (config, mut session) = home();
        let answer = [multistatus(&listed("a%2Fb", ""))];

        for (id, code) in [("a%2Fb", None), ("a/b", Some("calendar-not-found"))] {
            let params = PimCollectionUpdateParams { id, ..KEEP };
            let update = config.calendar_update(IO, &mut session, &params);
            let ran = hand(&answer, update);
            let err = ran.output.err();
            assert_eq!(err.map(|err| err.code.name()), code, "{id}");
        }
    }

    /// The refusals of a deletion and of a listing stay the server's, a
    /// missing calendar uncoded, the default calendar of an account it
    /// keeps too.
    #[test]
    fn a_refused_calendar_stays_the_refusal() {
        let (config, mut session) = home();
        let session = &mut session;
        let params = PimCollectionDeleteParams { id: "a" };
        let whole = list(None, page(0, None));
        let first = list(None, page(0, Some(1)));
        let needed = precondition("<l:default-calendar-needed/>");
        let missing = [empty("404 Not Found")];

        let ran = hand(
            &[empty("204 No Content")],
            config.calendar_delete(IO, session, &params),
        );
        assert_eq!(ran.lines(), ["DELETE /cal/a/"]);
        ran.ok();

        let errors = [
            hand(&missing, config.calendar_delete(IO, session, &params)).err(),
            hand(
                &[response("403 Forbidden", "", &needed)],
                config.calendar_delete(IO, session, &params),
            )
            .err(),
            hand(&missing, config.event_list(IO, session, &whole)).err(),
            hand(&missing, config.event_list(IO, session, &first)).err(),
            hand(&missing, config.event_add(IO, session, &ADD)).err(),
        ];
        for err in errors {
            assert_eq!(err.code.name(), "backend", "{}", err.text);
            assert!(err.sources.is_empty());
        }

        let forbidden = [empty("403 Forbidden")];
        let err = hand(&forbidden, config.calendar_delete(IO, session, &params)).err();
        assert_eq!(err.code.name(), "permission-denied");
    }

    #[test]
    fn a_listing_filters_by_kind_and_by_window_at_the_server() {
        let window = |start: Option<&str>, end: Option<&str>| {
            let read = |bound: Option<&str>| bound.map(|bound| bound.parse().unwrap());
            PimEventScope::Window(PimEventWindow {
                start: read(start),
                end: read(end),
                zone: Some("America/New_York"),
            })
        };
        let (from, to) = ("2026-12-21T05:00:00Z", "2026-12-22T05:00:00Z");
        let event = Some(PimComponentKind::Event);
        let todo = Some(PimComponentKind::Todo);
        let journal = Some(PimComponentKind::Journal);
        let rows = [
            (list(None, page(0, None)), ""),
            (list(None, window(Some(from), Some(to))), ""),
            (
                list(event, page(0, None)),
                "<C:comp-filter name=\"VEVENT\"></C:comp-filter>",
            ),
            (
                list(todo, PimEventScope::Uid("t1")),
                "<C:comp-filter name=\"VTODO\"></C:comp-filter>",
            ),
            (
                list(journal, window(None, None)),
                "<C:comp-filter name=\"VJOURNAL\"></C:comp-filter>",
            ),
            (
                list(event, window(Some(from), Some(to))),
                "<C:comp-filter name=\"VEVENT\"><C:time-range start=\"20261221T050000Z\" \
                 end=\"20261222T050000Z\" /></C:comp-filter>",
            ),
            (
                list(event, window(None, Some(to))),
                "<C:comp-filter name=\"VEVENT\"><C:time-range end=\"20261222T050000Z\" />\
                 </C:comp-filter>",
            ),
        ];

        for (params, filter) in rows {
            let (config, mut session) = home();
            let list = config.event_list(IO, &mut session, &params);
            let ran = hand(&[multistatus("")], list);
            assert_eq!(ran.lines(), ["REPORT /cal/a/"]);
            assert_eq!(ran.header(0, "depth"), Some("1"));
            let calendar = "<C:comp-filter name=\"VCALENDAR\">";
            let sent = format!("<C:filter>{calendar}{filter}</C:comp-filter></C:filter>");
            assert!(ran.requests[0].contains(&sent), "{}", ran.requests[0]);
            assert!(ran.requests[0].contains("calendar-data"));
            ran.ok();
        }
    }

    #[test]
    fn a_whole_listing_names_the_items_it_could_not_read() {
        let (config, mut session) = home();
        let answer = format!(
            "{}{}{}{TRUNCATED}",
            body("3.ics", "c"),
            refusal("2.ics"),
            body("1.ics", "a")
        );
        let answer = [multistatus(&answer)];

        let params = list(None, page(0, None));
        let items = hand(&answer, config.event_list(IO, &mut session, &params)).ok();
        assert_eq!(ids(&items), ["1.ics", "3.ics"]);
        assert!(!items.more);
        assert_eq!(items.items[0].collection, "a");
        assert_eq!(items.items[0].etag.as_deref(), Some("e-1.ics"));
        assert_eq!(items.items[0].contents.as_deref(), Some(&b"a"[..]));
        assert_eq!(
            errors(&items),
            [(Some("2.ics"), "permission-denied"), (None, "backend")]
        );
        assert_eq!(
            items.errors[0].1.text,
            "The server refused the item with status 403"
        );
        assert_eq!(
            items.errors[1].1.text,
            "The server truncated the listing: more items exist than it returned"
        );

        let params = list(None, page(1, None));
        let items = hand(&answer, config.event_list(IO, &mut session, &params)).ok();
        assert_eq!(ids(&items), ["3.ics"]);
        assert!(items.errors.is_empty());
    }

    /// The page reads the bodies of its own places, an item refused holding
    /// its place, and one of no place left out.
    #[test]
    fn a_page_is_cut_over_the_places_enumerated() {
        let (config, mut session) = home();
        let ids_of = ["4.ics", "2.ics", "1.ics", "3.ics"];
        let places = String::from_iter(ids_of.map(reference));
        let enumerated = multistatus(&format!("{places}{TRUNCATED}"));
        let event = Some(PimComponentKind::Event);

        let fetched = multistatus(&format!(
            "{}{}{}{}",
            body("3.ics", "c"),
            body("9.ics", "z"),
            refusal("2.ics"),
            body("1.ics", "a")
        ));
        let params = list(event, page(0, Some(2)));
        let ran = hand(
            &[enumerated.clone(), fetched],
            config.event_list(IO, &mut session, &params),
        );
        assert_eq!(ran.lines(), ["REPORT /cal/a/", "REPORT /cal/a/"]);
        assert_eq!(ran.header(0, "depth"), Some("1"));
        assert_eq!(ran.header(1, "depth"), Some("0"));
        assert!(ran.requests[0].contains("<C:comp-filter name=\"VEVENT\">"));
        assert!(!ran.requests[0].contains("calendar-data"));
        assert!(ran.requests[1].contains("calendar-multiget"));
        assert!(!ran.requests[1].contains("4.ics"));
        let items = ran.ok();
        assert_eq!(ids(&items), ["1.ics"]);
        assert!(items.more);
        assert_eq!(
            errors(&items),
            [(None, "backend"), (Some("2.ics"), "permission-denied")]
        );

        let fetched = multistatus(&body("4.ics", "d"));
        let params = list(event, page(2, Some(2)));
        let ran = hand(
            &[enumerated.clone(), fetched],
            config.event_list(IO, &mut session, &params),
        );
        let items = ran.ok();
        assert_eq!(ids(&items), ["4.ics"]);
        assert!(!items.more);
        assert_eq!(errors(&items), [(Some("3.ics"), "event-unreadable")]);
        assert_eq!(
            items.errors[0].1.text,
            "The server sent nothing for the item"
        );

        let params = list(event, page(9, Some(usize::MAX)));
        let ran = hand(&[enumerated], config.event_list(IO, &mut session, &params));
        assert_eq!(ran.requests.len(), 1);
        let items = ran.ok();
        assert!(items.items.is_empty() && items.errors.is_empty() && !items.more);
    }

    /// An error of the place past the page comes with the page it is on.
    #[test]
    fn the_error_of_the_next_place_is_left_to_its_page() {
        let (config, mut session) = home();
        let enumerated = format!("{}{}", reference("1.ics"), reference("2.ics"));
        let fetched = format!("{}{}", body("1.ics", "a"), refusal("2.ics"));
        let responses = [multistatus(&enumerated), multistatus(&fetched)];
        let params = list(None, page(0, Some(1)));
        let items = hand(&responses, config.event_list(IO, &mut session, &params)).ok();
        assert_eq!(ids(&items), ["1.ics"]);
        assert!(items.more && items.errors.is_empty());
    }

    /// No filter of the server names a kind of its own: the kind is told
    /// off the lines of each item, before the page is cut.
    #[test]
    fn another_kind_is_filtered_here_before_the_page() {
        let (config, mut session) = home();
        let of = |kind: &str| format!("BEGIN:VCALENDAR\nBEGIN:{kind}\nEND:{kind}\nEND:VCALENDAR\n");
        let answer = multistatus(&format!(
            "{}{}{}",
            body("1.ics", &of("VEVENT")),
            body("2.ics", &of("VFREEBUSY")),
            body("3.ics", &of("VAVAILABILITY")),
        ));
        let params = list(Some(PimComponentKind::Other), page(0, Some(1)));
        let ran = hand(&[answer], config.event_list(IO, &mut session, &params));
        assert_eq!(ran.lines(), ["REPORT /cal/a/"]);
        let items = ran.ok();
        assert_eq!(ids(&items), ["2.ics"]);
        assert!(items.more);
    }

    #[test]
    fn an_item_is_read_as_the_server_stores_it() {
        let (config, mut session) = home();
        let ical = str::from_utf8(EVENT).unwrap();
        let read = response("200 OK", "ETag: \"e1\"\r\n", ical);
        let ran = hand(&[read], config.event_get(IO, &mut session, &GET));
        assert_eq!(ran.lines(), ["GET /cal/a/e.ics"]);

        let item = ran.ok().item;
        assert_eq!((&*item.id, &*item.collection), ("e.ics", "a"));
        assert_eq!(item.etag.as_deref(), Some("e1"));
        assert_eq!(item.contents.as_deref(), Some(EVENT));
    }

    /// iCloud answers 400 to a name it does not take. A deletion answered
    /// 400 is no miss.
    #[test]
    fn a_missing_item_is_not_found_in_the_words_of_the_server() {
        let (config, mut session) = home();
        let session = &mut session;

        for (status, get, remove) in [
            ("404 Not Found", "event-not-found", "event-not-found"),
            ("410 Gone", "event-not-found", "event-not-found"),
            ("400 Bad Request", "event-not-found", "backend"),
        ] {
            let answer = [empty(status)];
            let params = delete(None);
            let read = hand(&answer, config.event_get(IO, session, &GET)).err();
            let deleted = hand(&answer, config.event_delete(IO, session, &params)).err();

            for (err, code) in [(read, get), (deleted, remove)] {
                assert_eq!(err.code.name(), code, "{status}");
                assert!(err.text.contains(&status[..3]), "{}", err.text);
                assert!(err.sources.is_empty());
            }
        }
    }

    #[test]
    fn a_read_refused_says_what_was_read() {
        let (mut config, mut session) = home();
        let session = &mut session;
        let text = "Read item `e.ics` from calendar `a`";

        let forbidden = [empty("403 Forbidden")];
        let err = hand(&forbidden, config.event_get(IO, session, &GET)).err();
        assert_eq!(err.code.name(), "permission-denied");
        assert_eq!(err.text, text);
        assert_eq!(err.sources.len(), 1);

        config.auth = WebdavPimAuth::None;
        let refused = [empty("401 Unauthorized")];
        let err = hand(&refused, config.event_get(IO, session, &GET)).err();
        assert!(err.text.starts_with("CalDAV server answered 401"));
        assert_eq!(err.sources[0], text);
        assert_eq!(err.sources.len(), 2);
    }

    #[test]
    fn an_event_is_added_under_the_name_given_else_a_random_one() {
        let (config, mut session) = home();
        let created = response("201 Created", "ETag: \"e1\"\r\n", "");
        let params = PimEventAddParams {
            send_updates: Some(PimSendUpdates::None),
            ..ADD
        };
        let ran = hand(&[created], config.event_add(IO, &mut session, &params));
        assert_eq!(ran.lines(), ["PUT /cal/a/e1%40x.org.ics"]);
        assert_eq!(ran.header(0, "if-none-match"), Some("*"));
        let added = ran.ok();
        assert_eq!(added.id, "e1%40x.org.ics");
        assert_eq!(added.etag.as_deref(), Some("e1"));

        let renamed = response("201 Created", "Location: /cal/a/own.ics\r\n", "");
        let params = PimEventAddParams { name: None, ..ADD };
        let ran = hand(&[renamed], config.event_add(IO, &mut session, &params));
        assert_eq!(ran.lines(), [format!("PUT /cal/a/{MINTED}.ics")]);
        assert_eq!(ran.ok().id, "own.ics");
    }

    #[test]
    fn an_event_the_calendar_holds_is_a_duplicate() {
        let (config, mut session) = home();
        let session = &mut session;

        let held = [empty("412 Precondition Failed")];
        let err = hand(&held, config.event_add(IO, session, &ADD)).err();
        assert_eq!(err.code.name(), "item-duplicate");
        assert_eq!(
            err.text,
            "Calendar `a` already holds `e1%40x.org.ics`; update that item instead"
        );
        assert_eq!(err.sources.len(), 1);

        let conflicts = [
            "<l:no-uid-conflict/>",
            "<l:unique-scheduling-object-resource/>",
        ];
        for conflict in conflicts {
            let conflict = precondition(conflict);
            for status in ["403 Forbidden", "409 Conflict"] {
                let refused = [response(status, "", &conflict)];
                let err = hand(&refused, config.event_add(IO, session, &ADD)).err();
                assert_eq!(err.code.name(), "item-duplicate");
                assert!(err.sources.is_empty());
            }
        }
    }

    #[test]
    fn an_icalendar_the_server_refuses_is_invalid() {
        let (config, mut session) = home();
        let session = &mut session;
        let bodies = [
            precondition("<l:supported-calendar-data/>"),
            precondition("<l:valid-calendar-data/>"),
            precondition("<l:valid-calendar-object-resource/>"),
            precondition("<l:supported-calendar-component/>"),
            "Invalid iCalendar: missing DTSTART".into(),
            "Cannot parse VCALENDAR".into(),
        ];
        let params = update(Some("e"));

        for (status, body) in bodies.iter().flat_map(|body| {
            let statuses = ["400 Bad Request", "403 Forbidden"];
            statuses.map(|status| (status, body))
        }) {
            let refused = [response(status, "", body)];
            let errors = [
                hand(&refused, config.event_add(IO, session, &ADD)).err(),
                hand(&refused, config.event_update(IO, session, &params)).err(),
            ];
            for err in errors {
                assert_eq!(err.code.name(), "event-invalid", "{status} {body}");
                assert_eq!(err.text, "The server rejected the iCalendar as invalid");
                assert_eq!(err.sources.len(), 1);
                assert!(err.sources[0].contains(&status[..3]));
            }
        }
    }

    /// A read answered 400 finds no item, a write answered 400 is refused.
    #[test]
    fn a_write_answered_400_naming_nothing_stays_the_refusal() {
        let (config, mut session) = home();
        let refused = [empty("400 Bad Request")];
        let params = update(Some("e"));
        let errors = [
            hand(&refused, config.event_add(IO, &mut session, &ADD)).err(),
            hand(&refused, config.event_update(IO, &mut session, &params)).err(),
        ];
        for err in errors {
            assert_eq!(err.code.name(), "backend");
            assert!(err.sources.is_empty());
        }
    }

    /// A precondition of the scheduling (RFC 6638 section 3.2.4) or on the
    /// size is no matter of rights nor of the iCalendar.
    #[test]
    fn a_write_refused_for_another_precondition_stays_the_refusal() {
        let (config, mut session) = home();
        let session = &mut session;
        let names = [
            "<l:allowed-organizer-scheduling-object-change/>",
            "<l:allowed-attendee-scheduling-object-change/>",
            "<l:same-organizer-in-all-components/>",
            "<l:max-resource-size/>",
        ];
        let write = update(Some("e"));
        let remove = delete(None);

        for name in names {
            let refused = [response("403 Forbidden", "", &precondition(name))];
            let errors = [
                hand(&refused, config.event_add(IO, session, &ADD)).err(),
                hand(&refused, config.event_update(IO, session, &write)).err(),
                hand(&refused, config.event_delete(IO, session, &remove)).err(),
            ];
            for err in errors {
                assert_eq!(err.code.name(), "backend", "{name}");
                assert!(err.sources.is_empty());
            }
        }
    }

    #[test]
    fn an_update_naming_no_version_is_gated_on_any() {
        let (config, mut session) = home();
        let written = response("204 No Content", "ETag: \"e2\"\r\n", "");
        let params = update(None);
        let ran = hand(&[written], config.event_update(IO, &mut session, &params));
        assert_eq!(ran.lines(), ["PUT /cal/a/e.ics"]);
        assert_eq!(ran.header(0, "if-match"), Some("*"));
        assert_eq!(ran.ok().etag.as_deref(), Some("e2"));
    }

    #[test]
    fn an_update_refused_on_any_version_goes_again_on_the_one_read() {
        let (config, mut session) = home();
        let params = update(None);
        let stale = || empty("412 Precondition Failed");
        let read = || response("200 OK", "ETag: \"e2\"\r\n", "x");

        let responses = [stale(), read(), empty("204 No Content")];
        let ran = hand(&responses, config.event_update(IO, &mut session, &params));
        let put = "PUT /cal/a/e.ics";
        assert_eq!(ran.lines(), [put, "GET /cal/a/e.ics", put]);
        assert_eq!(ran.header(0, "if-match"), Some("*"));
        assert_eq!(ran.header(2, "if-match"), Some("\"e2\""));
        ran.ok();

        let failures = [
            vec![stale(), read(), stale()],
            vec![stale(), response("200 OK", "", "x")],
        ];
        for responses in failures {
            let update = config.event_update(IO, &mut session, &params);
            let err = hand(&responses, update).err();
            assert_eq!(err.code.name(), "precondition-failed");
            assert!(err.sources.is_empty());
        }

        let responses = [stale(), empty("500 Internal Server Error")];
        let update = config.event_update(IO, &mut session, &params);
        let err = hand(&responses, update).err();
        assert!(err.text.contains("500"), "{}", err.text);
    }

    #[test]
    fn an_update_of_a_missing_item_creates_nothing() {
        let (config, mut session) = home();
        let params = update(None);

        for status in ["400 Bad Request", "404 Not Found", "410 Gone"] {
            let responses = [empty("412 Precondition Failed"), empty(status)];
            let update = config.event_update(IO, &mut session, &params);
            let err = hand(&responses, update).err();
            assert_eq!(err.code.name(), "event-not-found");
            assert_eq!(err.text, "Item `e.ics` not found in `a`");
            assert!(err.sources[0].contains("412"), "{:?}", err.sources);
        }

        let missing = [empty("404 Not Found")];
        let err = hand(&missing, config.event_update(IO, &mut session, &params)).err();
        assert_eq!(err.code.name(), "event-not-found");
        assert!(err.sources.is_empty());
    }

    #[test]
    fn a_write_naming_a_stale_version_fails() {
        let (config, mut session) = home();
        let stale = [empty("412 Precondition Failed")];

        let params = update(Some("old"));
        let ran = hand(&stale, config.event_update(IO, &mut session, &params));
        assert_eq!(ran.lines(), ["PUT /cal/a/e.ics"]);
        assert_eq!(ran.header(0, "if-match"), Some("\"old\""));
        assert_eq!(ran.err().code.name(), "precondition-failed");

        let params = delete(Some("old"));
        let ran = hand(&stale, config.event_delete(IO, &mut session, &params));
        assert_eq!(ran.lines(), ["DELETE /cal/a/e.ics"]);
        assert_eq!(ran.header(0, "if-match"), Some("\"old\""));
        assert_eq!(ran.err().code.name(), "precondition-failed");
    }

    #[test]
    fn an_id_naming_no_resource_is_refused_before_any_request() {
        let (config, mut session) = home();
        let session = &mut session;

        for id in CLIMBING.iter().copied() {
            let params = PimCollectionCreateParams {
                id: Some(id),
                ..CREATE
            };
            let err = hand(&[], config.calendar_create(IO, session, &params)).err();
            assert_eq!(err.code.name(), "backend", "{id:?}");
            assert_eq!(
                err.text,
                format!("Calendar id `{id}` names no CalDAV collection")
            );

            let rename = PimCollectionUpdateParams { id, ..KEEP };
            let remove = PimCollectionDeleteParams { id };
            let whole = PimEventListParams {
                calendar: id,
                ..list(None, page(0, None))
            };
            let mut add = ADD;
            add.item.collection = id;
            let calendars = [
                hand(&[], config.calendar_update(IO, session, &rename)).err(),
                hand(&[], config.calendar_delete(IO, session, &remove)).err(),
                hand(&[], config.event_list(IO, session, &whole)).err(),
                hand(&[], config.event_add(IO, session, &add)).err(),
            ];
            for err in calendars {
                assert_eq!(err.code.name(), "calendar-not-found", "{id:?}");
                assert_eq!(err.text, format!("Calendar `{id}` not found"));
                assert_eq!(err.sources.len(), 1);
            }

            let get = PimItemGetParams { id, ..GET };
            let mut write = update(None);
            write.item.id = id;
            let mut remove = delete(None);
            remove.item.id = id;
            let events = [
                hand(&[], config.event_get(IO, session, &get)).err(),
                hand(&[], config.event_update(IO, session, &write)).err(),
                hand(&[], config.event_delete(IO, session, &remove)).err(),
            ];
            for err in events {
                assert_eq!(err.code.name(), "event-not-found", "{id:?}");
                assert_eq!(err.text, format!("Item `{id}` not found"));
                assert_eq!(err.sources.len(), 1);
            }

            let add = PimEventAddParams {
                name: Some(id),
                ..ADD
            };
            let err = hand(&[], config.event_add(IO, session, &add)).err();
            assert_eq!(err.code.name(), "backend", "{id:?}");
        }
    }

    /// What a caller reads of the answers to its own commands.
    #[test]
    fn a_failure_is_coded_without_being_taken() {
        let refusal = |status, body: &str| {
            let body = body.to_string();
            WebdavClientError::Send(WebdavSendError::HttpStatus { status, body })
        };
        let (config, _) = home();

        for (status, body, code) in [
            (403, "Invalid iCalendar", "event-invalid"),
            (403, "", "permission-denied"),
            (401, "", "secret"),
            (404, "", "backend"),
        ] {
            let err = refusal(status, body);
            let read = CaldavPimConfig::error_code(&err);
            assert_eq!(read.name(), code, "{status} {body}");
            assert_eq!(config.error(err).code.name(), code);
        }
    }

    #[test]
    fn an_item_a_multistatus_gives_no_data_for_is_an_error_naming_it() {
        let entry = |status, failures| WebdavUnreadableEntry {
            id: "1".into(),
            href: "/a/1".into(),
            status,
            failures,
        };
        let failure = WebdavPropFailure {
            property: "data".into(),
            status: 403,
        };
        let rows = [
            (
                entry(Some(429), vec![]),
                "rate-limited",
                "The server refused the item with status 429",
            ),
            (
                entry(None, vec![failure]),
                "permission-denied",
                "The server refused the item data",
            ),
            (
                entry(None, vec![]),
                "event-unreadable",
                "The server sent the item without its data",
            ),
        ];

        for (entry, code, text) in rows {
            let sources = Vec::from_iter(entry.failures.iter().map(ToString::to_string));
            let (id, err) = CaldavPimConfig::unreadable_error(entry);
            assert_eq!(id.as_deref(), Some("1"));
            assert_eq!((err.code.name(), err.text.as_str()), (code, text));
            assert_eq!(err.sources, sources);
        }
    }

    #[test]
    fn a_search_is_the_callers() {
        let (config, mut session) = home();
        let search = PimEventSearchParams {
            search: PimItemSearchParams {
                query: "lunch",
                collection: None,
                size: None,
                page: 1,
                token: None,
            },
            sort: Default::default(),
            zone: None,
        };
        let err = hand(&[], config.event_search(IO, &mut session, &search)).err();
        assert_eq!(err.code.name(), "unsupported");

        let left_out = [
            C::EventSearch,
            C::EventAddOnlineMeeting,
            C::EventUpdateSendUpdates,
        ];
        assert!(left_out.iter().all(|row| config.support(*row).is_none()));
    }

    #[test]
    fn a_note_reads_in_fifty_characters() {
        for (capability, support) in CaldavPimConfig::CAPABILITIES {
            let note = support.note().unwrap_or_default();
            assert!(note.chars().count() <= 50, "{capability}: {note}");
        }
    }
}
