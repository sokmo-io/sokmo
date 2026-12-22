use laravel::inertia;
use laravel::prelude::*;

use super::incidents::forget_pages;
use crate::actions::incidents;
use crate::models::{IncidentNote, IncidentState, SiteIncident, SiteIncidentPolicy, User};

#[laravel::input]
#[validate(authorize(SiteIncidentPolicy::update, route))]
pub struct NewNote {
    state: IncidentState,
    #[validate(required, max_length(2000), label = "note")]
    body: String,
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    incident: SiteIncident,
    Valid(input): Valid<NewNote>,
) -> laravel::Result<Redirect> {
    incidents::add_note(&user, &incident, input.state, input.body.trim()).await?;
    forget_pages(&incident).await?;
    inertia::flash("success", "Added the note.")?;
    Ok(Redirect::back())
}

#[laravel::input]
#[validate(authorize(SiteIncidentPolicy::update, route))]
pub struct Correction {
    #[validate(required, max_length(2000), label = "note")]
    body: String,
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    incident: SiteIncident,
    note: IncidentNote,
    Valid(input): Valid<Correction>,
) -> laravel::Result<Redirect> {
    if note.incident_id != incident.id {
        return Err(laravel::abort(404));
    }
    incidents::edit_note(&user, &incident, note, input.body.trim()).await?;
    forget_pages(&incident).await?;
    inertia::flash("success", "Saved the note.")?;
    Ok(Redirect::back())
}
