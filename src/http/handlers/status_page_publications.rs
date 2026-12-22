use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::actions::status_pages;
use crate::http::status_page;
use crate::models::{StatusPage, StatusPagePolicy, StatusPageSite, User};

#[laravel::input]
#[validate(authorize(StatusPagePolicy::update, route))]
pub struct Publication {
    published: bool,
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    mut status_page: StatusPage,
    Valid(input): Valid<Publication>,
) -> laravel::Result<Redirect> {
    // Its sites can be deleted after it was made.
    if input.published
        && !StatusPageSite::query()
            .filter(StatusPageSite::status_page_id.eq(status_page.id))
            .exists()
            .await?
    {
        invalid!(published => "Add a site to the page first.");
    }
    status_pages::publish(&user, &mut status_page, input.published).await?;
    status_page::forget(&status_page.slug, status_page.domain.as_deref()).await?;
    let name = &status_page.name;
    inertia::flash(
        "success",
        if input.published {
            format!("{name} is public now.")
        } else {
            format!("{name} is no longer public.")
        },
    )?;
    Ok(Redirect::back())
}
