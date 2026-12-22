//! Closes the hint about projects on the sites page, for one person in one team.

use laravel::db;
use laravel::prelude::*;

use crate::models::User;

pub async fn destroy(Authenticated(user): Authenticated<User>) -> laravel::Result<Redirect> {
    let now = laravel::now().timestamp();
    let (user_id, team_id) = (i64::try_from(user.id)?, i64::try_from(user.current_team_id)?);
    db::query!(
        "UPDATE team_user SET projects_hint_hidden_at = {now} WHERE user_id = {user_id} AND team_id = {team_id}"
    )
    .update()
    .await?;
    Ok(Redirect::back())
}
