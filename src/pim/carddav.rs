//! # CardDAV
//!
//! CardDAV (RFC 6352) as a backend of io-pim's contract:
//! [`CarddavPimConfig`] lists, creates, updates and deletes the address
//! books of an account, and lists, reads, adds, updates and deletes their
//! cards, on the [`WebdavSession`] its caller lends.
//!
//! It opens the session with the secret given in clear, discovering the
//! address book home set from a server or taking it as given, and closes it
//! by closing its connections (`PimSessionOpen`); the HTTP layer
//! reconnecting itself, the session is never lost. The caller may also run
//! any command of [`WebdavRun`](crate::client::WebdavRun) on it.
//!
//! It searches no card: a caller lists them and matches them itself.
//!
//! An id that names no resource is refused before any request. A caller
//! keeping its session behind an endpoint, which opens one first, refuses
//! it before connecting with [`carddav_addressbook_id_check`],
//! [`carddav_addressbook_name_check`] and [`carddav_card_id_check`].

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
    capability::{
        PimCapabilities, PimCapability as C,
        PimSupport::{self, Full, Partial, Server},
    },
    collection::{
        PimCollection, PimCollectionCreateParams, PimCollectionCreated, PimCollectionDeleteParams,
        PimCollectionDeleted, PimCollectionListParams, PimCollectionUpdateParams,
        PimCollectionUpdated, PimCollections, PimItemAddParams, PimItemAdded, PimItemDeleteParams,
        PimItemDeleted, PimItemGetParams, PimItemListParams, PimItemRead, PimItemUpdateParams,
        PimItemUpdated, PimItems,
    },
    contact::{
        PimAddressbookCreate, PimAddressbookDelete, PimAddressbookList, PimAddressbookUpdate,
        PimCardAdd, PimCardDelete, PimCardGet, PimCardList, PimCardSearch, PimCardUpdate,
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
        WebdavPimAuth, WebdavPimListed, WebdavPimRoot, WebdavPimService, asks_listing, is_missing,
        item, lacks_collection,
        sync::{WebdavPimBodies, WebdavPimSync, may_sync},
        uuid_v4,
    },
    rfc4918::{check_collection_id, check_resource_id, typed::WebdavUnreadableEntry},
    rfc6352::{
        addressbook::{
            CarddavAddressbook, CarddavAddressbookPatch, create::carddav_addressbook_create,
            delete::carddav_addressbook_delete, list::carddav_addressbook_list,
            update::carddav_addressbook_update,
        },
        card::{
            CarddavCardEntry,
            create::carddav_card_create,
            delete::carddav_card_delete,
            list::{CarddavCardListOptions, carddav_card_list},
            multiget::carddav_card_multiget,
            read::{CarddavCardBody, carddav_card_read},
            update::carddav_card_update,
        },
    },
};

/// What a server refusing a write to an address book leaves to it.
const FORBIDDEN: &str = "the server may forbid it, as iCloud does";

/// What tells CardDAV from another service.
const CARDDAV: WebdavPimService = WebdavPimService {
    name: "CardDAV",
    well_known: "carddav",
    item: "card",
    unreadable: PimErrorCode::CardUnreadable,
    invalid: PimErrorCode::CardInvalid,
    refusals: &["valid-address-data", "supported-address-data", "vcard"],
};

/// The CardDAV account: where its address books are, the protocols an
/// `https` connection offers through ALPN and how every request
/// authenticates. It serves the capabilities on the session its caller
/// lends, on which the caller may also run any WebDAV command.
#[derive(Clone, Debug)]
pub struct CarddavPimConfig {
    /// Where the address books are.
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
    ///
    /// A call and not a list on the session, which a discovery failing next
    /// never gives, and which a first call failing closes.
    pub warn: fn(&str),
}

impl CarddavPimConfig {
    /// The error of a command the caller ran itself on the session, coded
    /// and worded as those of the capabilities are.
    pub fn error(&self, err: WebdavClientError) -> PimError {
        CARDDAV.explained(&self.auth, CARDDAV.failed(err))
    }

    /// The code [`error`](Self::error) gives `err`, read without taking
    /// it: `card-invalid` when the server refuses the contents of a card
    /// and not the request.
    pub fn error_code(err: &WebdavClientError) -> PimErrorCode {
        CARDDAV.error_code(err)
    }

    /// The id and the error of a card a multistatus the caller asked
    /// itself lists without its data, as a listing of the capabilities
    /// gives them.
    ///
    /// The code is that of the status of the card, else of the first
    /// property refused naming one, else `card-unreadable`; each property
    /// refused is a source.
    pub fn unreadable_error(entry: WebdavUnreadableEntry) -> (Option<String>, PimError) {
        CARDDAV.unreadable(entry)
    }

    /// The failure of a request on the address book `id`, not found when
    /// the server holds no such collection.
    fn addressbook_error(&self, id: &str, err: WebdavClientError) -> PimError {
        match is_missing(&err) {
            true => addressbook_not_found(id, err),
            false => self.error(err),
        }
    }

    /// The failure of the creation of the address book `id`, a duplicate
    /// when the home set lists it.
    fn create_error(
        &self,
        id: &str,
        err: WebdavClientError,
        listed: Option<&BTreeSet<CarddavAddressbook>>,
    ) -> PimError {
        let err = self.error(err);

        match listed {
            Some(books) if books.iter().any(|book| book.id == id) => {
                let text = format!("Cannot create address book `{id}`: it exists already");
                err.wrap(PimErrorCode::AddressbookDuplicate, text)
            }
            _ => err,
        }
    }

    /// The failure of a request on the card `id`, not found when the
    /// server holds no such card.
    fn card_error(&self, addressbook: &str, id: &str, err: WebdavClientError) -> PimError {
        match is_missing(&err) {
            true => card_not_found(addressbook, id, err),
            false => self.error(err),
        }
    }

    /// The failure of the read an update gated on no version sends first.
    fn read_error(&self, addressbook: &str, id: &str, err: WebdavClientError) -> PimError {
        let err = match is_missing(&err) {
            true => card_not_found(addressbook, id, err),
            false => CARDDAV.failed(err),
        };

        let code = err.code;
        let text = format!("Cannot read the current version of card `{id}`");
        CARDDAV.explained(&self.auth, err.wrap(code, text))
    }

