//! Creates droplets at DigitalOcean and follows them until their server can report.
//!
//! One press may make one droplet. The request is recorded and marked as sent before it goes out,
//! the droplet carries the record's ID as its tag, and only a person can start a second request:
//! that one looks for the tag first.
//!
//! The droplet connects itself with user data that runs the normal install command. Anything on the
//! droplet can read user data at the metadata address for as long as the droplet lives, so it holds
//! only the connect address, which works once and for one hour, and public keys.

use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr};

use laravel::db;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::stream::TryStreamExt;
use laravel::time::{Span, Timestamp};
use laravel::validation::invalid;
use serde_json::json;

use super::{connect, server_pairs};
use crate::jobs::CreateDroplet;
use crate::models::{
    ActorType, AuditLog, ConnectToken, DigitaloceanAccount, Droplet, DropletProblem, DropletState, Project, Provider,
    Server, ServerPolicy, ServerRole, ServerStatus, SshKey, User, WebServer,
};
use crate::services::digitalocean::{
    ApiError, Catalog, DigitalOcean, RegionOption, RemoteDroplet, Request, Search, SizeOption,
};
use crate::services::ssh_keys;

/// How long Sokmo keeps looking after an answer got lost. The tag is put on after the droplet exists.
const SEARCH_MINUTES: i64 = 2;
/// How long it keeps looking while DigitalOcean itself does not answer.
const SEARCH_OUTAGE_MINUTES: i64 = 10;
/// A droplet normally reports within a few minutes. After this the page offers other ways.
pub const STALLED_MINUTES: i64 = 12;
/// Longer than the calls one step makes together.
const CLAIM_MINUTES: i64 = 3;

/// The account's regions, sizes and images, at most five minutes old.
pub async fn catalog(account: &DigitaloceanAccount) -> laravel::Result<Result<Catalog, ApiError>> {
    let key = format!(
        "digitalocean:{}:{}",
        account.id,
        account.token_changed_at.as_millisecond()
    );
    if let Some(catalog) = laravel::cache::get::<Catalog>(&key).await? {
        return Ok(Ok(catalog));
    }
    let catalog = DigitalOcean::new(&account.token).catalog().await;
    if let Ok(catalog) = &catalog {
        laravel::cache::put(&key, catalog, 5.minutes()).await?;
    }
    Ok(catalog)
}

pub struct NewDroplet {
    pub attempt: Uuid,
    pub name: String,
    pub region: String,
    pub size: String,
    pub image: String,
    /// The price the person saw and agreed to.
    pub price_monthly: String,
    pub role: ServerRole,
    pub web_server: WebServer,
    pub postgres_version: i16,
    pub project_id: Option<Uuid>,
    /// A failed droplet's server that this one takes the place of.
    pub replaces: Option<Uuid>,
}

/// Records the server and its droplet, and queues the request. The same attempt returns the same server.
pub async fn create(user: &User, input: NewDroplet) -> laravel::Result<Server> {
    if let Some(server) = server_of_attempt(user, input.attempt).await? {
        return Ok(server);
    }
    let place = Box::pin(Place::check(user, &input.region, &input.image)).await?;
    let size = place.size("size", &input.size, &input.price_monthly)?;

    db::transaction(async |_| Box::pin(save(user, &input, &place, size)).await).await
}

/// Where a droplet can stand, as DigitalOcean offers it now.
pub(super) struct Place {
    pub account: DigitaloceanAccount,
    pub region: RegionOption,
    image: String,
    sizes: Vec<SizeOption>,
}

impl Place {
    pub async fn check(user: &User, region: &str, image: &str) -> laravel::Result<Self> {
        if connect::origin().is_err() {
            invalid!(panel => "Give this panel an HTTPS address first.");
        }
        let Some(account) = DigitaloceanAccount::for_team(user.current_team_id).await? else {
            invalid!(region => "Connect a DigitalOcean account first.");
        };
        let catalog = match Box::pin(catalog(&account)).await? {
            Ok(catalog) => catalog,
            Err(error) => invalid!(region => could_not_load(&error)),
        };
        let Some(region) = catalog.regions.into_iter().find(|offered| offered.slug == region) else {
            invalid!(region => "This region is not available right now. Pick another one.");
        };
        if !catalog.images.iter().any(|offered| offered.slug == image) {
            invalid!(image => "Pick an Ubuntu version from the list.");
        }
        Ok(Self {
            account,
            region,
            image: image.to_owned(),
            sizes: catalog.sizes,
        })
    }

