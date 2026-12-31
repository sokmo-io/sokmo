//! Who is in a team, and what goes with them when they leave.
//!
//! Every change here holds the team's row until it commits, then reads the roles again. So two
//! owners who demote or remove each other at the same time take turns, and the second one sees that
//! only one owner is left.

use laravel::db;
use laravel::model::{Joined, joined, update};
use laravel::str::Uuid;
use laravel::validation::invalid;
use serde_json::json;

use crate::actions::{oauth, site_keys};
use crate::jobs::SyncSiteKeys;
use crate::models::{
    AccessToken, AuditLog, Membership, Site, SiteSshKey, SshKey, Team, TeamInvitation, TeamRole, User,
};

/// Deadlocks with writers that hold a site or a grant first are rare and safe to run again.
const ATTEMPTS: u32 = 3;

/// The user's role in the team right now. A team they are not in does not exist to them.
pub(crate) async fn role_of(user: &User, team_id: u64) -> laravel::Result<TeamRole> {
    match user.teams().joined().find(team_id).await? {
        Some(membership) => Ok(membership.join.role),
        None => Err(laravel::abort(404)),
    }
}

pub(crate) fn refused() -> laravel::Error {
    laravel::abort_with(403, "Your role in this team doesn't allow that.")
}

async fn find(team_id: u64, member: Uuid) -> laravel::Result<Joined<User, Membership>> {
    Team::find_or_fail(team_id)
        .await?
        .users()
        .joined()
        .query(|users| users.filter(Membership::public_id.eq(member)))
        .first()
        .await?
        .ok_or_else(|| laravel::abort(404))
}

/// Call it with the team locked, before an owner stops being one.
async fn keep_an_owner(team_id: u64) -> laravel::Result<()> {
    let owners = Team::find_or_fail(team_id)
        .await?
        .users()
        .joined()
        .query(|users| users.filter(Membership::role.eq(TeamRole::Owner)))
        .get()
        .await?;
    if owners.len() <= 1 {
        invalid!(member => "A team needs an owner. Make someone else an owner first.");
    }
    Ok(())
}

/// Gives a member another role and returns their name.
pub async fn change_role(actor: &User, team_id: u64, member: Uuid, role: TeamRole) -> laravel::Result<String> {
    db::transaction_with_attempts(ATTEMPTS, async |_| {
        Team::lock(team_id).await?;
        let mine = role_of(actor, team_id).await?;
        let member = find(team_id, member).await?;
        let old = member.join.role;
        if !mine.can_manage_role(old) || !mine.can_manage_role(role) {
            return Err(refused());
        }
        if old == role {
            return Ok(member.name.clone());
        }
        if old == TeamRole::Owner {
            keep_an_owner(team_id).await?;
        }
        member
            .model
            .teams()
            .update_join_row(team_id, joined!(Membership { role }))
            .await?;
        AuditLog::for_team(
            actor,
            team_id,
            "team.role",
            &member.name,
            "succeeded",
            Some(json!({ "from": old, "to": role })),
        )
        .await?;
        Ok(member.name.clone())
    })
    .await
}

pub struct Departure {
    pub name: String,
    /// Sites whose servers still have to drop the person's SSH keys.
    pub sites: usize,
}

pub async fn remove(actor: &User, team_id: u64, member: Uuid) -> laravel::Result<Departure> {
    db::transaction_with_attempts(ATTEMPTS, async |_| {
        let sites = lock(team_id).await?;
        let mine = role_of(actor, team_id).await?;
        let member = find(team_id, member).await?;
        if !mine.can_manage_role(member.join.role) {
            return Err(refused());
        }
        if member.model.id == actor.id {
            invalid!(member => "Use “Leave team” to leave.");
        }
        if member.join.role == TeamRole::Owner {
            keep_an_owner(team_id).await?;
        }
        let sites = Box::pin(depart(&member.model, team_id, actor, sites)).await?;
        AuditLog::for_team(actor, team_id, "team.remove", &member.name, "succeeded", None).await?;
        Ok(Departure {
            name: member.name.clone(),
            sites,
        })
    })
    .await
}

pub async fn leave(user: &User, team_id: u64) -> laravel::Result<()> {
    db::transaction_with_attempts(ATTEMPTS, async |_| {
        let sites = lock(team_id).await?;
        if role_of(user, team_id).await? == TeamRole::Owner {
            keep_an_owner(team_id).await?;
        }
        Box::pin(depart(user, team_id, user, sites)).await?;
        AuditLog::for_team(user, team_id, "team.leave", "", "succeeded", None).await?;
        Ok(())
    })
    .await
}

/// Locks the team's sites and then the team, in the order `Team::lock` asks for.
async fn lock(team_id: u64) -> laravel::Result<Vec<Site>> {
    let sites = Site::query()
        .filter(Site::team_id.eq(team_id))
        .order_by(Site::id)
        .lock_for_update()
        .get()
        .await?;
    Team::lock(team_id).await?;
    Ok(sites)
}

/// Takes `member` out with everything that let them in, and returns how many sites had their keys.
async fn depart(member: &User, team_id: u64, actor: &User, sites: Vec<Site>) -> laravel::Result<usize> {
    member.teams().detach(team_id).await?;

    let keys = SshKey::query()
        .filter(SshKey::user_id.eq(member.id))
        .pluck(SshKey::id)
        .await?;
    let mut changed = 0;
    for mut site in sites {
        let removed = SiteSshKey::query()
            .filter(SiteSshKey::site_id.eq(site.id) & SiteSshKey::ssh_key_id.is_in(keys.clone()))
            .delete()
            .await?;
        if removed > 0 {
            site_keys::changed(&mut site).await?;
            // Pushed once this commits, so the request never waits for SSH.
            SyncSiteKeys { site_id: site.id }.dispatch().await?;
            changed += 1;
        }
    }

    AccessToken::query()
        .filter(AccessToken::team_id.eq(team_id) & AccessToken::user_id.eq(member.id))
        .delete()
        .await?;
    oauth::disconnect_member(member, team_id, actor).await?;
    TeamInvitation::query()
        .filter(TeamInvitation::team_id.eq(team_id))
        .filter(TeamInvitation::invited_by_id.eq(member.id) | TeamInvitation::email.eq(member.email.to_lowercase()))
        .delete()
        .await?;
    move_on(member, team_id).await?;
    Ok(changed)
}

/// Moves someone who is working in a team they are not in to another of theirs, and returns
/// whether there was one. With none, `current_team_id` keeps pointing at the old team. A team where their role is
/// one that this version does not know opens nothing, so it is none.
pub async fn move_on(user: &User, left: u64) -> laravel::Result<bool> {
    let next = user
        .teams()
        .joined()
        .query(|teams| {
            teams
                .filter(Membership::role.is_in(TeamRole::ALL))
                .order_by(Team::name)
                .order_by(Team::id)
        })
        .first()
        .await?
        .map(|team| team.model.id);
    update!(User::query().filter(User::id.eq(user.id) & User::current_team_id.eq(left)) {
        current_team_id: next.unwrap_or(left)
    })
    .await?;
    Ok(next.is_some())
}
