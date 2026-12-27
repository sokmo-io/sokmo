//! Opening an account again after a lost password or second factor.
//!
//! Root on the panel's server makes a link with `sokmo:rescue`. It works once and for a short time, and the
//! account stays as it was until somebody saves a new password there. The link carries the only copy of its
//! secret: the database has the hash, and neither logs nor the Diary nor an email ever get it. Whoever changes
//! the account or its link locks the person first, then the link.

use laravel::db::{self, raw};
use laravel::hash::Password;
use laravel::mail::{Mailable, Message};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::{Dates, Timestamp};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::jobs::TellAboutRescue;
use crate::models::{
    AccessToken, AccountRescue, ActorType, AuditLog, Membership, OAuthGrant, Passkey, Team, TeamRole, User,
};
use crate::notifications::{framed, panel_url};
use crate::services::trusted_devices;
use crate::support::mail::mail_is_set_up;

pub const MINUTES: i64 = 15;

pub enum Asked {
    NoAccount,
    /// Emails from before Sokmo saved them in small letters can differ only in capitals.
    Several(Vec<String>),
    Made(Box<Made>),
}

pub enum Saved {
    /// The person, and whether second factors were removed.
    Done(Box<User>, bool),
    /// The link does not work any more.
    Over,
    /// This is not the rescue that the person saw.
    Another,
    /// Since the link, a second account has this email in other capitals.
    Several,
}

pub struct Made {
    pub user: User,
    token: String,
    pub expires_at: Timestamp,
    /// Access tokens and connected apps, which go on working.
    pub tokens: u64,
    pub apps: u64,
}

impl Made {
    /// The secret follows the `#`, so it stays out of server and proxy logs.
    pub fn link(&self) -> String {
        format!("{}#{}", panel_url("/rescue"), self.token)
    }
}

pub fn digest(token: &str) -> String {
    hex::encode(Sha256::digest(token))
}

/// Makes a link for the account with this email. The one from before stops working.
pub async fn make(email: &str, second_factor: bool) -> laravel::Result<Asked> {
    let email = email.trim().to_lowercase();
    db::transaction(async |_| {
        let mut users = User::query()
            .filter(raw!("lower(email) = {email}"))
            .order_by(User::id)
            .lock_for_update()
            .get()
            .await?;
        if users.len() > 1 {
            return Ok(Asked::Several(users.into_iter().map(|user| user.email).collect()));
        }
        let Some(user) = users.pop() else {
            return Ok(Asked::NoAccount);
        };
        AccountRescue::query()
            .filter(AccountRescue::user_id.eq(user.id))
            .delete()
            .await?;
        let token = laravel::str::random(48);
        let expires_at = laravel::now().plus(MINUTES.minutes()).timestamp();
        create!(AccountRescue {
            user_id: user.id,
            token_hash: digest(&token),
            second_factor,
            credentials_hash: trusted_devices::credentials_hash(&user),
            expires_at,
        })
        .await?;
        for team in user.teams().get().await? {
            create!(AuditLog {
                team_id: team.id,
                actor_type: ActorType::Sokmo,
                actor_name: "Sokmo",
                action: "account.rescue_link",
                target: &user.name,
                result: "succeeded",
            })
            .await?;
        }
        let (tokens, apps) = kept(&user).await?;
        Ok(Asked::Made(Box::new(Made {
            user,
            token,
            expires_at,
            tokens,
            apps,
        })))
    })
    .await
}

/// The access tokens and the connected apps of the person, which a new password does not end.
async fn kept(user: &User) -> laravel::Result<(u64, u64)> {
    let now = laravel::now().timestamp();
    let tokens = AccessToken::query()
        .filter(AccessToken::user_id.eq(user.id))
        .filter(AccessToken::expires_at.is_null() | AccessToken::expires_at.gt(now))
        .count()
        .await?;
    let apps = OAuthGrant::active()
        .filter(OAuthGrant::user_id.eq(user.id))
        .count()
        .await?;
    Ok((tokens, apps))
}

/// The open link with this digest, and whose account it is.
pub async fn find(digest: &str) -> laravel::Result<Option<(AccountRescue, User)>> {
    let Some(rescue) = AccountRescue::query()
        .filter(AccountRescue::token_hash.eq(digest))
        .first()
        .await?
    else {
        return Ok(None);
    };
    let user = User::find(rescue.user_id).await?;
    Ok(user.filter(|user| rescue.is_open_for(user)).map(|user| (rescue, user)))
}

