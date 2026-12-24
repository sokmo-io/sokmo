use laravel::inertia;
use laravel::prelude::*;

use crate::actions::site_arrival::{self, Saved, Wish};
use crate::models::{Site, User};

/// Changes how visitors arrive at a site.
pub async fn update(
    Authenticated(user): Authenticated<User>,
    site: Site,
    Valid(wish): Valid<Wish>,
) -> laravel::Result<Redirect> {
    let arrival = wish.check()?;
    let note = site_arrival::private_note(&arrival);
    let (site, saved) = Box::pin(site_arrival::save(&user, &site, arrival)).await?;
    let (kind, words) = match saved {
        Saved::Same => ("success", "Visitors arrive this way already.".to_owned()),
        Saved::Later => ("success", "Saved. The setup of the site uses it.".to_owned()),
        Saved::Started => (
            "started",
            format!(
                "Saved. Updating {} on its server. This page shows when it is done.",
                site.domain
            ),
        ),
    };
    let words = [Some(words), note].into_iter().flatten().collect::<Vec<_>>().join(" ");
    inertia::flash(kind, words)?;
    Ok(redirect!(super::sites::show, &site, "settings"))
}
