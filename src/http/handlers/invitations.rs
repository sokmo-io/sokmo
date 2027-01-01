//! The page an invitation link opens, for people with and without an account.
//!
//! The link holds its token after the `#`. The page sends it here once and gets a session value
//! instead, so the token leaves the address bar. Every step checks the invitation again.

use laravel::auth::Auth;
use laravel::crypt;
use laravel::hash::{self, Password};
use laravel::head::{self, Head};
use laravel::inertia::{self, Inertia, Page, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::validation::ValidRequest;
use serde::Serialize;

use crate::actions::invitation_codes::Waiting;
use crate::actions::team_invitations::{self, Registered};
use crate::http::handlers::{overview, sessions as login};
use crate::models::{TeamInvitation, TeamRole, User};
use crate::services::trusted_devices;
use crate::support::mail::mail_is_set_up;

const GRANT: &str = "team_invitation";
/// The new account that waits for its code, encrypted. Not below `GRANT`: a dot in a name reaches into the value before it.
const WAITING: &str = "team_invitation_account";

/// Where the framework keeps the page to open after signing in.
pub const INTENDED: &str = "url.intended";

#[derive(Serialize)]
struct Invitation {
    id: Uuid,
    team: String,
    role: TeamRole,
    invited_by: String,
    email: String,
    expires_at: Timestamp,
    /// What the role may do, one line each.
    can: &'static [&'static str],
    /// Whether a new account needs the code that Sokmo sends to the address.
    sends_code: bool,
    next: Next,
    /// The account on this page, while it waits. Another tab may have started another one meanwhile.
    waiting: Option<Uuid>,
}

/// What the person can do now.
#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Next {
    Join,
    /// They are signed in to an account with another address.
    SwitchAccount,
    /// Sign in or make an account. The page does not say whether the address has one.
    Account,
    /// Enter the code from the email.
    Code,
    /// The code was right, and the address has an account that was made without a check: sign in or start over.
    HasAccount,
}

/// One page for a link that expired, was used, was cancelled or never existed: it does not say which.
pub async fn show(auth: Auth<User>, session: Session) -> laravel::Result<Page> {
    let opened = match session.get::<String>(GRANT) {
        Some(digest) => TeamInvitation::open(&digest).await?,
        None => None,
    };
    let invitation = match opened {
        Some(opened) => {
            let account = waiting(&session)
                .filter(|account| account.digest == opened.token_hash)
                // Nothing on that page would still work.
                .filter(|account| !(account.proved && account.has_ended()));
            let next = match auth.user().await? {
                Some(user) if opened.is_for(&user) => Next::Join,
                Some(_) => Next::SwitchAccount,
                None => {
                    session.put(INTENDED, route!(show)?);
                    match &account {
                        Some(account) if account.proved => Next::HasAccount,
                        Some(_) => Next::Code,
                        None => Next::Account,
                    }
                }
            };
            Some(Invitation {
                id: opened.public_id,
                team: opened.team.name.clone(),
                invited_by: opened.invited_by.name.clone(),
                role: opened.role,
                email: opened.email.clone(),
                expires_at: opened.expires_at,
                can: opened.role.abilities(),
                sends_code: mail_is_set_up(),
                next,
                waiting: account.map(|account| account.id),
            })
        }
        None => None,
    };
    head::merge(Head::new().title("Invitation"));
    Ok(inertia::render("Auth/Invitation", props! { invitation }))
}

fn waiting(session: &Session) -> Option<Waiting> {
    crypt::decrypt(&session.get::<String>(WAITING)?).ok()
}

fn keep(session: &Session, account: &Waiting) -> laravel::Result<()> {
    session.put(WAITING, crypt::encrypt(account)?);
    Ok(())
}

/// The invitation of a browser that is signed out.
async fn invited(auth: &Auth<User>, session: &Session) -> laravel::Result<Option<TeamInvitation>> {
    if auth.user().await?.is_some() {
        return Ok(None);
    }
    match session.get::<String>(GRANT) {
        Some(digest) => TeamInvitation::open(&digest).await,
        None => Ok(None),
    }
}

