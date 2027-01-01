//! "Stay signed in for 30 days". The framework's own remember cookie is one plain token per user,
//! shared by every device and never rotated, so the panel keeps one hashed token per device instead.
//!
//! The browser holds `<device id>.<secret>`. Once its session is gone, the cookie starts a new one
//! and the secret is replaced. A secret that was already replaced means two holders of one cookie,
//! so the device is forgotten. The 30 days count from the sign-in: using the device never adds time.

use laravel::auth::{Auth, Authenticatable};
use laravel::cookie::{Cookie, SameSite};
use laravel::db::{self, col};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::{Dates, Timestamp, ToSpan};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::http::handlers::{invitations::INTENDED, overview, sites};
use crate::models::{ActorType, AuditLog, RememberedDevice, TeamRole, User};
use crate::services::{confirmation, cookies, known_browsers};
use crate::support::user_agent;

pub const REMEMBERED_DAYS: i64 = 30;

/// Tabs that open together all send the same secret. After the first one replaces it, the others
/// may still use the old one for this long.
pub const GRACE_SECONDS: i64 = 60;

const LAST_USED_EVERY_SECONDS: i64 = 5 * 60;

const VERSION: &str = "security.version";
const DEVICE: &str = "security.device";

/// The device a session was started on, and the rotation it belongs to.
#[derive(Clone, Copy, Serialize, Deserialize)]
struct SessionDevice {
    id: u64,
    generation: i32,
}

pub fn cookie_name() -> String {
    cookies::name(&laravel::config(), "sokmo_device")
}

fn cookie(value: String) -> Cookie {
    Cookie::new(cookie_name(), value)
        .path("/")
        .secure(cookies::is_secure(&laravel::config()))
        .http_only(true)
        .same_site(SameSite::Lax)
}

fn device_cookie(id: Uuid, secret: &str, expires_at: Timestamp) -> Cookie {
    let left = expires_at.as_second() - laravel::now().timestamp().as_second();
    cookie(format!("{id}.{secret}")).max_age(left.max(0).seconds())
}

pub fn without_cookie(response: impl IntoResponse) -> Response {
    response.into_response().without_cookie(cookie(String::new()))
}

fn new_secret() -> laravel::Result<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes)?;
    Ok(hex::encode(bytes))
}

fn hash(value: &str) -> String {
    hex::encode(Sha256::digest(value))
}

fn matches(stored: &str, presented: &str) -> bool {
    stored.as_bytes().ct_eq(presented.as_bytes()).into()
}

/// Changes with the password and with "Sign out everywhere".
pub(crate) fn credentials_hash(user: &User) -> String {
    let password = user.auth_password().map(|hash| hash.as_str()).unwrap_or_default();
    hash(&format!("{}:{password}", user.session_version))
}

/// Signs in for the request that runs, which goes on to the page it asked for. Only for the demo: nobody proved
/// anything.
pub async fn sign_in_for_demo(auth: &Auth<User>, request: &Request, user: &User) -> laravel::Result<()> {
    begin(auth, request.session()?, user).await
}

/// Signs in under a new session id. The person has just proved who they are.
async fn begin(auth: &Auth<User>, session: &Session, user: &User) -> laravel::Result<()> {
    auth.login(user).await?;
    session.put(VERSION, user.session_version);
    session.forget(DEVICE);
    confirmation::record(session);
    Ok(())
}

/// Signs in the person who made this account in the same request, and goes to `next`. The session starts
/// empty: nothing that this browser did before, such as a page it asked for, decides where they go.
pub async fn sign_in_first_time(
    auth: &Auth<User>,
    request: &Request,
    user: &User,
    next: Redirect,
) -> laravel::Result<Response> {
    request.session()?.invalidate()?;
    sign_in_to(auth, request, user, false, next).await
}

/// Finishes a sign-in after every factor has passed.
pub async fn sign_in(auth: &Auth<User>, request: &Request, user: &User, remember: bool) -> laravel::Result<Response> {
    let next = landing(request, user).await?;
    sign_in_to(auth, request, user, remember, next).await
}