/// Saves the new password and uses the link up. `rescue` is the one that the person saw. Only `Saved::Done`
/// changed something.
pub async fn finish(digest: &str, rescue: u64, password: &Password) -> laravel::Result<Saved> {
    let Some((found, _)) = find(digest).await? else {
        return Ok(Saved::Over);
    };
    if found.id != rescue {
        return Ok(Saved::Another);
    }
    let done = db::transaction(async |_| {
        let Some(mut user) = User::query()
            .filter(User::id.eq(found.user_id))
            .lock_for_update()
            .first()
            .await?
        else {
            return Ok(Saved::Over);
        };
        // Another tab may have used it since.
        let Some(rescue) = AccountRescue::query()
            .filter(AccountRescue::token_hash.eq(digest))
            .lock_for_update()
            .first()
            .await?
            .filter(|rescue| rescue.is_open_for(&user))
        else {
            return Ok(Saved::Over);
        };
        let email = user.email.to_lowercase();
        let others = User::query().filter(User::id.ne(user.id));
        if others.filter(raw!("lower(email) = {email}")).exists().await? {
            return Ok(Saved::Several);
        }
        let removed = rescue.second_factor && user.has_two_factor();
        if rescue.second_factor {
            Passkey::query().filter(Passkey::user_id.eq(user.id)).delete().await?;
            update!(user {
                passkey_handle: None::<Uuid>,
                two_factor_secret: None::<String>,
                two_factor_confirmed_at: None::<Timestamp>,
                two_factor_recovery_codes: None::<Vec<String>>,
                two_factor_last_step: None::<i64>,
            })
            .await?;
        }
        update!(user { password, email }).await?;
        trusted_devices::sign_out_everywhere(&mut user).await?;
        rescue.delete().await?;
        for team in user.teams().get().await? {
            let meta = Some(json!({ "second_factor": removed }));
            AuditLog::for_team(&user, team.id, "account.rescue", "", "succeeded", meta).await?;
        }
        Ok(Saved::Done(Box::new(user), removed))
    })
    .await?;
    if let Saved::Done(user, removed) = &done
        && let Err(error) = Box::pin(tell(user, *removed)).await
    {
        tracing::error!(user_id = user.id, %error, "nobody could be told about a rescued account");
    }
    Ok(done)
}

/// Emails the person and the other owners of their teams, each once.
async fn tell(user: &User, second_factor: bool) -> laravel::Result<()> {
    if !mail_is_set_up() {
        return Ok(());
    }
    let mut people = vec![user.email.clone()];
    for team in user.teams().get().await? {
        for owner in owners(&team).await? {
            if !people.contains(&owner.email) {
                people.push(owner.email);
            }
        }
    }
    let (tokens, apps) = kept(user).await?;
    let at = laravel::now().strftime("%-d %B at %H:%M UTC").to_string();
    for to in people {
        let email = RescueEmail {
            to,
            name: one_line(&user.name),
            account: user.email.clone(),
            second_factor,
            at: at.clone(),
            tokens,
            apps,
        };
        // One that cannot be sent keeps the others from nothing.
        if let Err(error) = (TellAboutRescue { email }).dispatch().await {
            tracing::error!(user_id = user.id, %error, "an email about a rescued account was not sent");
        }
    }
    Ok(())
}

async fn owners(team: &Team) -> laravel::Result<Vec<User>> {
    let owners = team
        .users()
        .joined()
        .query(|users| users.filter(Membership::role.eq(TeamRole::Owner)))
        .get()
        .await?;
    Ok(owners.into_iter().map(|owner| owner.model).collect())
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// "2 access tokens and 1 connected app", or `None` when there are none.
pub fn still_works(tokens: u64, apps: u64) -> Option<String> {
    let some = |count: u64, what: &str| match count {
        0 => None,
        1 => Some(format!("1 {what}")),
        _ => Some(format!("{count} {what}s")),
    };
    match (some(tokens, "access token"), some(apps, "connected app")) {
        (Some(tokens), Some(apps)) => Some(format!("{tokens} and {apps}")),
        (one, other) => one.or(other),
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RescueEmail {
    pub to: String,
    pub name: String,
    pub account: String,
    pub second_factor: bool,
    /// "26 December at 14:05 UTC".
    pub at: String,
    pub tokens: u64,
    pub apps: u64,
}

impl Mailable for RescueEmail {
    fn build(&self) -> laravel::Result<Message> {
        let own = self.to == self.account;
        let subject = if own {
            "Your account was opened again".to_owned()
        } else {
            format!("{}'s account was opened again", self.name)
        };
        let how = format!(
            "Somebody with root access to the panel's server made a link, and with it a new password was set for {} on {}.",
            self.account, self.at
        );
        let removed = "The passkeys and the authenticator app were removed too.";
        let mut changed = vec!["The password is new.", "Every session of this account was ended."];
        if self.second_factor {
            changed.insert(1, removed);
        }
        let works =
            still_works(self.tokens, self.apps).map(|what| format!("Still working: {what}. See the Agents page."));
        let warning = format!(
            "If nobody in your team did this, somebody else has root on that server. Change who can reach the server first, then the password of {}.",
            if own { "your account" } else { "this account" }
        );
        let values = json!({
            "subject": subject,
            "team": "",
            "how": how,
            "changed": changed,
            "works": works,
            "warning": warning,
        });
        let mut text = format!("{how}\n\n- {}\n", changed.join("\n- "));
        if let Some(works) = &works {
            text.push_str(&format!("\n{works}\n"));
        }
        text.push_str(&format!("\n{warning}\n"));
        Ok(framed("mail.rescue", &values).subject(&subject).text(text))
    }
}
