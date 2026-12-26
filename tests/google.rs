//! # Google live suite
//!
//! End-to-end CalDAV + CardDAV tests against Google.
//!
//! Google speaks CalDAV/CardDAV over HTTPS but only behind an OAuth2 Bearer
//! token (no app passwords), and it rejects collection creation
//! (`MKCALENDAR`/`MKCOL`), so these tests exercise item / card CRUD inside an
//! existing collection: the primary calendar of the CalDAV principal (whose
//! collection is named `events`) and the `default` address book of the CardDAV
//! one. Override them with `GOOGLE_CALENDAR_ID` and `GOOGLE_ADDRESSBOOK_ID`.
//!
//! There are two ways to hand a token to these tests. A token minted by hand,
//! with the `calendar` and `carddav` scopes, acts as you and dies within the
//! hour:
//!
//! ```sh
//! GOOGLE_ACCESS_TOKEN="ya29...." \
//! cargo test --features pim --test google -- --ignored
//! ```
//!
//! A Workspace service account instead signs its own assertions, so the run
//! needs no human:
//!
//! ```sh
//! GOOGLE_SERVICE_ACCOUNT_KEY_FILE=key.json \
//! GOOGLE_SERVICE_ACCOUNT_SUBJECT=google@pimalaya.org \
//! cargo test --features pim --test google -- --ignored
//! ```
//!
//! CI passes the key itself rather than a path, as
//! `GOOGLE_SERVICE_ACCOUNT_KEY`, since it comes straight out of a secret.
//!
//! The key mints one token per protocol, each asking only the scopes it needs:
//! a single scope the token endpoint does not grant fails the whole request
//! with `unauthorized_client`.
//!
//! - CardDAV acts as the subject, a user of the domain, through domain-wide
//!   delegation, which must grant the
//!   `https://www.googleapis.com/auth/contacts` and
//!   `https://www.googleapis.com/auth/carddav` scopes. The subject defaults to
//!   `google@pimalaya.org`, the Pimalaya test user.
//! - CalDAV acts as the service account itself, inside its own primary
//!   calendar, with the full `https://www.googleapis.com/auth/calendar` scope,
//!   which a service account gets for itself without any delegation. Writes
//!   so land in a calendar of its own, never in the test user's.
//!
//! CalDAV writes need the full `calendar` scope: `calendar.readonly` reads but
//! is refused PUT and DELETE, and `calendar.events`, `calendar.calendars`,
//! `calendar.calendarlist` and `calendar.acls` are each answered 403
//! `insufficientPermissions` from the principal discovery on. The Pimalaya
//! delegation grants `calendar` too, so CalDAV as a delegated user works
//! (calendula's live suite reads that way), but this suite stays on the
//! service account's own calendar.
//!
//! Google deviates from the RFCs in a few places the tests work around:
//!
//! - `.well-known/carddav` 301-redirects only for an authenticated PROPFIND (a
//!   plain GET 404s), so the CardDAV test starts there via
//!   [`common::live::google_carddav_base`]. `.well-known/caldav` does not
//!   redirect, so the CalDAV test starts at `/caldav/v2/`, which answers
//!   `current-user-principal`.
//! - A `PUT` stores the resource under a name of Google's own, so the flows
//!   carry on with the id the create answered with.
//! - The sync token is only served at Depth 0, and an empty-token initial
//!   sync is refused with a 400, so the flows sync from a Depth 0 checkpoint.
//! - CardDAV sync deltas report neither the creation nor the removal of a
//!   card made over CardDAV, and CardDAV applies a `PUT` whose `If-Match` no
//!   longer matches instead of answering 412, so the CardDAV test skips both
//!   checks. CalDAV honours both, though it ignores `If-Match` on DELETE.
//! - CardDAV rewrites the vCard `UID` to its own id, so the UID query uses
//!   the UID read back from the server.

mod common;

use std::{borrow::Cow, env, fs, process, sync::Arc, time::Duration};

use io_http::coroutine::HttpRedirectDecision;
use io_net_std::view::NetView;
use io_oauth::{
    client::{Oauth20Run, Oauth20Session},
    rfc7523::{
        assertion::{Oauth20JwtBearerClaims, Oauth20JwtBearerKey},
        auth_grant::Oauth20JwtBearerGrantRequestParams,
    },
};
use io_webdav::client::WebdavRun;
#[cfg(feature = "pim")]
use io_webdav::pim::WebdavPimAuth;
use secrecy::ExposeSecret;
use serde::Deserialize;
use url::Url;

