use laravel::inertia::Props;
use laravel::prelude::*;
use laravel::str::Uuid;

use crate::actions::local_server;
use crate::models::User;

pub(super) async fn add_choice(props: &mut Props, user: &User) -> laravel::Result<()> {
    if let Some(choice) = local_server::choice(user).await? {
        props.insert("local_server", choice);
    }
    Ok(())
}

/// Where a person goes on after the start. Without one it is the page of the server.
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
enum Next {
    /// The page of the new site, with the address and the project that it was opened with.
    Here,
    /// The first site, for somebody who came from **Add a server**.
    Site,
}

#[laravel::input]
#[validate(authenticated)]
pub struct Begin {
    next: Option<Next>,
    /// The project that **Add a server** was opened with. The form of the site chooses it again.
    project: Option<Uuid>,
}

pub async fn store(Authenticated(user): Authenticated<User>, Valid(input): Valid<Begin>) -> laravel::Result<Redirect> {
    let server = Box::pin(local_server::start(&user)).await?;
    Ok(match input.next {
        Some(Next::Here) => Redirect::back(),
        Some(Next::Site) => match input.project {
            Some(project) => Redirect::to(format!("/sites/create?project={project}")),
            None => redirect!(super::sites::create),
        },
        None => redirect!(super::servers::show, server),
    })
}