pub(crate) async fn sign_in_to(
    auth: &Auth<User>,
    request: &Request,
    user: &User,
    remember: bool,
    next: Redirect,
) -> laravel::Result<Response> {
    let session = request.session()?;
    begin(auth, session, user).await?;

    let response = next
        .into_response()
        .with_cookie(known_browsers::remember(request, &user.email)?);
    // A device must not sign in someone who is in no team, so it is not remembered either.
    if !remember || !user.teams().exists().await? {
        return Ok(without_cookie(response));
    }

    let secret = new_secret()?;
    let now = laravel::now();
    let device = db::transaction(async |_| {
        let device = create!(RememberedDevice {
            user_id: user.id,
            name: user_agent::device_name(request.header("user-agent").unwrap_or_default()),
            ip_address: Some(request.ip().to_string()),
            token_hash: hash(&secret),
            token_confirmed: true,
            credentials_hash: credentials_hash(user),
            rotated_at: &now,
            last_used_at: &now,
            expires_at: now.plus(REMEMBERED_DAYS.days()),
        })
        .await?;
        AuditLog::user(user, "device.remember", &device.name, "succeeded", None).await?;
        Ok(device)
    })
    .await?;
    session.put(
        DEVICE,
        SessionDevice {
            id: device.id,
            generation: device.generation,
        },
    );
    Ok(response.with_cookie(device_cookie(device.public_id, &secret, device.expires_at)))
}

async fn landing(request: &Request, user: &User) -> laravel::Result<Redirect> {
    // Opening the panel while signed out saves the full URL of the root.
    if let Some(url) = request.session()?.pull::<String>(INTENDED)
        && url != "/"
        && url != format!("{}/", request.origin())
    {
        return Ok(Redirect::to(url));
    }

    // Every factor has passed and a recovery code may be spent, so this question never stops the sign-in.
    let sites_first = sites_first(user).await.unwrap_or_else(|error| {
        laravel::report(error);
        false
    });
    Ok(if sites_first {
        redirect!(sites::index)
    } else {
        redirect!(overview::show)
    })
}

/// Whether the team has sites, and one server for everything: the one of the panel.
async fn sites_first(user: &User) -> laravel::Result<bool> {
    let (user_id, team_id) = (i64::try_from(user.id)?, i64::try_from(user.current_team_id)?);
    let role = db::query!(
        "SELECT role FROM team_user WHERE user_id = {user_id} AND team_id = {team_id}
         AND EXISTS (SELECT 1 FROM sites WHERE team_id = {team_id})
         AND (SELECT count(*) = 1 AND bool_and(runs_panel) FROM servers WHERE team_id = {team_id})"
    )
    .scalar::<TeamRole>()
    .await?;
    Ok(role.is_some_and(TeamRole::can_view))
}

/// Whether this session may go on: nobody signed it out from elsewhere, and its device, if it has
/// one, is still remembered.
pub async fn session_is_valid(request: &Request, user: &User) -> laravel::Result<bool> {
    let session = request.session()?;
    if session.get::<i32>(VERSION).unwrap_or_default() != user.session_version {
        return Ok(false);
    }
    let Some(current) = session.get::<SessionDevice>(DEVICE) else {
        return Ok(true);
    };
    let now = laravel::now();
    let Some(mut device) = RememberedDevice::query()
        .filter(RememberedDevice::id.eq(current.id) & RememberedDevice::user_id.eq(user.id))
        .filter(RememberedDevice::generation.eq(current.generation) & RememberedDevice::expires_at.gt(&now))
        .first()
        .await?
    else {
        return Ok(false);
    };
    if !user.teams().exists().await? {
        // Carry on as a plain session, so the page can say they are in no team.
        forget_devices(user.id).await?;
        session.forget(DEVICE);
        return Ok(true);
    }

    if !device.token_confirmed
        && let Some((_, secret)) = presented(request)
        && matches(&device.token_hash, &hash(&secret))
    {
        // Only for the rotation that was read: another tab may have replaced the secret since.
        update!(RememberedDevice::query()
            .filter(RememberedDevice::id.eq(device.id) & RememberedDevice::generation.eq(device.generation)) {
            token_confirmed: true
        })
        .await?;
    }
    if now.timestamp().as_second() - device.last_used_at.as_second() >= LAST_USED_EVERY_SECONDS {
        update!(device {
            last_used_at: &now,
            ip_address: Some(request.ip().to_string()),
        })
        .await?;
    }
    Ok(true)
}

