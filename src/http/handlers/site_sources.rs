use crate::actions::site_domains;
use crate::models::{Server, SitePolicy, User};
use crate::services::{dns, github::GitHub};
use laravel::prelude::*;
use serde_json::{Value, json};

#[laravel::query]
pub struct Search {
    #[validate(max_length(200))]
    pub search: Option<String>,
    pub refresh: Option<bool>,
}

pub async fn index(
    Authenticated(user): Authenticated<User>,
    github: Inject<GitHub>,
    Query(query): Query<Search>,
) -> laravel::Result<Json<crate::services::github::Catalog>> {
    user.authorize(SitePolicy::create, ()).await?;
    Ok(Json(
        github
            .repositories(
                user.current_team_id,
                query.refresh.unwrap_or(false),
                query.search.as_deref().unwrap_or_default(),
            )
            .await?,
    ))
}

pub mod branches {
    use super::*;

    #[laravel::query]
    pub struct Repository {
        #[validate(required, max_length(200))]
        pub repository: String,
    }

    pub async fn index(
        Authenticated(user): Authenticated<User>,
        github: Inject<GitHub>,
        Query(query): Query<Repository>,
    ) -> laravel::Result<Json<Value>> {
        user.authorize(SitePolicy::create, ()).await?;
        let branches = github.branches(user.current_team_id, &query.repository).await?;
        Ok(Json(json!({ "branches":branches })))
    }
}

#[laravel::query]
pub struct Source {
    #[validate(required, max_length(200))]
    pub repository: String,
    #[validate(required, max_length(200))]
    pub branch: String,
    /// Of an app that is not at the top.
    #[validate(max_length(200))]
    pub folder: Option<String>,
}

pub async fn show(
    Authenticated(user): Authenticated<User>,
    github: Inject<GitHub>,
    Query(query): Query<Source>,
) -> laravel::Result<Json<crate::services::github::Detection>> {
    user.authorize(SitePolicy::create, ()).await?;
    Ok(Json(
        github
            .inspect(
                user.current_team_id,
                &query.repository,
                &query.branch,
                query.folder.as_deref(),
            )
            .await?,
    ))
}

pub mod records {
    use super::*;

    #[laravel::query]
    pub struct Domain {
        pub server_id: laravel::str::Uuid,
        #[transform(lowercase)]
        #[validate(
            required,
            max_length(253),
            regex(r"\A([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}\z")
        )]
        pub domain: String,
    }

    pub async fn show(
        Authenticated(user): Authenticated<User>,
        resolver: Inject<dyn dns::Resolver>,
        Query(query): Query<Domain>,
    ) -> laravel::Result<Json<dns::DnsStatus>> {
        user.authorize(SitePolicy::create, ()).await?;
        let server = Server::query()
            .filter(Server::team_id.eq(user.current_team_id) & Server::public_id.eq(query.server_id))
            .first_or_fail()
            .await?;
        Ok(Json(
            site_domains::dns_of(&query.domain, &server.public_addresses(), &*resolver).await?,
        ))
    }
}