    /// The size, at the price that the person saw. `field` is where a problem with it belongs.
    pub fn size(&self, field: &str, slug: &str, price: &str) -> laravel::Result<&SizeOption> {
        let Some(size) = self
            .sizes
            .iter()
            .find(|size| size.slug == slug && size.regions.contains(&self.region.slug))
        else {
            invalid!(field.to_owned() => "This size is not available in this region. Pick another one.");
        };
        let now = &size.price_monthly;
        if now != price {
            invalid!(field.to_owned() => format!("The price changed to ${now} a month. Check it and press the button again."));
        }
        Ok(size)
    }
}

/// One server of an order, checked.
pub(super) struct Wanted<'a> {
    pub attempt: Uuid,
    pub name: String,
    pub role: ServerRole,
    pub web_server: WebServer,
    pub postgres_version: i16,
    pub size: &'a SizeOption,
    /// The private network to ask for.
    pub network: Option<String>,
}

async fn save(user: &User, input: &NewDroplet, place: &Place, size: &SizeOption) -> laravel::Result<Server> {
    // A second press waits here until the first one is saved.
    connect::lock_user(user).await?;
    if let Some(server) = server_of_attempt(user, input.attempt).await? {
        return Ok(server);
    }
    let failed = match input.replaces {
        Some(id) => Box::pin(failed(user, id)).await?,
        None => None,
    };
    let other_half = match &failed {
        Some((server, _)) => Box::pin(server_pairs::other_half(server, input.role, &place.region, size)).await?,
        None => None,
    };
    let project = match (&other_half, &failed) {
        (Some(_), Some((server, _))) => Project::find_or_fail(server.project_id).await?,
        _ => Project::resolve(user.current_team_id, input.project_id).await?,
    };
    let network = other_half
        .as_ref()
        .and(failed.as_ref())
        .and_then(|(_, droplet)| droplet.network_id.clone());
    let wanted = Wanted {
        attempt: input.attempt,
        name: input.name.clone(),
        role: input.role,
        web_server: input.web_server,
        postgres_version: input.postgres_version,
        size,
        network,
    };
    let server = Box::pin(record_order(user, &project, place, &wanted)).await?;
    if let Some(pair) = other_half {
        server_pairs::take_place(pair, &server).await?;
    }
    if let Some((old, _)) = failed {
        AuditLog::on_server(user, &old, "server.delete", "succeeded", None).await?;
        old.delete().await?;
    }
    Ok(server)
}

/// Saves a server with its droplet, and queues the request for it. The caller has the transaction.
pub(super) async fn record_order(
    user: &User,
    project: &Project,
    place: &Place,
    wanted: &Wanted<'_>,
) -> laravel::Result<Server> {
    let Wanted { role, size, .. } = *wanted;
    let region = &place.region;
    let keys = ssh_keys::generate("sokmo@bootstrap")?;
    let server = create!(Server {
        team_id: user.current_team_id,
        project_id: project.id,
        role,
        web_server: wanted.web_server.on(role),
        name: &wanted.name,
        provider: Provider::Digitalocean,
        ip_address: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        // Also keeps it out of the unused drafts, which are reused and expire.
        size_label: size.label(),
        region: Some(&region.slug),
        postgres_version: wanted.postgres_version,
        ssh_private_key: keys.private_key,
        ssh_public_key: keys.public_key,
    })
    .await?;
    let droplet = create!(Droplet {
        team_id: server.team_id,
        server_id: server.id,
        user_id: Some(user.id),
        attempt: wanted.attempt,
        region: &region.slug,
        region_name: &region.name,
        size: &size.slug,
        image: &place.image,
        price_monthly: &size.price_monthly,
        network_id: wanted.network.clone(),
    })
    .await?;
    AuditLog::user(
        user,
        "server.droplet.create",
        &server.name,
        "queued",
        Some(json!({
            "server": server.public_id,
            "region": region.slug,
            "size": size.slug,
            "price_monthly": size.price_monthly,
        })),
    )
    .await?;
    CreateDroplet { droplet_id: droplet.id }.dispatch().await?;
    Ok(server)
}

