use laravel::inertia;
use laravel::prelude::*;
use laravel::str::Uuid;

use crate::actions::tuning;
use crate::models::{Server, ServerPolicy, TuningDirection, User};

#[laravel::input]
#[validate(authorize(ServerPolicy::provision, route))]
pub struct NewTuning {
    #[validate(one_of([TuningDirection::Use, TuningDirection::Back]))]
    pub direction: TuningDirection,
    /// The ones that the page showed for it. No other site changes.
    #[validate(max_items(5000))]
    pub sites: Vec<Uuid>,
}

/// "Use the plan", or "Go back".
pub async fn store(
    Authenticated(user): Authenticated<User>,
    server: Server,
    Valid(input): Valid<NewTuning>,
) -> laravel::Result<Redirect> {
    Box::pin(tuning::start(&user, &server, input.direction, Some(&input.sites))).await?;
    let said = if input.direction == TuningDirection::Use {
        "Sokmo changes one site after the other."
    } else {
        "Sokmo brings the old addresses back."
    };
    inertia::flash("success", said)?;
    Ok(redirect!(super::servers::show, &server, "tuning"))
}
