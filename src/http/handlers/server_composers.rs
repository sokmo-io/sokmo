//! The Composer of the builds on a server, on its Updates tab.

use laravel::inertia;
use laravel::prelude::*;
use serde::Serialize;

use crate::actions::server_composers::{self, Wanted};
use crate::models::{BuildsOn, Server, ServerPolicy, Site, User};

#[laravel::input]
#[validate(authorize(ServerPolicy::provision, route))]
pub struct NewComposer {
    /// `newest`, or the version from before.
    #[validate(required, max_length(32))]
    pub version: String,
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    server: Server,
    Valid(input): Valid<NewComposer>,
) -> laravel::Result<Redirect> {
    let wanted = match input.version.as_str() {
        "newest" => Wanted::Newest,
        version => Wanted::Before(version),
    };
    Box::pin(server_composers::change(&user, &server, wanted)).await?;
    inertia::flash("success", "Composer is being changed. Builds wait until it is done.")?;
    Ok(redirect!(super::servers::show, server.public_id, "updates"))
}

#[derive(Serialize)]
pub struct ComposerOfServer {
    version: String,
    before: Option<String>,
    newest: Option<String>,
    /// Who builds with it.
    sites: Vec<String>,
    changing: Option<String>,
    error: Option<String>,
}

impl ComposerOfServer {
    /// `None` before the first build on this server.
    pub async fn load(server_id: u64) -> laravel::Result<Option<Self>> {
        let Some(here) = server_composers::of(server_id).await? else {
            return Ok(None);
        };
        let sites = Site::query()
            .filter(Site::server_id.eq(server_id) & Site::builds_on.eq(BuildsOn::Server))
            .filter(Site::removing_at.is_null())
            .order_by(Site::name)
            .pluck(Site::name)
            .await?;
        Ok(Some(Self {
            version: here.version,
            before: here.before,
            newest: server_composers::newest().await,
            sites,
            changing: here.changing,
            error: here.error,
        }))
    }
}