pub(super) async fn server_of_attempt(user: &User, attempt: Uuid) -> laravel::Result<Option<Server>> {
    let droplet = Droplet::query()
        .filter(Droplet::team_id.eq(user.current_team_id) & Droplet::attempt.eq(attempt))
        .first()
        .await?;
    match droplet {
        Some(droplet) => Server::find(droplet.server_id).await,
        None => Ok(None),
    }
}

/// An entry that may go. Only one that surely has no droplet: nothing anyone pays for may leave the panel
/// here.
async fn failed(user: &User, server: Uuid) -> laravel::Result<Option<(Server, Droplet)>> {
    let Some(server) = Server::query()
        .filter(Server::public_id.eq(server) & Server::team_id.eq(user.current_team_id))
        .lock_for_update()
        .first()
        .await?
    else {
        return Ok(None);
    };
    let droplet = Droplet::for_server(server.id).await?.filter(|droplet| {
        server.known_status() == ServerStatus::Waiting
            && droplet.state == DropletState::Failed
            && !droplet.may_still_run()
    });
    Ok(droplet.map(|droplet| (server, droplet)))
}

/// What a person says about a droplet that only looks like their server.
pub struct Said {
    /// The number of the droplet that the page showed.
    pub droplet: Option<i64>,
    /// It is another server's, so this one gets a droplet of its own.
    pub another: bool,
}

