use laravel::db;
use laravel::inertia;
use laravel::model::{create, joined, update};
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::http::handlers::overview;
use crate::models::{AuditLog, Membership, Team, TeamRole, User};

#[laravel::input]
#[validate(authenticated)]
pub struct NewTeam {
    #[validate(required, max_length(100))]
    pub name: String,
}

/// Creates a team with the user as its owner, and switches the user to it.
pub async fn store(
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

    Ok(redirect!(overview::show))
}
