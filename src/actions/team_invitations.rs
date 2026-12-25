//! Inviting people to a team, and joining with the link.
//!
//! The link carries the only copy of its token: the database has the hash, and neither logs nor the
//! Diary ever get it. Everything that changes an invitation locks the team first, as
//! [`team_members`](super::team_members) does, so a link is used once and never outlives the rights
//! of the person who sent it.

use laravel::db;
use laravel::hash::Password;
use laravel::mail::{self, Mailable, Message};
use laravel::model::{create, joined, update};
use laravel::prelude::*;
use laravel::time::Dates;
use laravel::validation::invalid;
use serde_json::json;

use super::oauth::issuer;
use super::team_members::{refused, role_of};
use crate::models::{AuditLog, Membership, Team, TeamInvitation, TeamRole, User};
use crate::notifications::framed;
use crate::support::mail::mail_is_set_up;

pub struct Issued {
    pub invitation: TeamInvitation,
    token: String,
}

impl Issued {
    /// The token follows the `#`, so it stays out of server and proxy logs.
    pub fn link(&self) -> String {
        format!("{}/invitation#{}", issuer(), self.token)
    }
}

/// Invites `email`. When that address already has a pending invitation, its link is replaced.
pub async fn invite(actor: &User, team_id: u64, email: &str, role: TeamRole) -> laravel::Result<Issued> {
    db::transaction(async |_| {
        Team::lock(team_id).await?;
        let mine = role_of(actor, team_id).await?;
        if !mine.can_manage_role(role) {
            return Err(refused());
        }
        let members = Team::find_or_fail(team_id).await?.users().pluck(User::email).await?;
        if members.iter().any(|member| member.to_lowercase() == email) {
            invalid!(email => "This person is already in the team.");
        }
        let pending = TeamInvitation::query()
            .filter(TeamInvitation::team_id.eq(team_id) & TeamInvitation::email.eq(email))
            .lock_for_update()
            .first()
            .await?;
        if pending
            .as_ref()
            .is_some_and(|pending| !mine.can_manage_role(pending.role))
        {
            invalid!(email => "An owner already invited this person. Only an owner can change that invitation.");
        }
        let token = laravel::str::random(48);
        let invitation = match pending {
            Some(mut invitation) => {
                renew(&mut invitation, actor, role, &token).await?;
                invitation
            }
            None => {
                create!(TeamInvitation {
                    team_id,
                    invited_by_id: actor.id,
                    email,
                    role,
                    token_hash: TeamInvitation::digest(&token),
                    expires_at: expiry(),
                })
                .await?
            }
        };
        record(actor, &invitation, "team.invite").await?;
        Ok(Issued { invitation, token })
    })
    .await
}

/// Replaces the link of a pending invitation. The old one stops working at once.
pub async fn new_link(actor: &User, invitation: &TeamInvitation) -> laravel::Result<Issued> {
    db::transaction(async |_| {
        let mut invitation = manageable(actor, invitation).await?;
        let token = laravel::str::random(48);
        let role = invitation.role;
        renew(&mut invitation, actor, role, &token).await?;
        record(actor, &invitation, "team.invite").await?;
        Ok(Issued { invitation, token })
    })
    .await
}

pub async fn cancel(actor: &User, invitation: &TeamInvitation) -> laravel::Result<()> {
    db::transaction(async |_| {
        let invitation = manageable(actor, invitation).await?;
        record(actor, &invitation, "team.invite.cancel").await?;
        invitation.delete().await?;
        Ok(())
    })
    .await
}

fn expiry() -> laravel::time::Timestamp {
    laravel::now().plus(TeamInvitation::VALID_DAYS.days()).timestamp()
}

async fn renew(invitation: &mut TeamInvitation, actor: &User, role: TeamRole, token: &str) -> laravel::Result<()> {
    update!(invitation {
        invited_by_id: actor.id,
        role,
        token_hash: TeamInvitation::digest(token),
        expires_at: expiry(),
    })
    .await?;
    Ok(())
}

/// The invitation, locked, if it still is in the actor's current team and theirs to change.
async fn manageable(actor: &User, invitation: &TeamInvitation) -> laravel::Result<TeamInvitation> {
    if invitation.team_id != actor.current_team_id {
        return Err(laravel::abort(404));
    }
    Team::lock(invitation.team_id).await?;
    let mine = role_of(actor, invitation.team_id).await?;
    let invitation = TeamInvitation::query()
        .filter(TeamInvitation::id.eq(invitation.id))
        .lock_for_update()
        .first_or_fail()
        .await?;
    if !mine.can_manage_role(invitation.role) {
        return Err(refused());
    }
    Ok(invitation)
}

/// Every member reads the Diary, so the address goes in `meta`, which only owners and admins see.
async fn record(actor: &User, invitation: &TeamInvitation, action: &str) -> laravel::Result<()> {
    AuditLog::for_team(
        actor,
        invitation.team_id,
        action,
        "",
        "succeeded",
        Some(json!({ "email": invitation.email, "role": invitation.role })),
    )
    .await?;
    Ok(())
}

