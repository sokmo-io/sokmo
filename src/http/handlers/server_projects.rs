//! Moves one or more servers to another project.

use laravel::inertia;
use laravel::prelude::*;
use laravel::str::Uuid;

use crate::actions::projects::{self, Destination};
use crate::models::{ProjectPolicy, User};

#[laravel::input]
#[validate(authenticated)]
pub struct MoveServers {
    #[validate(min_items(1), max_items(1000))]
    servers: Vec<Uuid>,
    project_id: Option<Uuid>,
    /// The name of a new project, instead of `project_id`.
    #[validate(max_length(60))]
    project_name: Option<String>,
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<MoveServers>,
) -> laravel::Result<Redirect> {
    user.authorize(ProjectPolicy::create, ()).await?;
    let to = Destination {
        project_id: input.project_id,
        project_name: input.project_name,
    };
    let moved = Box::pin(projects::move_servers(&user, input.servers, to)).await?;
    inertia::flash("success", moved.message())?;
    Ok(Redirect::back())
}
