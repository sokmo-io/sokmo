//! What the form's page would look like to a visitor, from the same template as the real one.

use laravel::prelude::*;
use serde_json::{Value, json};

use crate::actions::status_colour::{Brand, Colour};
use crate::actions::status_pages::{self, Look, SiteChoice};
use crate::actions::status_report::Report;
use crate::http::status_page::{self, Picture};
use crate::models::{ImageKind, StatusPagePolicy, User};

#[laravel::input]
#[validate(authenticated)]
pub struct Sketch {
    #[validate(max_length(80))]
    name: Option<String>,
    #[validate(max_items(50))]
    sites: Vec<SiteChoice>,
    look: Look,
    /// The form has the pictures themselves; the page only needs their shape.
    #[serde(default)]
    #[validate(max_items(3))]
    images: Vec<Shape>,
}

#[laravel::input]
pub struct Shape {
    kind: ImageKind,
    #[validate(between(1, 1000))]
    width: i32,
    #[validate(between(1, 1000))]
    height: i32,
    clear_on_light: bool,
    clear_on_dark: bool,
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<Sketch>,
) -> laravel::Result<Json<Value>> {
    user.authorize(StatusPagePolicy::create, ()).await?;
    let listed = status_pages::listed(user.current_team_id, &input.sites).await?;
    let name = input.name.filter(|name| !name.trim().is_empty());
    let report = Report::build(name.as_deref().unwrap_or("Status").trim(), &listed).await?;
    let pictures: Vec<Picture> = input
        .images
        .into_iter()
        .map(|image| Picture {
            kind: image.kind,
            src: None,
            version: String::new(),
            width: image.width,
            height: image.height,
            clear_on_light: image.clear_on_light,
            clear_on_dark: image.clear_on_dark,
        })
        .collect();
    let note = input
        .look
        .accent
        .as_deref()
        .and_then(Colour::parse)
        .and_then(|accent| Brand::new(accent).note());
    Ok(Json(json!({
        "html": status_page::preview(&report, &input.look, &pictures)?,
        "colour_note": note,
    })))
}