    /// The failure of a `PUT`, a refused vCard said so over the answer of
    /// the server, its code kept.
    fn write_error(&self, err: WebdavClientError) -> PimError {
        let invalid = CARDDAV.is_invalid(&err);
        let err = self.error(err);

        match invalid {
            true => {
                let code = err.code;
                err.wrap(code, "The server rejected the vCard as invalid")
            }
            false => err,
        }
    }

    /// The failure of the `PUT` adding a card to `addressbook`, not found
    /// when the server holds no such collection.
    fn add_error(&self, addressbook: &str, err: WebdavClientError) -> PimError {
        match lacks_collection(&err) {
            true => addressbook_not_found(addressbook, err),
            false => self.write_error(err),
        }
    }
}

impl PimBackend for CarddavPimConfig {
    type Session = WebdavSession;
}

impl<V: NetIo> PimSessionOpen<V> for CarddavPimConfig {
    /// Builds the session on the header [`WebdavPimAuth`] makes of
    /// `secret`. The home set is discovered from a server, a failure
    /// closing the connections; one given is taken as it is, no request
    /// sent.
    async fn session_open(&self, io: Io<V>, secret: Option<SecretString>) -> Result<WebdavSession> {
        let mut session = CARDDAV.session(&self.root, self.auth.header(secret)?)?;
        session.layer.alpn = self.alpn.clone();
        session.profile = self.profile;

        if let WebdavPimRoot::Home(home) = &self.root {
            session.addressbook_home_set = Some(home.clone());
            return Ok(session);
        }

        if let WebdavPimRoot::Server(_) = &self.root {
            CARDDAV.probe(io, &mut session, self.warn).await;
        }

        if let Err(err) = session.addressbook_home_discover(io).await {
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

/// CardDAV (RFC 6352).
impl PimCapabilities for CarddavPimConfig {
    const CAPABILITIES: &'static [(C, PimSupport)] = &[
        (C::AddressbookList, Full),
        (C::AddressbookCreate, Server(FORBIDDEN)),
        (C::AddressbookCreateId, Full),
        (C::AddressbookUpdate, Full),
        (C::AddressbookDelete, Server(FORBIDDEN)),
        (C::AddressbookUpdateDescription, Full),
        (C::AddressbookUpdateColor, Full),
        (C::CardList, Full),
        (C::CardRead, Full),
        (C::CardAdd, Full),
        (C::CardUpdate, Full),
        (C::CardDelete, Full),
        (C::CardUpdateIfMatch, Full),
        (
            C::CardDeleteIfMatch,
            Partial("the server may ignore it, as iCloud does"),
        ),
    ];
}

impl<V: NetIo> PimAddressbookList<V> for CarddavPimConfig {
    /// Every address book under the home set, by id, its id standing for a
    /// name the server does not give. None is the default one.
    async fn addressbook_list(
        &self,
        io: Io<V>,
        session: &mut WebdavSession,
        _params: &PimCollectionListParams,
    ) -> Result<PimCollections> {
        let listed = addressbooks(io, session).await;
        let listed = listed.map_err(|err| self.error(err))?;
        let collections = listed.into_iter().map(|book| PimCollection {
            name: book.display_name.unwrap_or_else(|| book.id.clone()),
            id: book.id,
            description: book.description,
            color: book.color,
            default: false,
        });

        Ok(PimCollections {
            collections: collections.collect(),
        })
    }
}

impl<V: NetIo> PimAddressbookCreate<V> for CarddavPimConfig {
    /// Creates the collection under the id given, else under the name. A
    /// refusal that may be a duplicate reads the home set to tell.
    async fn addressbook_create(
        &self,
        io: Io<V>,
        session: &mut WebdavSession,
        params: &PimCollectionCreateParams<'_>,
    ) -> Result<PimCollectionCreated> {
        let id = params.id.unwrap_or(params.name);
        carddav_addressbook_name_check(id)?;

        let home = session.addressbook_home().map_err(|err| self.error(err))?;
        let book = CarddavAddressbook {
            id: id.to_string(),
            display_name: Some(params.name.to_string()),
            description: params.description.map(ToString::to_string),
            color: params.color.map(ToString::to_string),
            ..Default::default()
        };
        let create = session.run(io, async |http, base, auth, ua| {
            carddav_addressbook_create(http, base, auth, ua, &home, &book).await
        });

        if let Err(err) = create.await {
            let err = WebdavClientError::from(err);
            let listed = match asks_listing(&err) {
                true => addressbooks(io, session).await.ok(),
                false => None,
            };
            return Err(self.create_error(id, err, listed.as_ref()));
        }

        Ok(PimCollectionCreated {
            id: book.id,
            ..Default::default()
        })
    }
}

impl<V: NetIo> PimAddressbookUpdate<V> for CarddavPimConfig {
    /// Writes the properties given and removes those cleared, in one
    /// `PROPPATCH`.
    async fn addressbook_update(
        &self,
        io: Io<V>,
        session: &mut WebdavSession,
        params: &PimCollectionUpdateParams<'_>,
    ) -> Result<PimCollectionUpdated> {
        carddav_addressbook_id_check(params.id)?;

        let home = session.addressbook_home().map_err(|err| self.error(err))?;
        let owned = |value: Option<&str>| value.map(ToString::to_string);
        let patch = CarddavAddressbookPatch {
            id: params.id.to_string(),
            display_name: params.name.map(|name| Some(name.to_string())),
            description: params.description.map(owned),
            color: params.color.map(owned),
        };
        let update = session.run(io, async |http, base, auth, ua| {
            carddav_addressbook_update(http, base, auth, ua, &home, &patch).await
        });

        let updated = update.await.map_err(WebdavClientError::from);
        let updated = updated.and_then(check_properties_accepted);
        updated.map_err(|err| self.addressbook_error(params.id, err))?;
        Ok(PimCollectionUpdated)
    }
}

impl<V: NetIo> PimAddressbookDelete<V> for CarddavPimConfig {
    async fn addressbook_delete(
        &self,
        io: Io<V>,
        session: &mut WebdavSession,
        params: &PimCollectionDeleteParams<'_>,
    ) -> Result<PimCollectionDeleted> {
        let id = params.id;
        carddav_addressbook_id_check(id)?;

        let home = session.addressbook_home().map_err(|err| self.error(err))?;
        let delete = session.run(io, async |http, base, auth, ua| {
            carddav_addressbook_delete(http, base, auth, ua, &home, id).await
        });

        let deleted = delete.await;
        deleted.map_err(|err| self.addressbook_error(id, err.into()))?;
        Ok(PimCollectionDeleted)
    }
}

impl<V: NetIo> PimCardList<V> for CarddavPimConfig {
    /// Reads the whole address book, by id, then cuts the page over the
    /// cards read; the errors of the others come with the first page.
    async fn card_list(
        &self,
        io: Io<V>,
        session: &mut WebdavSession,
        params: &PimItemListParams<'_>,
    ) -> Result<PimItems> {
        let addressbook = params.collection;
        carddav_addressbook_id_check(addressbook)?;

        let path = session.addressbook_path(addressbook);
        let path = path.map_err(|err| self.error(err))?;
        let opts = CarddavCardListOptions::default();
        let list = session.run(io, async |http, base, auth, ua| {
            carddav_card_list(http, base, auth, ua, &path, &opts).await
        });

        let listed = list.await;
        let listed = listed.map_err(|err| self.addressbook_error(addressbook, err.into()))?;
        let items = listed.cards.into_iter().map(|entry| {
            let CarddavCardEntry { id, etag, data, .. } = entry;
            item(addressbook, id, etag, data)
        });

        let listed = WebdavPimListed {
            items: items.collect(),
            unreadable: listed.unreadable,
            truncated: listed.truncated,
        };
        Ok(CARDDAV.page(listed, params.skip, params.take))
    }
}

impl<V: NetIo> PimCardGet<V> for CarddavPimConfig {
    async fn card_get(
        &self,
        io: Io<V>,
        session: &mut WebdavSession,
        params: &PimItemGetParams<'_>,
    ) -> Result<PimItemRead> {
        let PimItemGetParams { collection, id } = *params;
        carddav_card_id_check(collection, id)?;

        let body = card(io, session, collection, id).await;
        let body = body.map_err(|err| self.card_error(collection, id, err))?;

        Ok(PimItemRead {
            item: item(collection, id.to_string(), body.etag, body.data),
            ..Default::default()
        })
    }
}

impl<V: NetIo + RandomIo> PimCardAdd<V> for CarddavPimConfig {
    /// Creates the card under a random UUID followed by `.vcf`, the id
    /// answered being the one the server names it by when it says so.
    async fn card_add(
        &self,
        io: Io<V>,
        session: &mut WebdavSession,
        params: &PimItemAddParams<'_>,
    ) -> Result<PimItemAdded> {
        let addressbook = params.collection;
        carddav_addressbook_id_check(addressbook)?;

        let id = format!("{}.vcf", uuid_v4(io).await?);
        let path = session.addressbook_path(addressbook);
        let path = path.map_err(|err| self.error(err))?;
        let vcard = params.contents.to_vec();
        let create = session.run(io, async |http, base, auth, ua| {
            carddav_card_create(http, base, auth, ua, &path, &id, vcard).await
        });

        let created = create.await;
        let created = created.map_err(|err| self.add_error(addressbook, err.into()))?;

        Ok(PimItemAdded {
            id: created.id,
            etag: created.etag,
            ..Default::default()
        })
    }
}

impl<V: NetIo> PimCardUpdate<V> for CarddavPimConfig {
    /// Writes the card over the version given, else over the one a read
    /// finds first, a `PUT` gated on none creating a card that is missing.
    /// A card read without a version is written ungated.
    async fn card_update(
        &self,
        io: Io<V>,
        session: &mut WebdavSession,
        params: &PimItemUpdateParams<'_>,
    ) -> Result<PimItemUpdated> {
        let PimItemUpdateParams { collection, id, .. } = *params;
        carddav_card_id_check(collection, id)?;

        let etag = match params.if_match {
            Some(etag) => Some(etag.to_string()),
            None => {
                let read = card(io, session, collection, id).await;
                read.map_err(|err| self.read_error(collection, id, err))?
                    .etag
            }
        };

        let path = session.addressbook_path(collection);
        let path = path.map_err(|err| self.error(err))?;
        let etag = etag.as_deref();
        let vcard = params.contents.to_vec();
        let update = session.run(io, async |http, base, auth, ua| {
            carddav_card_update(http, base, auth, ua, &path, id, vcard, etag).await
        });

        let updated = update.await;
        let updated = updated.map_err(|err| self.write_error(err.into()))?;

        Ok(PimItemUpdated {
            etag: updated.etag,
            ..Default::default()
        })
    }
}

impl<V: NetIo> PimCardDelete<V> for CarddavPimConfig {
    async fn card_delete(
        &self,
        io: Io<V>,
        session: &mut WebdavSession,
        params: &PimItemDeleteParams<'_>,
    ) -> Result<PimItemDeleted> {
        let PimItemDeleteParams {
            collection,
            id,
            if_match,
        } = *params;
        carddav_card_id_check(collection, id)?;

        let path = session.addressbook_path(collection);
        let path = path.map_err(|err| self.error(err))?;
        let delete = session.run(io, async |http, base, auth, ua| {
            carddav_card_delete(http, base, auth, ua, &path, id, if_match).await
        });

        let deleted = delete.await;
        deleted.map_err(|err| self.card_error(collection, id, err.into()))?;
        Ok(PimItemDeleted::default())
    }
}

/// Unsupported: a caller matches the cards it lists.
impl<V> PimCardSearch<V> for CarddavPimConfig {}

/// By `sync-collection` (RFC 6578), else by `PROPFIND`, bodies by multiget.
/// It lists no head: what arrives during a round is in the next delta.
impl<V: NetIo + PimSyncBodyIo> PimSync<V> for CarddavPimConfig {
    async fn enumerate(
        &self,
        io: Io<V>,
        session: &mut WebdavSession,
        params: &PimSyncParams<'_>,
    ) -> Result<PimSyncListed> {
        let collection = params.collection;
        let failed = |err| self.addressbook_error(collection, err);

        if let PimSyncListing::Items(ids) = params.listing {
            let bodies = bodies(io, session, collection, ids).await;
            return bodies.map(WebdavPimBodies::listed).map_err(failed);
        }

        let sync = WebdavPimSync {
            name: CARDDAV.name,
            path: session.addressbook_path(collection).map_err(failed)?,
            reports: may_sync(&session.addressbook_reports, collection),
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
        let bodies = bodies.map_err(|err| self.addressbook_error(params.collection, err))?;
        bodies.hand_over(io).await
    }
}

/// Refuses an address book id no collection can have (empty, or holding an
/// empty, `.` or `..` segment), not found.
pub fn carddav_addressbook_id_check(id: &str) -> Result<()> {
    check_collection_id(id).map_err(|err| addressbook_not_found(id, err.into()))
}

/// Refuses the id of an address book to create, its name when it is given
/// none, that no collection can have.
pub fn carddav_addressbook_name_check(name: &str) -> Result<()> {
    if name.is_empty() {
        let text = "Addressbook name cannot be empty";
        return Err(PimError::new(PimErrorCode::Backend, text));
    }

    check_collection_id(name).map_err(|err| {
        let text = format!("Addressbook name `{name}` names no CardDAV collection");
        CARDDAV.failed(err.into()).wrap(PimErrorCode::Backend, text)
    })
}

/// Refuses an address book id no collection can have, then a card id no
/// resource can have, not found.
pub fn carddav_card_id_check(addressbook: &str, id: &str) -> Result<()> {
    carddav_addressbook_id_check(addressbook)?;
    check_resource_id(id).map_err(|err| card_not_found(addressbook, id, err.into()))
}

/// The failure of the address book `id` the server does not hold.
fn addressbook_not_found(id: &str, err: WebdavClientError) -> PimError {
    let text = format!("Addressbook `{id}` not found");
    let err = CARDDAV.failed(err);
    err.wrap(PimErrorCode::AddressbookNotFound, text)
}

/// The failure of the card `id` the address book does not hold.
fn card_not_found(addressbook: &str, id: &str, err: WebdavClientError) -> PimError {
    let text = format!("Card `{id}` not found in address book `{addressbook}`");
    CARDDAV.failed(err).wrap(PimErrorCode::CardNotFound, text)
}

/// Every address book of the home set, the reports of each cached.
async fn addressbooks<V: NetIo>(
    io: Io<V>,
    session: &mut WebdavSession,
) -> result::Result<BTreeSet<CarddavAddressbook>, WebdavClientError> {
    let home = session.addressbook_home()?;
    let list = session.run(io, async |http, base, auth, ua| {
        carddav_addressbook_list(http, base, auth, ua, &home).await
    });

    let addressbooks = list.await?;
    session.cache_addressbook_reports(&addressbooks);
    Ok(addressbooks)
}

/// The card `id` of the address book at `path`, with its version.
async fn card<V: NetIo>(
    io: Io<V>,
    session: &mut WebdavSession,
    addressbook: &str,
    id: &str,
) -> result::Result<CarddavCardBody, WebdavClientError> {
    let path = session.addressbook_path(addressbook)?;
    let read = session.run(io, async |http, base, auth, ua| {
        carddav_card_read(http, base, auth, ua, &path, id).await
    });

    Ok(read.await?)
}

/// Reads the cards `ids` at once, no request sent for none.
async fn bodies<V: NetIo>(
    io: Io<V>,
    session: &mut WebdavSession,
    addressbook: &str,
    ids: &[&str],
) -> result::Result<WebdavPimBodies, WebdavClientError> {
    let path = session.addressbook_path(addressbook)?;
    check_resource_ids(ids)?;

    if ids.is_empty() {
        return Ok(WebdavPimBodies {
            items: Vec::new(),
            unreadable: Vec::new(),
        });
    }

    let multiget = session.run(io, async |http, base, auth, ua| {
        carddav_card_multiget(http, base, auth, ua, &path, ids).await
    });
    let read = multiget.await?;
    let items = read.cards.into_iter();

    Ok(WebdavPimBodies {
        items: items.map(|card| (card.id, card.etag, card.data)).collect(),
        unreadable: read.unreadable,
    })
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use io_pim::{
        collection::PimItemSearchParams, contact::PimCardSearchParams, session::PimSession,
    };
    use url::Url;

    use crate::{
        pim::{carddav::*, hand::*},
        rfc4918::{WebdavPropFailure, send::WebdavSendError},
    };

    const VCARD: &[u8] = b"BEGIN:VCARD\r\nVERSION:4.0\r\nUID:c1\r\nFN:Jane\r\nEND:VCARD\r\n";

    /// The name the random bytes of [`hand`] give a card.
    const MINTED: &str = "ffffffff-ffff-4fff-bfff-ffffffffffff.vcf";

    /// Ids addressing the collection of a card, its parent or the root.
    const CLIMBING: &[&str] = &["", ".", "..", "a/../..", "a//b", "%2e%2e"];

    fn config(root: WebdavPimRoot) -> CarddavPimConfig {
        CarddavPimConfig {
            root,
            alpn: vec!["http/1.1".into()],
            auth: WebdavPimAuth::Basic {
                username: "alice".into(),
            },
            profile: NetProfile(7),
            warn,
        }
    }

    fn server(server: &str) -> CarddavPimConfig {
        config(WebdavPimRoot::Server(server.into()))
    }

    /// A configuration naming its home set, and the session it opens.
    fn home() -> (CarddavPimConfig, WebdavSession) {
        let home = Url::parse("http://dav.x/books/").unwrap();
        let config = config(WebdavPimRoot::Home(home));
        let session = hand(&[], open(&config)).ok();
        (config, session)
    }

    async fn open(config: &CarddavPimConfig) -> Result<WebdavSession> {
        let secret = Some(SecretString::from("p"));
        config.session_open(IO, secret).await
    }

    fn principal() -> Vec<u8> {
        let href = "<d:href>/p/alice/</d:href>";
        let props = format!("<d:current-user-principal>{href}</d:current-user-principal>");
        multistatus(&found("/", &props))
    }

    fn home_set() -> Vec<u8> {
        let href = "<d:href>/books/</d:href>";
        let props = format!("<c:addressbook-home-set>{href}</c:addressbook-home-set>");
        multistatus(&found("/p/alice/", &props))
    }

    /// The listing entry of the address book `id`.
    fn book(id: &str, props: &str) -> String {
        let kind = "<d:resourcetype><d:collection/><c:addressbook/></d:resourcetype>";
        found(&format!("/books/{id}/"), &format!("{kind}{props}"))
    }

    /// The listing entry of the card `id`.
    fn entry(id: &str) -> String {
        let props =
            format!("<d:getetag>\"e-{id}\"</d:getetag><c:address-data>{id}</c:address-data>");
        found(&format!("/books/a/{id}"), &props)
    }

    fn redirect(to: &str) -> Vec<u8> {
        response("301 Moved Permanently", &format!("Location: {to}\r\n"), "")
    }

    fn page<'a>(skip: usize, take: Option<usize>) -> PimItemListParams<'a> {
        PimItemListParams {
            collection: "a",
            skip,
            take,
        }
    }

    fn update(if_match: Option<&str>) -> PimItemUpdateParams<'_> {
        PimItemUpdateParams {
            collection: "a",
            id: "c.vcf",
            contents: VCARD,
            if_match,
            read: None,
        }
    }

    const ADD: PimItemAddParams<'static> = PimItemAddParams {
        collection: "a",
        contents: VCARD,
    };

    const GET: PimItemGetParams<'static> = PimItemGetParams {
        collection: "a",
        id: "c.vcf",
    };

