use laravel::inertia::Props;
use laravel::prelude::*;

use crate::actions::local_server;
use crate::models::User;

pub(super) async fn add_choice(props: &mut Props, user: &User) -> laravel::Result<()> {
    if let Some(choice) = local_server::choice(user).await? {
        props.insert("local_server", choice);
    }
    Ok(())
}

#[laravel::input]
#[validate(authenticated)]
pub struct Begin {
    /// Back to the page of the new site, with the address and the project that it was opened with.
    #[serde(default)]
    back: bool,
}

pub async fn store(Authenticated(user): Authenticated<User>, Valid(input): Valid<Begin>) -> laravel::Result<Redirect> {
    let server = Box::pin(local_server::start(&user)).await?;
    Ok(if input.back {
        Redirect::back()
    } else {
        redirect!(super::servers::show, server)
    })
}