/// The account that waits on the page of this request, with its invitation. A page that is older than the account
/// in the session gets nothing, and shows itself again.
async fn shown(auth: &Auth<User>, session: &Session, id: Uuid) -> laravel::Result<Option<(TeamInvitation, Waiting)>> {
    let Some(invitation) = invited(auth, session).await? else {
        return Ok(None);
    };
    Ok(waiting(session)
        .filter(|account| account.id == id && account.digest == invitation.token_hash)
        .map(|account| (invitation, account)))
}

pub mod links {
    use super::*;

    #[laravel::input]
    #[validate(anyone)]
    pub struct InvitationLink {
        pub token: String,
    }

    pub async fn store(session: Session, Valid(link): Valid<InvitationLink>) -> laravel::Result<Redirect> {
        let digest = TeamInvitation::digest(&link.token);
        if TeamInvitation::open(&digest).await?.is_some() {
            session.put(GRANT, digest);
        } else {
            session.forget(GRANT);
        }
        Ok(redirect!(super::show))
    }
}

/// Joins with the account that is signed in. Only the invited address may.
pub async fn store(auth: Auth<User>, session: Session, history: Inertia) -> laravel::Result<Redirect> {
    let (Some(user), Some(digest)) = (auth.user().await?, session.get::<String>(GRANT)) else {
        return Ok(redirect!(show));
    };
    // They were asked for the code first, and then signed in to the account that the address had.
    let proven =
        waiting(&session).is_some_and(|account| account.proved && account.digest == digest && !account.has_ended());
    let Some(team) = Box::pin(team_invitations::accept(&digest, &user, proven)).await? else {
        return Ok(redirect!(show));
    };
    session.forget(GRANT);
    session.forget(WAITING);
    history.clear_history();
    inertia::flash("success", format!("You joined {}.", team.name))?;
    Ok(redirect!(overview::show))
}

pub mod accounts {
    use super::*;

    #[laravel::input]
    #[validate(anyone)]
    pub struct NewAccount {
        /// The invitation on the page. Another tab may have opened another one since.
        invitation: Uuid,
        #[validate(required, max_length(255))]
        name: String,
        #[validate(required, min_length(12), confirmed)]
        password: Password,
    }

    /// Asks for the code that goes to the invited address. A panel without a mail server makes the account at once,
    /// and nobody has proved its address then. The address comes from the invitation, never from the form.
    pub async fn store(auth: Auth<User>, input: ValidRequest<NewAccount>) -> laravel::Result<Response> {
        let (form, request) = input.into_parts();
        let session = request.session()?;
        let invitation = invited(&auth, session).await?;
        let Some(invitation) = invitation.filter(|invitation| invitation.public_id == form.invitation) else {
            return Ok(redirect!(super::show).into_response());
        };
        let name = form.name.trim();
        if mail_is_set_up() {
            keep(session, &Waiting::start(&invitation, name, &form.password).await?)?;
            return Ok(redirect!(super::show).into_response());
        }
        let password = hash::make(&form.password).await?;
        let made = Box::pin(team_invitations::register(
            &invitation.token_hash,
            name,
            password,
            false,
        ))
        .await?;
        finish(&auth, &request, made).await
    }

    #[laravel::input]
    #[validate(anyone)]
    pub struct Code {
        #[validate(required, max_length(12))]
        code: String,
        waiting: Uuid,
    }