/// Checks the link again with the team and the invitation locked. A second request with the same
/// link waits here and then finds the invitation gone.
async fn claim(digest: &str) -> laravel::Result<Option<TeamInvitation>> {
    let Some(team_id) = TeamInvitation::query()
        .filter(TeamInvitation::token_hash.eq(digest))
        .value(TeamInvitation::team_id)
        .await?
    else {
        return Ok(None);
    };
    Team::lock(team_id).await?;
    let Some(invitation) = TeamInvitation::query()
        .filter(TeamInvitation::token_hash.eq(digest))
        .lock_for_update()
        .first()
        .await?
    else {
        return Ok(None);
    };
    Ok((!invitation.has_expired() && invitation.is_backed().await?).then_some(invitation))
}

/// Joins with an account that exists. `None` when the link no longer works or is for someone else.
pub async fn accept(digest: &str, user: &User) -> laravel::Result<Option<Team>> {
    db::transaction(async |_| match claim(digest).await? {
        Some(invitation) if invitation.is_for(user) => enter(user, invitation).await.map(Some),
        _ => Ok(None),
    })
    .await
}

/// Creates the invited person's account and joins, both or neither.
pub async fn register(digest: &str, name: &str, password: &Password) -> laravel::Result<Option<(User, Team)>> {
    db::transaction(async |_| {
        let Some(invitation) = claim(digest).await? else {
            return Ok(None);
        };
        if User::query().filter(User::email.eq(&invitation.email)).exists().await? {
            return Ok(None);
        }
        // The link went to this address, or an owner or admin handed it over.
        let user = create!(User {
            name,
            email: &invitation.email,
            password,
            email_verified_at: laravel::now(),
            current_team_id: invitation.team_id,
        })
        .await?;
        let team = enter(&user, invitation).await?;
        Ok(Some((user, team)))
    })
    .await
}

async fn enter(user: &User, invitation: TeamInvitation) -> laravel::Result<Team> {
    let team = Team::find_or_fail(invitation.team_id).await?;
    let role = invitation.role;
    if user.teams().joined().find(team.id).await?.is_none() {
        user.teams().attach((team.id, joined!(Membership { role }))).await?;
        AuditLog::for_team(
            user,
            team.id,
            "team.join",
            "",
            "succeeded",
            Some(json!({ "role": role })),
        )
        .await?;
    }
    update!(User::query().filter(User::id.eq(user.id)) {
        current_team_id: team.id
    })
    .await?;
    invitation.delete().await?;
    Ok(team)
}

/// What happened to the email, for the message on the Team page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Emailed {
    Sent,
    Failed,
    /// The panel has no mailer that delivers.
    NotSetUp,
}

/// Emails the link. Call it after the invitation is committed.
pub async fn send(issued: &Issued, team: &Team, inviter: &User) -> Emailed {
    if !mail_is_set_up() {
        return Emailed::NotSetUp;
    }
    let email = InvitationEmail {
        team: one_line(&team.name),
        inviter: one_line(&inviter.name),
        role: issued.invitation.role,
        link: issued.link(),
        email: issued.invitation.email.clone(),
        until: issued
            .invitation
            .expires_at
            .to_zoned_datetime(laravel::now().time_zone().clone())
            .strftime("%H:%M %Z on %-d %B")
            .to_string(),
    };
    match mail::to(issued.invitation.email.as_str()).send(email).await {
        Ok(_) => Emailed::Sent,
        Err(error) => {
            let reason = error.to_string().replace(&issued.token, "…");
            tracing::warn!(team_id = team.id, reason, "an invitation could not be emailed");
            Emailed::Failed
        }
    }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub struct InvitationEmail {
    pub team: String,
    pub inviter: String,
    pub role: TeamRole,
    pub link: String,
    pub email: String,
    /// "09:00 UTC on 1 January".
    pub until: String,
}

impl Mailable for InvitationEmail {
    fn build(&self) -> laravel::Result<Message> {
        let can: &[&str] = match self.role {
            TeamRole::Owner => &["Do everything an admin can", "Manage owners and admins"],
            TeamRole::Admin => &[
                "Manage sites and servers",
                "Manage tokens and alerts",
                "Invite deployers and viewers",
            ],
            TeamRole::Deployer => &[
                "See every site, server and deploy",
                "Deploy and roll back",
                "Restart processes",
            ],
            TeamRole::Viewer => &["See every site, server and deploy"],
        };
        let values = json!({
            "subject": format!("Join {} on Sokmo", self.team),
            "team": "",
            "inviter": self.inviter,
            "inviter_mark": initials(&self.inviter),
            "name": self.team,
            "team_mark": initials(&self.team),
            "role": self.role.with_article(),
            "can": can,
            "link": self.link,
            "email": self.email,
            "until": self.until,
        });
        Ok(framed("mail.invitation", &values)
            .subject(format!("Join {} on Sokmo", self.team))
            .text(format!(
                "{} invited you to join {} on Sokmo as {}.\n\nAs {} you can:\n- {}\n\nOpen this link to join:\n{}\n\nIt is for {}, works once, and ends at {}. If you did not expect this, ignore this email.\n",
                self.inviter,
                self.team,
                self.role.with_article(),
                self.role.with_article(),
                can.join("\n- "),
                self.link,
                self.email,
                self.until,
            )))
    }
}

/// "GL" for Grace Lee, and "A" for a name of one word.
fn initials(name: &str) -> String {
    let mut words = name
        .split_whitespace()
        .filter_map(|word| word.chars().find(|letter| letter.is_alphanumeric()));
    let first = words.next();
    let last = words.next_back();
    first.into_iter().chain(last).flat_map(char::to_uppercase).collect()
}