/// The session that opened a response which stays open, to look at it again without its request.
pub struct OpenSession {
    id: String,
    user_id: u64,
    version: i32,
    device: Option<SessionDevice>,
}

impl OpenSession {
    pub fn new(request: &Request, user: &User) -> laravel::Result<Self> {
        let session = request.session()?;
        Ok(Self {
            id: session.id(),
            user_id: user.id,
            version: session.get(VERSION).unwrap_or_default(),
            device: session.get(DEVICE),
        })
    }

    /// The user as they are now, or `None` when this session was signed out or ran out.
    pub async fn user(&self) -> laravel::Result<Option<User>> {
        let now = laravel::now();
        let sessions = &laravel::config().session;
        if matches!(sessions.driver, laravel::config::session::Driver::Database) {
            let table = match &sessions.connection {
                Some(name) => db::connection(name)?.table(sessions.table.as_str()),
                None => db::table(sessions.table.as_str()),
            };
            let idle_since = now.timestamp() - std::time::Duration::from(sessions.lifetime);
            let row = col("id").eq(self.id.as_str())
                & col("user_id").eq(self.user_id as i64)
                & col("last_activity").ge(idle_since);
            if !table.filter(row).exists().await? {
                return Ok(None);
            }
        }
        let user = User::find(self.user_id).await?;
        let Some(user) = user.filter(|user| user.session_version == self.version) else {
            return Ok(None);
        };
        if let Some(device) = self.device {
            // Its secret changes when the browser starts again, so an old rotation is no sign-out here.
            let device = RememberedDevice::query()
                .filter(RememberedDevice::id.eq(device.id) & RememberedDevice::user_id.eq(user.id))
                .filter(RememberedDevice::expires_at.gt(&now));
            if !device.exists().await? {
                return Ok(None);
            }
        }
        Ok(Some(user))
    }
}

fn presented(request: &Request) -> Option<(Uuid, String)> {
    let value = request.cookie(&cookie_name())?;
    let (id, secret) = value.split_once('.')?;
    Some((id.parse().ok()?, secret.to_owned()))
}

enum Resumed {
    /// Signed in. The cookie is `None` for a second tab: the first tab's response carries it.
    Yes {
        user: Box<User>,
        device: SessionDevice,
        cookie: Option<Cookie>,
    },
    No,
}

/// Signs a guest in from the device cookie. `None` when it sent none. Otherwise the change to make
/// to the cookie, if any.
pub async fn resume(auth: &Auth<User>, request: &Request) -> laravel::Result<Option<CookieChange>> {
    if request.cookie(&cookie_name()).is_none() {
        return Ok(None);
    }
    let Some((id, secret)) = presented(request) else {
        return Ok(Some(CookieChange::Remove));
    };
    let ip = request.ip().to_string();
    match db::transaction(async |_| redeem(id, &secret, &ip).await).await? {
        Resumed::Yes { user, device, cookie } => {
            let session = request.session()?;
            auth.login(&*user).await?;
            session.put(VERSION, user.session_version);
            session.put(DEVICE, device);
            // Being remembered is not proof that the owner is here now.
            confirmation::forget(session);
            Ok(Some(cookie.map_or(CookieChange::Keep, |cookie| {
                CookieChange::Set(Box::new(cookie))
            })))
        }
        Resumed::No => Ok(Some(CookieChange::Remove)),
    }
}

pub enum CookieChange {
    Keep,
    Set(Box<Cookie>),
    Remove,
}