#[cfg(feature = "pim")]
use crate::common::pim::{self, PimChecks};
use crate::common::{
    bearer_auth,
    live::{CarddavCardsChecks, Config, Live, caldav_items, carddav_cards, google_carddav_base},
};

/// The scope CalDAV needs whole: its narrowed forms are refused with a 403.
const CALDAV_SCOPES: [&str; 1] = ["https://www.googleapis.com/auth/calendar"];

/// The scopes of CardDAV, both granted by the delegation.
const CARDDAV_SCOPES: [&str; 2] = [
    "https://www.googleapis.com/auth/contacts",
    "https://www.googleapis.com/auth/carddav",
];

const DEFAULT_SUBJECT: &str = "google@pimalaya.org";

/// The catalogue minting a token: the OAuth commands ask the time module
/// too.
mod oauth {
    use io_free::app;

    app! {
        net: io_net_std;
        env: io_env_std;
        time: io_time_std;
    }
}

/// CalDAV event CRUD inside the primary calendar of the service account
/// itself, the one principal a key gets the full `calendar` scope for.
#[test]
#[ignore = "requires GOOGLE_ACCESS_TOKEN or a service account key, and --ignored"]
fn caldav() {
    let calendar_id = env::var("GOOGLE_CALENDAR_ID").unwrap_or("events".into());

    caldav_items(
        "https://apidata.googleusercontent.com/caldav/v2/",
        Some(bearer_auth(&token(None, &CALDAV_SCOPES))),
        &calendar_id,
    );
}

/// A secondary calendar is addressed by its own path, never as the home set's
/// `events`, which is the primary calendar: an event written there lands there.
/// Then a `MOVE` of it into a second calendar, whose outcome is printed.
///
/// `GOOGLE_SCRATCH_CALENDARS` names two calendars the caller created for the
/// run (Calendar API ids, comma-separated) and deletes afterwards: Google
/// refuses `MKCALENDAR`. Under a key they are the service account's own. The
/// test writes into those two only.
#[test]
#[ignore = "requires a token or key and --ignored; skips without GOOGLE_SCRATCH_CALENDARS"]
fn caldav_secondary_calendars() {
    // NOTE: the calendars come from a caller able to make them through the
    // Calendar API; a run without them, as CI's, skips rather than fails.
    let Ok(scratch) = env::var("GOOGLE_SCRATCH_CALENDARS") else {
        eprintln!("skipped: GOOGLE_SCRATCH_CALENDARS names no scratch calendars");
        return;
    };
    let scratch: Vec<&str> = scratch.split(',').collect();
    let [source, target] = scratch[..] else {
        panic!("GOOGLE_SCRATCH_CALENDARS names two calendars");
    };

    let base = Url::parse("https://apidata.googleusercontent.com/caldav/v2/").unwrap();
    let auth = bearer_auth(&token(None, &CALDAV_SCOPES));
    let mut client = Live::new(base, Some(auth));
    client
        .app
        .webdav_current_user_principal(&mut client.session)
        .expect("principal");
    client
        .app
        .caldav_calendar_home_set(&mut client.session)
        .expect("home set");

    let calendars = client
        .app
        .caldav_calendar_list(&mut client.session)
        .expect("list calendars");
    let find = |id: &str| {
        calendars
            .iter()
            .find(|calendar| calendar.id.replace("%40", "@").contains(id))
            .unwrap_or_else(|| panic!("scratch calendar {id} not listed"))
            .clone()
    };
    let (source, target) = (find(source), find(target));
    eprintln!("source id {} components {:?}", source.id, source.components);
    eprintln!("target id {} components {:?}", target.id, target.components);
    assert!(
        source.id.starts_with('/'),
        "a secondary calendar is named by its path"
    );
    assert_ne!(source.id, target.id);

    let uid = format!("io-webdav-{}", process::id());
    let ics = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//io-webdav//tests//EN\r\n\
         BEGIN:VEVENT\r\nUID:{uid}\r\nDTSTAMP:20261029T080000Z\r\n\
         DTSTART:20261030T090000Z\r\nDTEND:20261030T100000Z\r\n\
         SUMMARY:io-webdav secondary\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
    );
    let created = client
        .app
        .caldav_item_create(
            &mut client.session,
            &source.id,
            &format!("{uid}.ics"),
            ics.into_bytes(),
        )
        .expect("create event in the secondary calendar");
    let read = client
        .app
        .caldav_item_read(&mut client.session, &source.id, &created.id);
    assert!(
        read.is_ok(),
        "event not found where it was written: {read:?}"
    );

    let moved = client.app.caldav_item_move(
        &mut client.session,
        &source.id,
        &created.id,
        &target.id,
        None,
    );
    eprintln!("move: {moved:?}");
    if moved.is_ok() {
        eprintln!(
            "after move, target read: {:?}",
            client
                .app
                .caldav_item_read(&mut client.session, &target.id, &created.id)
                .map(|_| ())
        );
        eprintln!(
            "after move, source read: {:?}",
            client
                .app
                .caldav_item_read(&mut client.session, &source.id, &created.id)
                .map(|_| ())
        );
    }

    for calendar in [&source, &target] {
        let _ = client
            .app
            .caldav_item_delete(&mut client.session, &calendar.id, &created.id, None);
    }
}

