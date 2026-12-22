//! What the form's page would look like to a visitor, from the same template as the real one.

use laravel::prelude::*;
use serde_json::{Value, json};

use crate::actions::status_pages::{self, SiteChoice};
use crate::actions::status_report::Report;
use crate::http::status_page;
use crate::models::{StatusPagePolicy, User};

#[laravel::input]
#[validate(authenticated)]
pub struct Sketch {
    #[validate(max_length(80))]
    name: Option<String>,
    #[validate(max_items(50))]
    sites: Vec<SiteChoice>,
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<Sketch>,
) -> laravel::Result<Json<Value>> {
    user.authorize(StatusPagePolicy::create, ()).await?;
    let listed = status_pages::listed(user.current_team_id, &input.sites).await?;
    let name = input.name.filter(|name| !name.trim().is_empty());
    let report = Report::build(name.as_deref().unwrap_or("Status").trim(), &listed).await?;
    Ok(Json(json!({ "html": status_page::render(&report, None, false)? })))
}