impl CookieChange {
    /// Leaves the cookie alone when the page itself changed it, such as on sign-out.
    pub fn apply(self, response: Response) -> Response {
        let name = cookie_name();
        let decided = response
            .headers()
            .get_all(http::header::SET_COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .any(|value| value.strip_prefix(&name).is_some_and(|rest| rest.starts_with('=')));
        match self {
            Self::Set(cookie) if !decided => response.with_cookie(*cookie),
            Self::Remove if !decided => without_cookie(response),
            _ => response,
        }
    }
}

/// Runs in a transaction. The row lock makes tabs that arrive together take turns.
async fn redeem(id: Uuid, secret: &str, ip: &str) -> laravel::Result<Resumed> {
    let Some(mut device) = RememberedDevice::query()
        .filter(RememberedDevice::public_id.eq(id))
        .lock_for_update()
        .first()
        .await?
    else {
        return Ok(Resumed::No);
    };
    let user = User::find_or_fail(device.user_id).await?;
    let now = laravel::now();
    if device.expires_at <= now.timestamp() || !matches(&device.credentials_hash, &credentials_hash(&user)) {
        device.delete().await?;
        return Ok(Resumed::No);
    }
    // First, so a reused token adds nothing to the Diary of a team they left.
    if !user.teams().exists().await? {
        forget_devices(user.id).await?;
        return Ok(Resumed::No);
    }

    let presented = hash(secret);
    let is_current = matches(&device.token_hash, &presented);
    let is_previous = device
        .previous_token_hash
        .as_deref()
        .is_some_and(|previous| matches(previous, &presented));
    let in_grace = now.timestamp().as_second() - device.rotated_at.as_second() <= GRACE_SECONDS;
    // The browser never sent the new secret back, so the response that carried it was lost.
    let was_lost = !device.token_confirmed;

    if !is_current && !(is_previous && (in_grace || was_lost)) {
        tracing::warn!(
            user_id = user.id,
            device_id = device.id,
            "an old device token was used again"
        );
        create!(AuditLog {
            team_id: user.current_team_id,
            actor_type: ActorType::Sokmo,
            actor_name: "Sokmo",
            action: "device.reuse",
            target: format!("{} ({})", device.name, user.name),
            result: "denied",
        })
        .await?;
        device.delete().await?;
        return Ok(Resumed::No);
    }
    let cookie = if is_previous && in_grace {
        None
    } else {
        let secret = new_secret()?;
        // `previous` is always the secret the browser is known to have had.
        update!(device {
            token_hash: hash(&secret),
            previous_token_hash: Some(presented),
            token_confirmed: false,
            generation += 1,
            rotated_at: &now,
            last_used_at: &now,
            ip_address: Some(ip),
        })
        .await?;
        Some(device_cookie(device.public_id, &secret, device.expires_at))
    };
    Ok(Resumed::Yes {
        user: Box::new(user),
        device: SessionDevice {
            id: device.id,
            generation: device.generation,
        },
        cookie,
    })
}

/// The device this session belongs to.
pub fn current_id(session: &Session) -> Option<u64> {
    session.get::<SessionDevice>(DEVICE).map(|device| device.id)
}

pub async fn forget_current(session: &Session, user: &User) -> laravel::Result<()> {
    if let Some(id) = current_id(session) {
        RememberedDevice::query()
            .filter(RememberedDevice::id.eq(id) & RememberedDevice::user_id.eq(user.id))
            .delete()
            .await?;
    }
    Ok(())
}

async fn forget_devices(user_id: u64) -> laravel::Result<u64> {
    RememberedDevice::query()
        .filter(RememberedDevice::user_id.eq(user_id))
        .delete()
        .await
}

/// Forgets every device and ends every session of the user, this one included. An authenticator
/// app that waits for its first code has to be set up again. Call it in the
/// transaction that changes the credentials, with the user locked. To stay signed in here, call
/// [`keep_this_session`] after it commits.
pub async fn sign_out_everywhere(user: &mut User) -> laravel::Result<()> {
    forget_devices(user.id).await?;
    if !user.has_totp() {
        update!(user {
            two_factor_secret: None::<String>
        })
        .await?;
    }
    update!(user { session_version += 1 }).await
}

/// Carries on as a plain session, which ends when the browser goes idle.
pub fn keep_this_session(session: &Session, user: &User, response: impl IntoResponse) -> laravel::Result<Response> {
    session.regenerate()?;
    session.put(VERSION, user.session_version);
    session.forget(DEVICE);
    Ok(without_cookie(response))
}