/// CardDAV card CRUD inside the subject's `default` address book, discovered
/// via the authenticated `.well-known/carddav` redirect.
#[test]
#[ignore = "requires GOOGLE_ACCESS_TOKEN or a service account key, and --ignored"]
fn carddav() {
    let token = token(Some(&subject()), &CARDDAV_SCOPES);
    let addressbook_id = env::var("GOOGLE_ADDRESSBOOK_ID").unwrap_or("default".into());

    let base = google_carddav_base(&token);
    // NOTE: Google answers sync-collection but reports neither the creation
    // nor the removal of a card made over CardDAV, and applies a stale
    // If-Match update instead of refusing it with 412.
    carddav_cards(
        base.as_str(),
        Some(bearer_auth(&token)),
        &addressbook_id,
        CarddavCardsChecks {
            sync: false,
            if_match: false,
        },
    );
}

/// The CardDAV binding of io-pim, inside the same address book.
///
/// Google gives a card a `UID` of its own, so a second one is no duplicate,
/// and it applies a stale `If-Match`.
#[cfg(feature = "pim")]
#[test]
#[ignore = "requires GOOGLE_ACCESS_TOKEN or a service account key, and --ignored"]
fn pim_carddav() {
    let token = token(Some(&subject()), &CARDDAV_SCOPES);
    let addressbook_id = env::var("GOOGLE_ADDRESSBOOK_ID").unwrap_or("default".into());
    let base = google_carddav_base(&token);
    let checks = PimChecks {
        duplicate: false,
        if_match: false,
        missing: false,
        todo: false,
    };
    pim::carddav(
        base.as_str(),
        WebdavPimAuth::Bearer,
        &token,
        Some(&addressbook_id),
        checks,
    );
}

/// The CalDAV binding of io-pim, inside the primary calendar of the service
/// account itself: events alone, Google keeping no to-do over CalDAV.
///
/// What it answers a `UID` added twice is not asserted.
#[cfg(feature = "pim")]
#[test]
#[ignore = "requires GOOGLE_ACCESS_TOKEN or a service account key, and --ignored"]
fn pim_caldav() {
    let calendar_id = env::var("GOOGLE_CALENDAR_ID").unwrap_or("events".into());
    let checks = PimChecks {
        duplicate: false,
        if_match: true,
        missing: false,
        todo: false,
    };
    pim::caldav::caldav(
        "https://apidata.googleusercontent.com/caldav/v2/",
        WebdavPimAuth::Bearer,
        &token(None, &CALDAV_SCOPES),
        Some(&calendar_id),
        checks,
    );
}