/// Tries a failed droplet again. The job looks for one from the last request first, and takes the one that a
/// person saw on the page. `said` is their word about that one, when Sokmo asked for it.
pub async fn retry(user: &User, server: &Server, said: Option<Said>) -> laravel::Result<()> {
    if connect::origin().is_err() {
        invalid!(droplet => "Set APP_URL to the panel’s HTTPS domain first.");
    }
    db::transaction(async |_| {
        let current = Server::query()
            .filter(Server::id.eq(server.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        let mut droplet = Droplet::for_server(current.id).await?.or_abort(404)?;
        // A second press finds it in progress already.
        if droplet.state != DropletState::Failed || current.known_status() != ServerStatus::Waiting {
            return Ok(());
        }
        let another = match (said, droplet.similar()) {
            (None, None) => false,
            (None, Some(_)) => {
                invalid!(droplet => "Reload the page and say whether the droplet that Sokmo found is this server.")
            }
            (Some(said), Some(found)) if said.droplet == Some(found) => said.another,
            // An answer about another droplet can order one that nobody wants.
            (Some(_), _) => {
                invalid!(droplet => "This changed after you opened the page, so Sokmo did nothing. Look at the page again.")
            }
        };
        // The token can be of another account by now, and only a look says so.
        let same_token = match DigitaloceanAccount::for_team(droplet.team_id).await? {
            Some(account) => !asked_with_another_token(&account, &droplet),
            None => false,
        };
        update!(droplet {
            state: if another && same_token {
                DropletState::Queued
            } else {
                DropletState::Checking
            },
            problem: None::<DropletProblem>,
            detail: None::<String>,
            droplet_id: droplet.droplet_id.filter(|_| !another),
            user_id: Some(user.id),
            claimed_until: None::<Timestamp>,
        })
        .await?;
        AuditLog::user(
            user,
            "server.droplet.create",
            &current.name,
            "queued",
            Some(json!({ "server": current.public_id, "again": true })),
        )
        .await?;
        CreateDroplet { droplet_id: droplet.id }.dispatch().await?;
        Ok(())
    })
    .await
}

/// Picks up droplets whose job is gone, because a queue worker or the panel stopped.
pub async fn follow_up() -> laravel::Result<()> {
    let mut droplets = Droplet::query()
        .filter(Droplet::server_id.is_in(Server::known_ids()))
        .filter(Droplet::state.is_in(DropletState::LIVE))
        .filter(Droplet::created_at.lt(laravel::now().minus(30.seconds()).timestamp()))
        .lazy_by_id(100);
    while let Some(droplet) = droplets.try_next().await? {
        if let Err(error) = Box::pin(advance(droplet.id)).await {
            tracing::error!(droplet = droplet.id, %error, "could not follow a droplet");
        }
    }
    Ok(())
}

/// Takes the next step for one droplet and returns when to take the one after, or `None` when there
/// is nothing left to do here.
pub async fn advance(id: u64) -> laravel::Result<Option<Span>> {
    let Some(droplet) = claim(id).await? else {
        return Ok(None);
    };
    let next = match DigitaloceanAccount::for_team(droplet.team_id).await? {
        None => fail(id, DropletProblem::NoAccount, None, droplet.may_still_run()).await?,
        Some(account) => match droplet.state {
            // A person wanted another one at the account of that time, and this one can belong to somebody else.
            DropletState::Queued if asked_with_another_token(&account, &droplet) => {
                fail(id, DropletProblem::TokenChanged, None, true).await?
            }
            DropletState::Queued => Box::pin(ask(&account, id)).await?,
            DropletState::Checking => Box::pin(check(&account, &droplet)).await?,
            DropletState::Asking => Box::pin(search(&account, &droplet)).await?,
            DropletState::Created => Box::pin(watch(&account, &droplet)).await?,
            DropletState::Active | DropletState::Failed => None,
        },
    };
    Droplet::query()
        .filter(Droplet::id.eq(id))
        .update()
        .claimed_until(None::<Timestamp>)
        .await?;
    Ok(next)
}

/// The job and the schedule may both come for a droplet: one works, the other leaves.
async fn claim(id: u64) -> laravel::Result<Option<Droplet>> {
    db::transaction(async |_| {
        let Some(mut droplet) = Droplet::query()
            .filter(Droplet::id.eq(id) & Droplet::state.is_in(DropletState::LIVE))
            .filter(Droplet::server_id.is_in(Server::known_ids()))
            .lock_for_update()
            .first()
            .await?
        else {
            return Ok(None);
        };
        let now = laravel::now().timestamp();
        if droplet.claimed_until.is_some_and(|until| until > now) {
            return Ok(None);
        }
        update!(droplet {
            claimed_until: Some(now.plus(CLAIM_MINUTES.minutes()))
        })
        .await?;
        Ok(Some(droplet))
    })
    .await
}

/// Sends the one request. It is marked as sent first: if the panel stops in between, Sokmo looks for
/// the droplet instead of asking twice.
async fn ask(account: &DigitaloceanAccount, id: u64) -> laravel::Result<Option<Span>> {
    let prepared = db::transaction(async |_| {
        let droplet = Droplet::find_or_fail(id).await?;
        let user = match droplet.user_id {
            Some(id) => User::find(id).await?,
            None => None,
        };
        let (Some(user), Ok(_)) = (user, connect::origin()) else {
            return Ok(None);
        };
        connect::lock_user(&user).await?;
        let server = Server::query()
            .filter(Server::id.eq(droplet.server_id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        if server.known_status() != ServerStatus::Waiting || !user.can(ServerPolicy::provision, &server).await? {
            return Ok(None);
        }
        if let Some(token) = ConnectToken::for_server(server.id).await? {
            token.delete().await?;
        }
        let command = connect::issue(&user, &server, false, false).await?;
        let keys = root_keys(&user, &server).await?;
        let mut droplet = Droplet::query()
            .filter(Droplet::id.eq(id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        update!(droplet {
            state: DropletState::Asking,
            maybe_created: true,
            sent_at: Some(laravel::now().timestamp()),
        })
        .await?;
        Ok(Some((droplet, server.name, user_data(&command.url, &keys))))
    })
    .await?;
    let Some((droplet, name, user_data)) = prepared else {
        return fail(id, DropletProblem::Panel, None, false).await;
    };

    let tag = droplet.tag();
    match DigitalOcean::new(&account.token)
        .create(&request(&droplet, &name, &tag, &user_data))
        .await
    {
        Ok(remote) => found(&droplet, &remote).await,
        Err(ApiError::Unclear) => Ok(Some(5.seconds())),
        Err(error) => refused(id, error, false).await,
    }
}

fn request<'a>(droplet: &'a Droplet, name: &'a str, tag: &'a str, user_data: &'a str) -> Request<'a> {
    Request {
        name,
        region: &droplet.region,
        size: &droplet.size,
        image: &droplet.image,
        tag,
        user_data,
        network: droplet.network_id.as_deref(),
    }
}

async fn find(account: &DigitaloceanAccount, droplet: &Droplet) -> laravel::Result<Result<Search, ApiError>> {
    let name = Server::find_or_fail(droplet.server_id).await?.name;
    let tag = droplet.tag();
    Ok(DigitalOcean::new(&account.token)
        .find(&request(droplet, &name, &tag, ""), droplet.sent_at)
        .await)
}

/// The answer got lost: looks for the droplet, and never asks for another.
async fn search(account: &DigitaloceanAccount, droplet: &Droplet) -> laravel::Result<Option<Span>> {
    let waited = droplet
        .sent_at
        .map_or(0, |sent| sent.diff_in_minutes(&laravel::now().timestamp()));
    match find(account, droplet).await? {
        Ok(Search::Ours(remote)) => found(droplet, &remote).await,
        Ok(_) if waited < SEARCH_MINUTES => Ok(Some(5.seconds())),
        Ok(Search::Alike(remote)) => alike(droplet, &remote).await,
        Err(ApiError::Unclear | ApiError::Busy) if waited < SEARCH_OUTAGE_MINUTES => Ok(Some(15.seconds())),
        Err(error @ (ApiError::Token | ApiError::Scopes)) => refused(droplet.id, error, true).await,
        Ok(Search::Nothing) | Err(_) => fail(droplet.id, DropletProblem::Unanswered, None, true).await,
    }
}

/// Trying again: takes the droplet an earlier request made, and only asks when there is none.
async fn check(account: &DigitaloceanAccount, droplet: &Droplet) -> laravel::Result<Option<Span>> {
    if let Some(id) = droplet.droplet_id {
        return match DigitalOcean::new(&account.token).get(id).await {
            Ok(remote) => found(droplet, &remote).await,
            Err(ApiError::NotFound) => missing(account, droplet).await,
            Err(error) => refused(droplet.id, error, true).await,
        };
    }
    match find(account, droplet).await? {
        Ok(Search::Ours(remote)) => found(droplet, &remote).await,
        Ok(_) if droplet.maybe_created && asked_with_another_token(account, droplet) => {
            fail(droplet.id, DropletProblem::TokenChanged, None, true).await
        }
        Ok(Search::Alike(remote)) if droplet.maybe_created => alike(droplet, &remote).await,
        Ok(_) => Box::pin(ask(account, droplet.id)).await,
        Err(error) => refused(droplet.id, error, droplet.maybe_created).await,
    }
}

/// Stops, and shows a person the droplet that may be this one. Nothing new is asked for, and nothing is
/// taken over.
async fn alike(droplet: &Droplet, remote: &RemoteDroplet) -> laravel::Result<Option<Span>> {
    // Together: a number without the problem would mean that DigitalOcean named it.
    db::transaction(async |_| {
        Droplet::query()
            .filter(Droplet::id.eq(droplet.id))
            .update()
            .droplet_id(Some(remote.id))
            .await?;
        fail(droplet.id, DropletProblem::Similar, Some(remote.described()), true).await
    })
    .await
}

/// Waits for the new droplet's address.
async fn watch(account: &DigitaloceanAccount, droplet: &Droplet) -> laravel::Result<Option<Span>> {
    let Some(id) = droplet.droplet_id else {
        return fail(droplet.id, DropletProblem::Unanswered, None, true).await;
    };
    match DigitalOcean::new(&account.token).get(id).await {
        Ok(remote) => found(droplet, &remote).await,
        Err(ApiError::NotFound) => missing(account, droplet).await,
        // It is there, and only a person can give Sokmo a token that may look at it.
        Err(error @ (ApiError::Token | ApiError::Scopes)) if asked_long_ago(droplet) => {
            refused(droplet.id, error, true).await
        }
        // The droplet exists, so nothing else ends the wait. The page says when it takes too long.
        Err(_) => Ok(Some(15.seconds())),
    }
}

fn asked_long_ago(droplet: &Droplet) -> bool {
    let day = laravel::now().minus(24.hours()).timestamp();
    droplet.sent_at.is_some_and(|sent| sent < day)
}

/// A new token can belong to another account, where the first droplet does not show.
fn asked_with_another_token(account: &DigitaloceanAccount, droplet: &Droplet) -> bool {
    droplet.sent_at.is_some_and(|sent| sent < account.token_changed_at)
}

/// DigitalOcean does not know a droplet it named before.
async fn missing(account: &DigitaloceanAccount, droplet: &Droplet) -> laravel::Result<Option<Span>> {
    if asked_with_another_token(account, droplet) {
        return fail(droplet.id, DropletProblem::TokenChanged, None, true).await;
    }
    fail(droplet.id, DropletProblem::Gone, None, false).await
}

async fn found(droplet: &Droplet, remote: &RemoteDroplet) -> laravel::Result<Option<Span>> {
    // A person can have named it before DigitalOcean did.
    let first = droplet.droplet_id.is_none() || droplet.made_at.is_none();
    let address = remote.address();
    db::transaction(async |_| {
        let mut droplet = Droplet::query()
            .filter(Droplet::id.eq(droplet.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        update!(droplet {
            state: if address.is_some() {
                DropletState::Active
            } else {
                DropletState::Created
            },
            maybe_created: false,
            droplet_id: Some(remote.id),
            joined_network_id: remote.vpc_uuid.clone().or(droplet.joined_network_id.clone()),
            made_at: droplet.made_at.or_else(|| Some(laravel::now().timestamp())),
            ip_address: address.map(IpAddr::V4),
            active_at: address.map(|_| laravel::now().timestamp()),
        })
        .await?;
        if first {
            record(&droplet, "succeeded", json!({ "droplet": remote.id })).await?;
        }
        Ok(())
    })
    .await?;
    Ok(address.is_none().then(|| 5.seconds()))
}

async fn refused(id: u64, error: ApiError, maybe_created: bool) -> laravel::Result<Option<Span>> {
    let problem = error.problem();
    let detail = match error {
        ApiError::Refused(_, detail) => detail,
        _ => None,
    };
    fail(id, problem, detail, maybe_created).await
}

async fn fail(
    id: u64,
    problem: DropletProblem,
    detail: Option<String>,
    maybe_created: bool,
) -> laravel::Result<Option<Span>> {
    db::transaction(async |_| {
        let mut droplet = Droplet::query()
            .filter(Droplet::id.eq(id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        // Without a droplet nothing may use the connect address.
        if !maybe_created && let Some(token) = ConnectToken::for_server(droplet.server_id).await? {
            token.delete().await?;
        }
        update!(droplet {
            state: DropletState::Failed,
            problem: Some(problem),
            detail,
            maybe_created,
            droplet_id: droplet.droplet_id.filter(|_| maybe_created),
        })
        .await?;
        record(&droplet, "failed", json!({ "problem": problem })).await
    })
    .await?;
    Ok(None)
}

async fn record(droplet: &Droplet, result: &str, mut meta: serde_json::Value) -> laravel::Result<()> {
    let server = Server::find_or_fail(droplet.server_id).await?;
    meta["server"] = json!(server.public_id);
    create!(AuditLog {
        team_id: droplet.team_id,
        actor_type: ActorType::Sokmo,
        actor_name: "Sokmo",
        action: "server.droplet.create",
        target: &server.name,
        result,
        meta: Some(meta),
    })
    .await?;
    Ok(())
}

/// Why the form can't offer anything, with what to do.
pub fn could_not_load(error: &ApiError) -> &'static str {
    match error {
        ApiError::Token => {
            "DigitalOcean did not accept the token. It may be deleted or expired. Replace it with a new one."
        }
        ApiError::Scopes => {
            "The token may not read regions, sizes and images. Replace it with one that has every scope in the list."
        }
        ApiError::Busy => "DigitalOcean asked Sokmo to slow down. Wait a few minutes, then load this page again.",
        _ => "DigitalOcean did not answer. Wait a moment, then load this page again.",
    }
}

/// An owner's own keys go on root with the droplet, so setup can start without asking for one later.
/// The same rule as adding a key from the server page: owners only, and only their own.
async fn root_keys(user: &User, server: &Server) -> laravel::Result<Vec<String>> {
    if !user.can(ServerPolicy::add_root_key, server).await? {
        return Ok(Vec::new());
    }
    let keys = SshKey::query()
        .filter(SshKey::user_id.eq(user.id))
        .order_by(SshKey::id)
        .limit(20)
        .pluck(SshKey::public_key)
        .await?;
    Ok(keys.iter().filter_map(|line| plain_key(line)).collect())
}

/// The algorithm and the key without its comment, or nothing when either could mean more to a shell.
fn plain_key(line: &str) -> Option<String> {
    let mut parts = line.split_ascii_whitespace();
    let (algorithm, key) = (parts.next()?, parts.next()?);
    let safe = |text: &str, also: &[u8]| text.bytes().all(|b| b.is_ascii_alphanumeric() || also.contains(&b));
    (safe(algorithm, b"-") && safe(key, b"+/=")).then(|| format!("{algorithm} {key}"))
}

/// Runs the install command on first boot. It downloads to a file first, because a pipe would hide a
/// failed download, and tries again while the network or the panel is not ready.
fn user_data(url: &str, keys: &[String]) -> String {
    let mut script = String::from(
        "#!/bin/sh\n\
         # Connects this droplet to Sokmo. The address below works once, and for one hour.\n\
         umask 077\n\
         # A root password that must be changed first would also stop key logins.\n\
         chage -d \"$(date +%F)\" root || :\n",
    );
    if !keys.is_empty() {
        script.push_str("mkdir -p /root/.ssh\ncat >> /root/.ssh/authorized_keys <<'KEYS'\n\n");
        for key in keys {
            let _ = writeln!(script, "{key}");
        }
        script.push_str("KEYS\n");
    }
    let _ = write!(
        script,
        "script=$(mktemp)\n\
         tries=0\n\
         while [ \"$tries\" -lt 30 ]; do\n\
         \x20   tries=$((tries + 1))\n\
         \x20   if curl -fsSL --proto '=https' --max-time 30 -o \"$script\" '{url}' && bash \"$script\"; then\n\
         \x20       break\n\
         \x20   fi\n\
         \x20   sleep 20\n\
         done\n\
         rm -f \"$script\"\n",
    );
    script
}

/// What a report's address says about a server that Sokmo created a droplet for.
#[derive(Debug, PartialEq, Eq)]
pub enum Reporter {
    Expected,
    /// DigitalOcean has not told Sokmo the address yet: the droplet reports again soon.
    TooEarly,
    /// The report names another address than the droplet's.
    Stranger,
}

/// DigitalOcean's own answer says which address the droplet has. A report counts only when it names
/// that one, so the host key Sokmo pins from it belongs to this droplet.
pub async fn reporter(server: &Server, reported: Option<Ipv4Addr>) -> laravel::Result<Reporter> {
    let Some(droplet) = Droplet::for_server(server.id).await? else {
        return Ok(Reporter::Expected);
    };
    Ok(match (droplet.ip_address, reported) {
        (None, _) => Reporter::TooEarly,
        (Some(address), Some(reported)) if address == IpAddr::V4(reported) => Reporter::Expected,
        (Some(_), _) => Reporter::Stranger,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_data_is_a_valid_script_that_holds_only_the_address_and_plain_keys() {
        let key = plain_key("ssh-ed25519 AAAAC3Nza+/= ada@laptop").unwrap();
        assert_eq!(key, "ssh-ed25519 AAAAC3Nza+/=");
        assert_eq!(plain_key("ssh-ed25519 $(reboot)"), None);
        assert_eq!(plain_key("ssh-ed25519"), None);

        for keys in [vec![], vec![key]] {
            let script = user_data("https://panel.test/connect/abc", &keys);
            assert!(script.starts_with("#!/bin/sh\n"));
            assert!(script.contains("-o \"$script\" 'https://panel.test/connect/abc' && bash \"$script\""));
            assert_eq!(script.contains("authorized_keys"), !keys.is_empty());
            let checked = std::process::Command::new("sh")
                .args(["-n", "-c", &script])
                .status()
                .unwrap();
            assert!(checked.success(), "{script}");
        }
    }
}
