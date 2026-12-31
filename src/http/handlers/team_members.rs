use laravel::inertia::{self, Inertia};
use laravel::prelude::*;
use laravel::str::Uuid;

use crate::actions::team_members;
use crate::http::handlers::{overview, teams};
use crate::models::{Team, TeamRole, User};

#[laravel::input]
#[validate(authenticated)]
pub struct NewRole {
    #[validate(one_of([TeamRole::Owner, TeamRole::Admin, TeamRole::Deployer, TeamRole::Viewer]))]
    pub role: TeamRole,
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    Params(member): Params<Uuid>,
    Valid(input): Valid<NewRole>,
) -> laravel::Result<Redirect> {
    let name = Box::pin(team_members::change_role(
        &user,
        user.current_team_id,
        member,
        input.role,
    ))
    .await?;
    inertia::flash("success", format!("{name} is now {}.", input.role.with_article()))?;
    Ok(redirect!(teams::show))
}

pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    Params(member): Params<Uuid>,
) -> laravel::Result<Redirect> {
    let removed = Box::pin(team_members::remove(&user, user.current_team_id, member)).await?;
    let keys = match removed.sites {
        0 => String::new(),
        1 => " Sokmo is taking their SSH keys off 1 site now.".to_owned(),
        sites => format!(" Sokmo is taking their SSH keys off {sites} sites now."),
    };
    inertia::flash("success", format!("{} is no longer in the team.{keys}", removed.name))?;
    Ok(redirect!(teams::show))
}

pub mod own {
    use super::*;

    /// Leaves the current team.
    pub async fn destroy(history: Inertia, Authenticated(user): Authenticated<User>) -> laravel::Result<Redirect> {
        let team = Team::current(&user).await?;
        Box::pin(team_members::leave(&user, team.id)).await?;
        history.clear_history();
        inertia::flash("success", format!("You left {}.", team.name))?;
        // The Overview would only send them on, and the message would be lost on the way.
        Ok(if user.teams().exists().await? {
            redirect!(overview::show)
        } else {
            redirect!(teams::missing::show)
        })
    }
}