    const CREATE: PimCollectionCreateParams<'static> = PimCollectionCreateParams {
        id: None,
        name: "Work",
        description: None,
        color: None,
    };

    #[test]
    fn a_home_opens_with_no_request() {
        let home = Url::parse("https://dav.x/books/").unwrap();
        let config = config(WebdavPimRoot::Home(home.clone()));
        let ran = hand(&[], open(&config));
        assert!(ran.connects.is_empty());

        let session = ran.ok();
        assert_eq!(session.addressbook_home_set, Some(home.clone()));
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
        assert_eq!(ran.connects.len(), 1);
        assert_eq!(ran.connects[0].profile, NetProfile(7));

        let session = ran.ok();
        let home = session.addressbook_home_set.as_ref();
        assert_eq!(home.unwrap().as_str(), "http://dav.x/books/");
        assert!(!session.handles().is_empty());

        let ran = hand(&[], config.session_close(IO, session));
        assert_eq!(ran.closed, 1);
        ran.ok();
    }

    #[test]
    fn a_base_opens_on_the_home_set_unprobed() {
        let base = Url::parse("https://dav.x/").unwrap();
        let config = config(WebdavPimRoot::Base(base));
        let ran = hand(&[principal(), home_set()], open(&config));
        assert_eq!(ran.lines(), ["PROPFIND /", "PROPFIND /p/alice/"]);
        ran.ok();
    }

    #[test]
    fn a_bare_https_origin_is_probed_without_the_credential() {
        let config = server("x.org");
        let responses = [redirect("https://dav.x.org/dav/"), principal(), home_set()];
        let ran = hand(&responses, open(&config));

        assert_eq!(
            ran.lines(),
            [
                "GET /.well-known/carddav",
                "PROPFIND /dav/",
                "PROPFIND /p/alice/"
            ]
        );
        assert_eq!(ran.header(0, "authorization"), None);
        assert_eq!(ran.header(1, "host"), Some("dav.x.org"));
        assert!(ran.header(1, "authorization").is_some());
        assert_eq!(
            warned(),
            [
                "the .well-known/carddav probe moved the DAV root from https://x.org to \
                 https://dav.x.org, which now receives the credential"
            ]
        );
        assert_eq!(ran.ok().base_url.as_str(), "https://dav.x.org/dav/");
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

    /// The session is never given, the warning is.
    #[test]
    fn a_redirect_ignored_is_told_though_the_discovery_fails() {
        let config = server("https://x.org");
        let missing = response("404 Not Found", "", "");
        let ran = hand(&[redirect("http://x.org/dav/"), missing], open(&config));

        assert_eq!(ran.lines(), ["GET /.well-known/carddav", "PROPFIND /"]);
        assert_eq!(
            warned(),
            ["ignore the .well-known/carddav redirect to http://x.org/dav/: it is not https"]
        );
        assert_eq!(ran.closed, ran.connects.len());
        assert_eq!(ran.err().code.name(), "backend");
    }

    #[test]
    fn a_probe_that_fails_leaves_the_origin() {
        let config = server("https://x.org");
        let missing = response("404 Not Found", "", "");
        let ran = hand(&[missing, principal(), home_set()], open(&config));
        assert_eq!(ran.ok().base_url.as_str(), "https://x.org/");
        assert!(warned().is_empty());
    }

    #[test]
    fn a_credential_refused_on_opening_is_coded_secret() {
        let refused = [response("401 Unauthorized", "", "")];
        let mut config = server("http://dav.x/dav/");

        let ran = hand(&refused, open(&config));
        assert_eq!(ran.closed, 1);
        let err = ran.err();
        assert_eq!(err.code.name(), "secret");
        let text = err.text;

        config.auth = WebdavPimAuth::None;
        let ran = hand(&refused, open(&config));
        assert_eq!(ran.header(0, "authorization"), None);
        let err = ran.err();
        assert_eq!(err.code.name(), "secret");
        assert_eq!(
            err.text,
            "CardDAV server answered 401: it asks for credentials, \
             and the account configures no `auth`"
        );
        assert_eq!(err.sources, [text]);
    }

    /// The secret is read before the server, as an account wrong on both
    /// has always said.
    #[test]
    fn a_user_name_basic_cannot_send_fails_the_opening() {
        let mut config = server("ftp://dav.x/");
        config.auth = WebdavPimAuth::Basic {
            username: "a:b".into(),
        };
        let ran = hand(&[], open(&config));
        assert!(!ran.err().text.contains("ftp"));
    }

    #[test]
    fn a_bearer_token_is_sent_as_one() {
        let (mut config, _) = home();
        config.auth = WebdavPimAuth::Bearer;
        let mut session = hand(&[], open(&config)).ok();
        let list = config.addressbook_list(IO, &mut session, &PimCollectionListParams);
        let ran = hand(&[multistatus("")], list);
        assert_eq!(ran.header(0, "authorization"), Some("Bearer p"));
    }

    #[test]
    fn address_books_are_listed_by_id_with_an_id_for_a_missing_name() {
        let (config, mut session) = home();
        let named = "<d:displayname>Work</d:displayname>\
                     <c:addressbook-description>Colleagues</c:addressbook-description>";
        let listed = multistatus(&format!("{}{}", book("b", named), book("a", "")));
        let list = config.addressbook_list(IO, &mut session, &PimCollectionListParams);
        let ran = hand(&[listed], list);
        assert_eq!(ran.lines(), ["PROPFIND /books/"]);

        let listed = ran.ok().collections;
        assert_eq!(listed.len(), 2);
        assert_eq!((&*listed[0].id, &*listed[0].name), ("a", "a"));
        assert_eq!((&*listed[1].id, &*listed[1].name), ("b", "Work"));
        assert_eq!(listed[1].description.as_deref(), Some("Colleagues"));
        assert!(session.addressbook_reports.contains_key("a"));
    }

    #[test]
    fn an_address_book_is_created_under_its_id_else_its_name() {
        let (config, mut session) = home();
        let created = [response("201 Created", "", "")];

        let ran = hand(
            &created,
            config.addressbook_create(IO, &mut session, &CREATE),
        );
        assert_eq!(ran.lines(), ["MKCOL /books/Work/"]);
        assert_eq!(ran.ok().id, "Work");

        let params = PimCollectionCreateParams {
            id: Some("w"),
            description: Some("Colleagues"),
            color: Some("#ff0000"),
            ..CREATE
        };
        let ran = hand(
            &created,
            config.addressbook_create(IO, &mut session, &params),
        );
        assert_eq!(ran.lines(), ["MKCOL /books/w/"]);
        for value in ["Work", "Colleagues", "#ff0000"] {
            assert!(ran.requests[0].contains(value), "{value}");
        }
        assert_eq!(ran.ok().id, "w");
    }

    #[test]
    fn a_creation_refused_over_a_listed_address_book_is_a_duplicate() {
        for status in ["403 Forbidden", "405 Method Not Allowed"] {
            let (config, mut session) = home();
            let responses = [response(status, "", ""), multistatus(&book("Work", ""))];
            let create = config.addressbook_create(IO, &mut session, &CREATE);
            let ran = hand(&responses, create);
            assert_eq!(ran.lines(), ["MKCOL /books/Work/", "PROPFIND /books/"]);

            let err = ran.err();
            assert_eq!(err.code.name(), "addressbook-duplicate");
            assert_eq!(
                err.text,
                "Cannot create address book `Work`: it exists already"
            );
            assert_eq!(err.sources.len(), 1);
        }
    }

    /// The listing names a collection by its decoded segment, one that
    /// would not encode back kept as served.
    #[test]
    fn an_address_book_created_twice_is_a_duplicate_however_it_is_served() {
        for (name, segment) in [("My Book", "My%20Book"), ("a%2Fb", "a%2Fb")] {
            let (config, mut session) = home();
            let params = PimCollectionCreateParams { name, ..CREATE };
            let responses = [
                response("405 Method Not Allowed", "", ""),
                multistatus(&book(segment, "")),
            ];
            let create = config.addressbook_create(IO, &mut session, &params);
            let ran = hand(&responses, create);
            assert_eq!(ran.lines()[0], format!("MKCOL /books/{segment}/"));

            let err = ran.err();
            assert_eq!(err.code.name(), "addressbook-duplicate");
            assert!(err.text.contains(&format!("`{name}`")), "{}", err.text);
            assert!(err.sources[0].contains("405"), "{:?}", err.sources);
        }
    }

    #[test]
    fn a_creation_refused_whose_listing_fails_stays_the_refusal() {
        for (status, code) in [
            ("403 Forbidden", "permission-denied"),
            ("405 Method Not Allowed", "backend"),
        ] {
            let (config, mut session) = home();
            let failed = response("500 Internal Server Error", "", "");
            let create = config.addressbook_create(IO, &mut session, &CREATE);
            let ran = hand(&[response(status, "", ""), failed], create);
            assert_eq!(ran.lines(), ["MKCOL /books/Work/", "PROPFIND /books/"]);

            let err = ran.err();
            assert_eq!(err.code.name(), code);
            assert!(err.text.contains(&status[..3]), "{}", err.text);
            assert!(err.sources.is_empty());
        }
    }

    #[test]
    fn a_creation_refused_otherwise_stays_the_refusal() {
        let (config, mut session) = home();
        let responses = [response("403 Forbidden", "", ""), multistatus("")];
        let ran = hand(
            &responses,
            config.addressbook_create(IO, &mut session, &CREATE),
        );
        let err = ran.err();
        assert_eq!(err.code.name(), "permission-denied");
        assert!(err.sources.is_empty());

        for (status, code) in [
            ("507 Insufficient Storage", "quota-exceeded"),
            ("409 Conflict", "backend"),
            ("500 Internal Server Error", "backend"),
        ] {
            let (config, mut session) = home();
            let create = config.addressbook_create(IO, &mut session, &CREATE);
            let err = hand(&[response(status, "", "")], create).err();
            assert_eq!(err.code.name(), code, "{status}");
        }
    }

    #[test]
    fn an_address_book_update_sets_clears_and_keeps() {
        let (config, mut session) = home();
        let params = PimCollectionUpdateParams {
            id: "a",
            name: Some("Friends"),
            description: Some(None),
            color: None,
        };
        let props = "<d:displayname/><c:addressbook-description/>";
        let updated = multistatus(&found("/books/a/", props));
        let update = config.addressbook_update(IO, &mut session, &params);
        let ran = hand(&[updated], update);

        assert_eq!(ran.lines(), ["PROPPATCH /books/a/"]);
        let (set, removed) = ran.requests[0].split_once("remove>").unwrap();
        assert!(set.contains("Friends"));
        assert!(removed.contains("addressbook-description"));
        assert!(!ran.requests[0].contains("color"));
        ran.ok();
    }

    #[test]
    fn a_missing_address_book_is_not_found_whatever_is_asked_of_it() {
        let gone = [response("404 Not Found", "", "")];
        let (config, mut session) = home();
        let session = &mut session;
        let params = PimCollectionUpdateParams {
            id: "a",
            name: Some("x"),
            description: None,
            color: None,
        };
        let delete = PimCollectionDeleteParams { id: "a" };
        let conflict = [response("409 Conflict", "", "")];
        let errors = [
            hand(&gone, config.addressbook_update(IO, session, &params)).err(),
            hand(&gone, config.addressbook_delete(IO, session, &delete)).err(),
            hand(&gone, config.card_list(IO, session, &page(0, None))).err(),
            hand(&gone, config.card_add(IO, session, &ADD)).err(),
            hand(&conflict, config.card_add(IO, session, &ADD)).err(),
        ];

        for err in errors {
            assert_eq!(err.code.name(), "addressbook-not-found");
            assert_eq!(err.text, "Addressbook `a` not found");
            assert_eq!(err.sources.len(), 1);
        }

        let forbidden = [response("403 Forbidden", "", "")];
        let deleted = config.addressbook_delete(IO, session, &delete);
        let err = hand(&forbidden, deleted).err();
        assert_eq!(err.code.name(), "permission-denied");
    }

    /// The page is cut over the cards read, the unreadable one named with
    /// the first page.
    #[test]
    fn a_page_of_cards_names_the_unreadable_ones_first() {
        let refused = "<d:response><d:href>/books/a/2.vcf</d:href>\
                       <d:status>HTTP/1.1 403 Forbidden</d:status></d:response>";
        let (first, third, fourth) = (entry("1.vcf"), entry("3.vcf"), entry("4.vcf"));
        let listed = [multistatus(&format!("{fourth}{first}{refused}{third}"))];
        let (config, mut session) = home();

        let params = page(0, Some(2));
        let list = config.card_list(IO, &mut session, &params);
        let ran = hand(&listed, list);
        assert_eq!(ran.lines(), ["REPORT /books/a/"]);
        let cards = ran.ok();
        let ids = Vec::from_iter(cards.items.iter().map(|card| card.id.as_str()));
        assert_eq!(ids, ["1.vcf", "3.vcf"]);
        assert!(cards.more);
        assert_eq!(cards.items[0].collection, "a");
        assert_eq!(cards.items[0].etag.as_deref(), Some("e-1.vcf"));
        assert_eq!(cards.items[0].contents.as_deref(), Some(&b"1.vcf"[..]));
        assert_eq!(cards.errors.len(), 1);
        assert_eq!(cards.errors[0].0.as_deref(), Some("2.vcf"));
        assert_eq!(cards.errors[0].1.code.name(), "permission-denied");

        let params = page(2, Some(2));
        let list = config.card_list(IO, &mut session, &params);
        let cards = hand(&listed, list).ok();
        assert_eq!(cards.items.len(), 1);
        assert_eq!(cards.items[0].id, "4.vcf");
        assert!(!cards.more && cards.errors.is_empty());
    }

    #[test]
    fn a_card_is_read_as_the_server_stores_it() {
        let (config, mut session) = home();
        let vcard = str::from_utf8(VCARD).unwrap();
        let read = response("200 OK", "ETag: \"e1\"\r\n", vcard);
        let ran = hand(&[read], config.card_get(IO, &mut session, &GET));
        assert_eq!(ran.lines(), ["GET /books/a/c.vcf"]);

        let card = ran.ok().item;
        assert_eq!((&*card.id, &*card.collection), ("c.vcf", "a"));
        assert_eq!(card.etag.as_deref(), Some("e1"));
        assert_eq!(card.contents.as_deref(), Some(VCARD));
    }

    #[test]
    fn a_missing_card_is_not_found() {
        let (config, mut session) = home();
        let delete = PimItemDeleteParams {
            collection: "a",
            id: "c.vcf",
            if_match: None,
        };

        for status in ["404 Not Found", "410 Gone"] {
            let gone = [response(status, "", "")];
            let errors = [
                hand(&gone, config.card_get(IO, &mut session, &GET)).err(),
                hand(&gone, config.card_delete(IO, &mut session, &delete)).err(),
            ];

            for err in errors {
                assert_eq!(err.code.name(), "card-not-found");
                assert_eq!(err.text, "Card `c.vcf` not found in address book `a`");
                assert_eq!(err.sources.len(), 1);
            }
        }
    }

    #[test]
    fn a_card_is_added_under_a_random_name() {
        let (config, mut session) = home();
        let created = response("201 Created", "ETag: \"e1\"\r\n", "");
        let ran = hand(&[created], config.card_add(IO, &mut session, &ADD));
        assert_eq!(ran.lines(), [format!("PUT /books/a/{MINTED}")]);
        assert_eq!(ran.header(0, "if-none-match"), Some("*"));

        let added = ran.ok();
        assert_eq!(added.id, MINTED);
        assert_eq!(added.etag.as_deref(), Some("e1"));

        let renamed = response("201 Created", "Location: /books/a/own\r\n", "");
        let ran = hand(&[renamed], config.card_add(IO, &mut session, &ADD));
        assert_eq!(ran.ok().id, "own");
    }

    #[test]
    fn a_card_the_server_refuses_says_why() {
        let error = |name: &str| {
            format!(
                "<d:error xmlns:d=\"DAV:\" xmlns:c=\"urn:ietf:params:xml:ns:carddav\">\
                 <c:{name}/></d:error>"
            )
        };
        let (config, mut session) = home();
        let session = &mut session;

        for status in ["403 Forbidden", "409 Conflict"] {
            let duplicate = [response(status, "", &error("no-uid-conflict"))];
            let err = hand(&duplicate, config.card_add(IO, session, &ADD)).err();
            assert_eq!(err.code.name(), "item-duplicate");
            assert!(err.sources.is_empty());
        }

        let quota = "<d:error><d:quota-not-exceeded/>vCard too large</d:error>";
        let refusals = [
            ("403 Forbidden", error("valid-address-data"), "card-invalid"),
            (
                "403 Forbidden",
                error("supported-address-data"),
                "card-invalid",
            ),
            ("403 Forbidden", "VCARD parse error".into(), "card-invalid"),
            (
                "400 Bad Request",
                "null vcard or UID missing from vcard".into(),
                "card-invalid",
            ),
            ("403 Forbidden", quota.into(), "quota-exceeded"),
        ];
        let params = update(Some("e"));

        for (status, body, code) in refusals {
            let refused = [response(status, "", &body)];
            let errors = [
                hand(&refused, config.card_add(IO, session, &ADD)).err(),
                hand(&refused, config.card_update(IO, session, &params)).err(),
            ];
            for err in errors {
                assert_eq!(err.code.name(), code, "{status} {body}");
                assert_eq!(err.text, "The server rejected the vCard as invalid");
                assert_eq!(err.sources.len(), 1);
                assert!(err.sources[0].contains(&status[..3]));
            }
        }
    }

    #[test]
    fn an_update_naming_no_version_is_gated_on_the_one_read() {
        let (config, mut session) = home();
        let read = response("200 OK", "ETag: \"e1\"\r\n", "x");
        let written = response("204 No Content", "ETag: \"e2\"\r\n", "");
        let params = update(None);
        let write = config.card_update(IO, &mut session, &params);
        let ran = hand(&[read, written], write);
        assert_eq!(ran.lines(), ["GET /books/a/c.vcf", "PUT /books/a/c.vcf"]);
        assert_eq!(ran.header(0, "if-match"), None);
        assert_eq!(ran.header(1, "if-match"), Some("\"e1\""));
        assert!(ran.requests[1].ends_with(str::from_utf8(VCARD).unwrap()));
        assert_eq!(ran.ok().etag.as_deref(), Some("e2"));
    }

    #[test]
    fn an_update_naming_a_stale_version_fails() {
        let (config, mut session) = home();
        let stale = [response("412 Precondition Failed", "", "")];
        let params = update(Some("old"));
        let write = config.card_update(IO, &mut session, &params);
        let ran = hand(&stale, write);
        assert_eq!(ran.lines(), ["PUT /books/a/c.vcf"]);
        assert_eq!(ran.header(0, "if-match"), Some("\"old\""));
        assert_eq!(ran.err().code.name(), "precondition-failed");

        let delete = PimItemDeleteParams {
            collection: "a",
            id: "c.vcf",
            if_match: Some("old"),
        };
        let ran = hand(&stale, config.card_delete(IO, &mut session, &delete));
        assert_eq!(ran.header(0, "if-match"), Some("\"old\""));
        assert_eq!(ran.err().code.name(), "precondition-failed");
    }

    #[test]
    fn an_update_that_cannot_read_the_card_first_says_so() {
        let (mut config, mut session) = home();
        let gone = [response("404 Not Found", "", "")];
        let params = update(None);
        let write = config.card_update(IO, &mut session, &params);
        let err = hand(&gone, write).err();
        assert_eq!(err.code.name(), "card-not-found");
        assert_eq!(err.text, "Cannot read the current version of card `c.vcf`");
        assert_eq!(err.sources[0], "Card `c.vcf` not found in address book `a`");

        config.auth = WebdavPimAuth::None;
        let refused = [response("401 Unauthorized", "", "")];
        let params = update(None);
        let write = config.card_update(IO, &mut session, &params);
        let err = hand(&refused, write).err();
        assert!(err.text.starts_with("CardDAV server answered 401"));
        assert_eq!(
            err.sources[0],
            "Cannot read the current version of card `c.vcf`"
        );
        assert_eq!(err.sources.len(), 2);
    }

    /// The write of a card gone between the read and the write is the
    /// server's refusal, as it is for a version given.
    #[test]
    fn a_write_to_a_missing_card_stays_the_refusal() {
        let (config, mut session) = home();
        let gone = [response("404 Not Found", "", "")];
        let params = update(Some("e"));
        let write = config.card_update(IO, &mut session, &params);
        let err = hand(&gone, write).err();
        assert_eq!(err.code.name(), "backend");
        assert!(err.sources.is_empty());
    }

    #[test]
    fn an_id_naming_no_resource_is_refused_before_any_request() {
        let (config, mut session) = home();
        let session = &mut session;

        for id in CLIMBING.iter().copied() {
            let create = PimCollectionCreateParams {
                id: Some(id),
                ..CREATE
            };
            let rename = PimCollectionUpdateParams {
                id,
                name: Some("x"),
                description: None,
                color: None,
            };
            let delete = PimCollectionDeleteParams { id };
            let list = PimItemListParams {
                collection: id,
                skip: 0,
                take: None,
            };
            let add = PimItemAddParams {
                collection: id,
                contents: VCARD,
            };

            let err = hand(&[], config.addressbook_create(IO, session, &create)).err();
            assert_eq!(err.code.name(), "backend", "{id:?}");

            let books = [
                hand(&[], config.addressbook_update(IO, session, &rename)).err(),
                hand(&[], config.addressbook_delete(IO, session, &delete)).err(),
                hand(&[], config.card_list(IO, session, &list)).err(),
                hand(&[], config.card_add(IO, session, &add)).err(),
            ];
            for err in books {
                assert_eq!(err.code.name(), "addressbook-not-found", "{id:?}");
                assert_eq!(err.text, format!("Addressbook `{id}` not found"));
                assert_eq!(err.sources.len(), 1);
            }

            let get = PimItemGetParams { id, ..GET };
            let write = PimItemUpdateParams { id, ..update(None) };
            let delete = PimItemDeleteParams {
                collection: "a",
                id,
                if_match: None,
            };
            let cards = [
                hand(&[], config.card_get(IO, session, &get)).err(),
                hand(&[], config.card_update(IO, session, &write)).err(),
                hand(&[], config.card_delete(IO, session, &delete)).err(),
            ];
            for err in cards {
                assert_eq!(err.code.name(), "card-not-found", "{id:?}");
            }
        }
    }

    #[test]
    fn a_name_naming_no_collection_says_so() {
        let err = carddav_addressbook_name_check("").unwrap_err();
        assert_eq!(err.text, "Addressbook name cannot be empty");
        assert!(err.sources.is_empty());

        let err = carddav_addressbook_name_check("..").unwrap_err();
        assert_eq!(
            err.text,
            "Addressbook name `..` names no CardDAV collection"
        );
        assert_eq!(err.sources.len(), 1);
        assert!(carddav_addressbook_name_check("Work").is_ok());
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
            (403, "VCARD parse error", "card-invalid"),
            (403, "", "permission-denied"),
            (401, "", "secret"),
            (404, "", "backend"),
        ] {
            let err = refusal(status, body);
            let read = CarddavPimConfig::error_code(&err);
            assert_eq!(read.name(), code, "{status} {body}");
            assert_eq!(config.error(err).code.name(), code);
        }
    }

    #[test]
    fn a_card_a_multistatus_gives_no_data_for_is_an_error_naming_it() {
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
                "The server refused the card with status 429",
            ),
            (
                entry(None, vec![failure]),
                "permission-denied",
                "The server refused the card data",
            ),
            (
                entry(None, vec![]),
                "card-unreadable",
                "The server sent the card without its data",
            ),
        ];

        for (entry, code, text) in rows {
            let sources = Vec::from_iter(entry.failures.iter().map(ToString::to_string));
            let (id, err) = CarddavPimConfig::unreadable_error(entry);
            assert_eq!(id.as_deref(), Some("1"));
            assert_eq!((err.code.name(), err.text.as_str()), (code, text));
            assert_eq!(err.sources, sources);
        }
    }

    #[test]
    fn a_search_is_the_callers() {
        let (config, mut session) = home();
        let search = PimCardSearchParams {
            search: PimItemSearchParams {
                query: "jane",
                collection: None,
                size: None,
                page: 1,
                token: None,
            },
            sort: Default::default(),
        };
        let err = hand(&[], config.card_search(IO, &mut session, &search)).err();
        assert_eq!(err.code.name(), "unsupported");
        assert!(config.support(C::CardSearch).is_none());
    }

    #[test]
    fn a_note_reads_in_fifty_characters() {
        for (capability, support) in CarddavPimConfig::CAPABILITIES {
            if let Partial(note) | Server(note) | PimSupport::None(note) = support {
                assert!(note.chars().count() <= 50, "{capability}: {note}");
            }
        }
    }
}
