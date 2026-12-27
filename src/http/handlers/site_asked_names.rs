//! What the example file of an app asks for and its site does not have. Only names, never a value.

use std::collections::HashSet;

use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::{Site, SitePolicy, User};
use crate::services::github::GitHub;

/// How many names the page shows before it counts the rest.
const SHOWN: usize = 8;

/// `names` is nothing when the branch has no example file that Sokmo can read.
pub async fn index(
    Authenticated(user): Authenticated<User>,
    site: Site,
    github: Inject<GitHub>,
) -> laravel::Result<Json<Value>> {
    user.authorize(SitePolicy::update, &site).await?;
    let Some(mut names) = github.asked_names(&site).await? else {
        return Ok(Json(json!({ "names": null, "more": 0 })));
    };
    let here: HashSet<_> = site.environment_keys().into_iter().collect();
    names.retain(|name| can_be_saved(name) && !here.contains(name));
    let more = names.len().saturating_sub(SHOWN);
    names.truncate(SHOWN);
    Ok(Json(json!({ "names": names, "more": more })))
}

/// As the form for one key wants it.
fn can_be_saved(name: &str) -> bool {
    let capital = |byte: u8| byte.is_ascii_uppercase() || byte == b'_';
    name.bytes().next().is_some_and(capital) && name.bytes().all(|byte| capital(byte) || byte.is_ascii_digit())
}
