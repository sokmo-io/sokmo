use crate::models::{Project, Team, User};
use laravel::model::update;
use laravel::prelude::*;
use laravel::str::Uuid;

#[laravel::input]
#[validate(authenticated)]
pub struct Selection {
    project_id: Option<Uuid>,
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<Selection>,
) -> laravel::Result<Redirect> {
    let team = Team::current(&user).await?;
    Box::pin(laravel::db::transaction(async |_| {
        let current_project_id = match input.project_id {
            Some(id) => Some(
                Project::for_team(team.id)
                    .filter(Project::public_id.eq(id))
                    .shared_lock()
                    .first_or_fail()
                    .await?
                    .id,
            ),
            None => None,
        };
        let mut current = User::query()
            .filter(User::id.eq(user.id) & User::current_team_id.eq(team.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        update!(current { current_project_id }).await?;
        Ok(())
    }))
    .await?;
    Ok(Redirect::back())
}
