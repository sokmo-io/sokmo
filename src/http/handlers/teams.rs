use std::collections::HashMap;

use laravel::db;
use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::model::{create, joined, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::validation::invalid;
use serde::Serialize;

use crate::http::handlers::overview;
use crate::models::{AuditLog, Membership, Server, Site, SshKey, Team, TeamInvitation, TeamRole, User};
use crate::support::mail::mail_is_set_up;

#[derive(Serialize)]
struct Member {
    id: Uuid,
    name: String,
    /// Only for owners and admins.
    #[serde(skip_serializing_if = "Option::is_none")]
    email: Option<String>,
    role: TeamRole,
    last_active_at: Option<Timestamp>,
    is_you: bool,
    can_manage: bool,
    /// Servers where this person added an SSH key to root. Those keys stay when the person goes.
    root_servers: Vec<String>,
}

#[derive(Serialize)]
struct Invitation {
    id: Uuid,
    email: String,
    role: TeamRole,
    invited_by: String,
    expires_at: Timestamp,
    /// False once the person who invited may no longer give this role.
    backed: bool,
    can_manage: bool,
}

pub async fn show(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let team = Team::current(&user).await?;
    let people = team
        .users()
        .joined()
        .query(|users| users.order_by(User::name).order_by(User::id))
        .get()
        .await?;
    let role_of = |id: u64| {
        people
            .iter()
            .find(|person| person.model.id == id)
            .map(|person| person.join.role)
    };
    let mine = role_of(user.id).ok_or_else(|| laravel::abort(404))?;
    let owners = people
        .iter()
        .filter(|person| person.join.role == TeamRole::Owner)
        .count();

    let mut invitations = Vec::new();
    let mut unsynced_sites = Vec::new();
    let mut root_servers = HashMap::new();
    if mine.can_manage() {
        invitations = TeamInvitation::query()
            .filter(TeamInvitation::team_id.eq(team.id))
            .with(TeamInvitation::invited_by)
            .order_by(TeamInvitation::email)
            .get()
            .await?
            .into_iter()
            .map(|invitation| Invitation {
                id: invitation.public_id,
                invited_by: invitation.invited_by.name.clone(),
                backed: role_of(invitation.invited_by_id).is_some_and(|role| role.can_manage_role(invitation.role)),
                can_manage: mine.can_manage_role(invitation.role),
                role: invitation.role,
                expires_at: invitation.expires_at,
                email: invitation.email,
            })
            .collect();
        unsynced_sites = Site::query()
            .filter(Site::team_id.eq(team.id) & Site::ssh_keys_synced_version.lt(Site::ssh_keys_version))
            .order_by(Site::domain)
            .pluck(Site::domain)
            .await?;
        root_servers = root_key_servers(team.id, people.iter().map(|person| person.model.id).collect()).await?;
    }
    let members: Vec<_> = people
        .iter()
        .map(|person| Member {
            id: person.join.public_id,
            name: person.model.name.clone(),
            email: mine.can_manage().then(|| person.model.email.clone()),
            role: person.join.role,
            last_active_at: person.join.last_active_at,
            is_you: person.model.id == user.id,
            can_manage: mine.can_manage_role(person.join.role),
            root_servers: root_servers.remove(&person.model.id).unwrap_or_default(),
        })
        .collect();

    head::merge(Head::new().title("Team"));
    Ok(inertia::render(
        "Settings/Team",
        props! {
            members,
            invitations,
            unsynced_sites,
            can_invite => mine.can_manage(),
            grantable_roles => TeamRole::ALL.into_iter().filter(|role| mine.can_manage_role(*role)).collect::<Vec<_>>(),
            is_last_owner => mine == TeamRole::Owner && owners == 1,
            mail_ready => mail_is_set_up(),
        },
    ))
}

/// The team's servers whose root account has a key of one of these people, by person.
async fn root_key_servers(team_id: u64, people: Vec<u64>) -> laravel::Result<HashMap<u64, Vec<String>>> {
    let servers = Server::query()
        .filter(Server::team_id.eq(team_id))
        .order_by(Server::name)
        .get()
        .await?;
    let keys = SshKey::query().filter(SshKey::user_id.is_in(people)).get().await?;
    let mut found: HashMap<u64, Vec<String>> = HashMap::new();
    for server in &servers {
        let mut owners: Vec<_> = keys
            .iter()
            .filter(|key| server.has_root_key(None, &key.fingerprint))
            .map(|key| key.user_id)
            .chain(server.claimed_root_keys.iter().map(|claim| claim.user_id))
            .collect();
        owners.sort_unstable();
        owners.dedup();
        for owner in owners {
            found.entry(owner).or_default().push(server.name.clone());
        }
    }
    Ok(found)
}

pub mod missing {
    use super::*;

    /// The one page for someone who is in no team: start one, or sign out. Also for someone whose roles are all
    /// from a newer panel.
    pub async fn show(Authenticated(user): Authenticated<User>) -> laravel::Result<Response> {
        let teams = user.teams().joined().get().await?;
        if teams.iter().any(|team| team.join.role.can_view()) {
            return Ok(redirect!(overview::show).into_response());
        }
        let unknown_role = !teams.is_empty();
        head::merge(Head::new().title(if unknown_role {
            "Your role is unknown"
        } else {
            "You are not in a team"
        }));
        Ok(inertia::render("Auth/NoTeam", props! { unknown_role }).into_response())
    }
}

#[laravel::input]
#[validate(authenticated)]
pub struct NewTeam {
    #[validate(required, max_length(100))]
    pub name: String,
}

/// Creates a team with the user as its owner, and switches the user to it.
pub async fn store(
    history: laravel::inertia::Inertia,
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<NewTeam>,
) -> laravel::Result<Redirect> {
    let name = input.name.trim().to_owned();
    if name.is_empty() {
        invalid!(name => "Give the team a name.");
    }

    db::transaction(async |_| {
        let team = create!(Team { name: &name }).await?;
        user.teams()
            .attach((team.id, joined!(Membership { role: TeamRole::Owner })))
            .await?;
        let mut user = user.clone();
        update!(user {
            current_team_id: team.id
        })
        .await?;

        AuditLog::user(&user, "team.create", &team.name, "succeeded", None).await?;

        Ok(())
    })
    .await?;

    inertia::flash("success", format!("{name} is ready. Add a server to get started."))?;

    history.clear_history();
    Ok(redirect!(overview::show))
}