/// The session itself discovers the CardDAV home set from
/// `.well-known/carddav`: Google answers the authenticated PROPFIND with a
/// 301 on its own origin, which the session follows with the credential,
/// then goes on at the principal on its base URL.
#[test]
#[ignore = "requires GOOGLE_ACCESS_TOKEN or a service account key, and --ignored"]
fn carddav_discovery_follows_the_well_known_redirect() {
    let token = token(Some(&subject()), &CARDDAV_SCOPES);
    let base = Url::parse("https://www.googleapis.com/.well-known/carddav").unwrap();
    let mut client = Live::new(base, Some(bearer_auth(&token)));
    client.session.redirect_decide = |params| {
        if params.same_origin {
            HttpRedirectDecision::FollowWithAuth
        } else {
            params.proposed
        }
    };

    let home = client
        .app
        .carddav_addressbook_home_set(&mut client.session)
        .expect("discovery through the well-known redirect");

    assert_eq!(home.host_str(), Some("www.googleapis.com"));
    let principal = client.session.principal_url.as_ref().unwrap();
    assert_eq!(principal.host_str(), Some("www.googleapis.com"));
}

/// The delegated user whose contacts the CardDAV test borrows.
fn subject() -> String {
    env::var("GOOGLE_SERVICE_ACCOUNT_SUBJECT").unwrap_or_else(|_| String::from(DEFAULT_SUBJECT))
}

/// Returns an access token for the run.
///
/// `GOOGLE_ACCESS_TOKEN` short-circuits everything. Otherwise a service account
/// key, held inline in `GOOGLE_SERVICE_ACCOUNT_KEY` or at the path
/// `GOOGLE_SERVICE_ACCOUNT_KEY_FILE`, is traded for a fresh token of `scopes`
/// acting as `subject`, or as the service account itself without one.
fn token(subject: Option<&str>, scopes: &[&str]) -> String {
    if let Ok(token) = env::var("GOOGLE_ACCESS_TOKEN") {
        return token;
    }

    if let Some(key) = env::var("GOOGLE_SERVICE_ACCOUNT_KEY")
        .ok()
        .filter(|key| !key.is_empty())
    {
        return mint_token(&key, subject, scopes);
    }

    if let Ok(path) = env::var("GOOGLE_SERVICE_ACCOUNT_KEY_FILE") {
        let key = fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("cannot read the service account key at {path}: {err}"));

        return mint_token(&key, subject, scopes);
    }

    panic!(
        "set GOOGLE_ACCESS_TOKEN, or GOOGLE_SERVICE_ACCOUNT_KEY / \
         GOOGLE_SERVICE_ACCOUNT_KEY_FILE to mint one"
    );
}

/// The subset of a service account key file the JWT bearer grant needs.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
struct ServiceAccountKey {
    client_email: String,
    private_key: String,
    #[serde(default = "default_token_uri")]
    token_uri: String,
}

fn default_token_uri() -> String {
    String::from("https://oauth2.googleapis.com/token")
}

/// Signs a JWT bearer assertion with the service account key, on behalf of the
/// subject if any, and trades it for an access token (RFC 7523 section 2.1).
///
/// The scopes ride in the claims, which is Google's deviation from the RFC, and
/// io-oauth models it: the token endpoint reads them from there rather than
/// from the request body.
fn mint_token(key: &str, subject: Option<&str>, scopes: &[&str]) -> String {
    let key: ServiceAccountKey =
        serde_json::from_str(key).expect("the service account key is valid JSON");

    let signer = Oauth20JwtBearerKey::from_pkcs8_pem(&key.private_key)
        .expect("the service account key holds a PKCS#8 private key");

    let token_uri: Url = key.token_uri.parse().expect("the token URI is a valid URL");

    let config = Config(Arc::new(NetView::default()));
    let mut app = oauth::App::new(&config);
    let mut session = Oauth20Session::new(token_uri, key.client_email.as_str());

    let claims = Oauth20JwtBearerClaims {
        iss: key.client_email.as_str().into(),
        sub: subject.map(Cow::from),
        scope: scopes.iter().copied().map(Cow::from).collect(),
        ..Default::default()
    };

    let assertion = session
        .jwt_bearer_assertion_sign(&signer, claims, None, Duration::from_secs(600))
        .expect("sign the assertion");

    let params = Oauth20JwtBearerGrantRequestParams {
        assertion,
        scope: Default::default(),
    };

    let response = app
        .oauth20_jwt_bearer_grant_request(&mut session, params)
        .expect("trade the assertion for an access token");

    match response {
        Ok(granted) => granted.access_token.expose_secret().to_owned(),
        Err(err) => panic!("the token endpoint refused the assertion: {err:?}"),
    }
}