    /// Creates the account once the code came back, and signs it in.
    pub async fn update(auth: Auth<User>, input: ValidRequest<Code>) -> laravel::Result<Response> {
        let (form, request) = input.into_parts();
        let session = request.session()?;
        let Some((invitation, mut account)) = shown(&auth, session, form.waiting).await? else {
            return Ok(redirect!(super::show).into_response());
        };
        if account.proved {
            return Ok(redirect!(super::show).into_response());
        }
        account.check(form.code.trim()).await?;
        // Only the person at the address gets this far, so it may be told now that there is an account.
        let made = Box::pin(team_invitations::register(
            &invitation.token_hash,
            &account.name,
            account.password(),
            true,
        ))
        .await?;
        if matches!(made, Registered::HasUnproven) {
            account.prove();
            keep(session, &account)?;
            return Ok(redirect!(super::show).into_response());
        }
        session.forget(WAITING);
        finish(&auth, &request, made).await
    }

    /// Back to the form, for another name or password.
    pub async fn destroy(auth: Auth<User>, session: Session, Valid(on): Valid<Shown>) -> laravel::Result<Redirect> {
        if shown(&auth, &session, on.waiting).await?.is_some() {
            session.forget(WAITING);
        }
        Ok(redirect!(super::show))
    }

    pub(super) async fn finish(auth: &Auth<User>, request: &Request, made: Registered) -> laravel::Result<Response> {
        let session = request.session()?;
        match made {
            Registered::Joined(joined) => {
                let (user, team) = *joined;
                session.forget(GRANT);
                session.forget(INTENDED);
                inertia::flash("success", format!("Welcome. You joined {}.", team.name))?;
                trusted_devices::sign_in_to(auth, request, &user, false, redirect!(overview::show)).await
            }
            Registered::HasAccount | Registered::HasUnproven => {
                session.put(INTENDED, route!(super::show)?);
                inertia::flash(
                    "success",
                    "This address already has an account. Sign in to join the team.",
                )?;
                Ok(redirect!(login::create).into_response())
            }
            Registered::Gone => Ok(redirect!(super::show).into_response()),
        }
    }
}

/// The account that a page shows.
#[laravel::input]
#[validate(anyone)]
pub struct Shown {
    pub waiting: Uuid,
}

pub mod codes {
    use super::*;

    /// Sends a new code. The one before stops working.
    pub async fn store(auth: Auth<User>, session: Session, Valid(on): Valid<Shown>) -> laravel::Result<Redirect> {
        if let Some((invitation, account)) = shown(&auth, &session, on.waiting).await? {
            if mail_is_set_up() {
                keep(&session, &account.again(&invitation).await?)?;
                inertia::flash("success", "A new code is on its way.")?;
            } else {
                session.forget(WAITING);
                inertia::flash(
                    "success",
                    "This panel cannot send email now. Create your account again.",
                )?;
            }
        }
        Ok(redirect!(show))
    }
}

pub mod replacements {
    use super::*;

    /// Starts over with an account that was made for this address without a check. The code came back before.
    pub async fn store(auth: Auth<User>, input: ValidRequest<Shown>) -> laravel::Result<Response> {
        let (on, request) = input.into_parts();
        let session = request.session()?;
        let account = shown(&auth, session, on.waiting).await?.map(|(_, account)| account);
        let Some(account) = account.filter(|account| account.proved) else {
            return Ok(redirect!(super::show).into_response());
        };
        session.forget(WAITING);
        if account.has_ended() {
            inertia::flash("success", "That took longer than 10 minutes. Start again.")?;
            return Ok(redirect!(super::show).into_response());
        }
        let password = account.password();
        let made = Box::pin(team_invitations::start_over(&account.digest, &account.name, &password)).await?;
        accounts::finish(&auth, &request, made).await
    }
}

pub mod sessions {
    use super::*;

    /// Signs out of an account with another address, and keeps the invitation open.
    pub async fn destroy(auth: Auth<User>, session: Session, history: Inertia) -> laravel::Result<Response> {
        let digest = session.get::<String>(GRANT);
        if let Some(user) = auth.user().await? {
            trusted_devices::forget_current(&session, &user).await?;
            auth.logout().await?;
            history.clear_history();
        }
        if let Some(digest) = digest {
            session.put(GRANT, digest);
        }
        Ok(trusted_devices::without_cookie(redirect!(super::show)))
    }
}
