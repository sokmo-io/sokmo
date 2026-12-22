//! Puts the first-run checklist away for one person in one team, and brings it back.

use laravel::db;
use laravel::inertia;
use laravel::prelude::*;

use crate::models::User;

#[laravel::input]
#[validate(authenticated)]
pub struct Visibility {
    hidden: bool,
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<Visibility>,
) -> laravel::Result<Redirect> {
    let hidden_at = input.hidden.then(|| laravel::now().timestamp());
    let (user_id, team_id) = (i64::try_from(user.id)?, i64::try_from(user.current_team_id)?);
    db::query!(
        "UPDATE team_user SET first_run_hidden_at = {hidden_at} WHERE user_id = {user_id} AND team_id = {team_id}"
    )
    .update()
    .await?;
    if input.hidden {
        inertia::flash("success", "Checklist hidden. Help, or More on a phone, brings it back.")?;
    }
    Ok(Redirect::back())
}
