use laravel::db;
use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::model::{create, joined, update};
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::http::handlers::overview;
use crate::models::{AuditLog, Membership, Team, TeamRole, User};

pub async fn show(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let members: Vec<_> = Team::current(&user)
        .await?
        .users()
        .joined()
        .query(|users| users.order_by(User::name).order_by(User::id))
        .get()
        .await?
        .into_iter()
        .map(|member| serde_json::json!({"name":member.model.name,"role":member.join.role}))
        .collect();
    head::merge(Head::new().title("Team"));
    Ok(inertia::render("Settings/Team", props! {members}))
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
            current_team_id: team.id,
            current_project_id: None::<u64>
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
