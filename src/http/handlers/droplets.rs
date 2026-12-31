//! Creating a server as a new droplet in the team's DigitalOcean account.

use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::actions::droplets::{self, NewDroplet, Said};
use crate::actions::server_pairs;
use crate::models::{
    DigitaloceanAccount, DigitaloceanAccountPolicy, Droplet, POSTGRES_DEFAULT, PostgresChoice, PostgresVersion, Server,
    ServerPair, ServerPolicy, ServerRole, User, WebServer,
};
use crate::services::digitalocean::{ApiError, Catalog, SCOPES};

#[derive(Serialize)]
struct AccountState {
    /// The end of the token, never the token.
    token_hint: Option<String>,
    token_changed_at: Timestamp,
}

/// The catalog, or why there is none.
#[derive(Serialize)]
struct Offer {
    catalog: Option<Catalog>,
    error: Option<&'static str>,
    /// A new token would help.
    token_problem: bool,
}

/// What a failed droplet was meant to be, to fill in the form again.
#[derive(Serialize)]
struct Again {
    server_id: Uuid,
    name: String,
    role: ServerRole,
    web_server: WebServer,
    postgres_version: i16,
    region: String,
    image: String,
    /// It is one of two servers that belong together, so its job and its region stay.
    paired: bool,
}

#[laravel::query]
pub struct Replacing {
    /// The failed server that the new droplet takes the place of.
    replaces: Option<Uuid>,
}

pub async fn create(
    Authenticated(user): Authenticated<User>,
    Query(replacing): Query<Replacing>,
) -> laravel::Result<Page> {
    user.authorize(DigitaloceanAccountPolicy::manage, ()).await?;
    let account = DigitaloceanAccount::for_team(user.current_team_id).await?;
    let again = match replacing.replaces {
        Some(id) => again(&user, id).await?,
        None => None,
    };

    head::merge(Head::new().title("Add a server"));

    Ok(inertia::render(
        "Servers/CreateDroplet",
        props! {
            account => account.as_ref().map(|account| AccountState {
                token_hint: account.token.hint(),
                token_changed_at: account.token_changed_at,
            }),
            scopes => SCOPES,
            attempt => laravel::str::uuid(),
            again,
            postgres_versions => PostgresChoice::offered(),
            postgres_default => POSTGRES_DEFAULT,
            pair_databases => server_pairs::choices(),
            missing_address => crate::actions::connect::missing_address(),
            if let Some(account) = account {
                offer => inertia::defer(async move || {
                    Ok::<_, laravel::Error>(match droplets::catalog(&account).await? {
                        Ok(catalog) => Offer { catalog: Some(catalog), error: None, token_problem: false },
                        Err(error) => Offer {
                            catalog: None,
                            error: Some(droplets::could_not_load(&error)),
                            token_problem: matches!(error, ApiError::Token | ApiError::Scopes),
                        },
                    })
                }),
            }
        },
    ))
}

async fn again(user: &User, server: Uuid) -> laravel::Result<Option<Again>> {
    let Some(server) = Server::query()
        .filter(Server::public_id.eq(server) & Server::team_id.eq(user.current_team_id))
        .first()
        .await?
    else {
        return Ok(None);
    };
    let paired = ServerPair::of(server.id).await?.is_some();
    Ok(Droplet::for_server(server.id).await?.map(|droplet| Again {
        paired,
        server_id: server.public_id,
        name: server.name,
        role: server.role,
        web_server: server.web_server,
        postgres_version: server.postgres_version,
        region: droplet.region,
        image: droplet.image,
    }))
}

#[laravel::input]
#[validate(authorize(DigitaloceanAccountPolicy::manage))]
pub struct Order {
    pub attempt: Uuid,
    #[validate(required, max_length(63), regex(r"\A[a-z0-9]([a-z0-9-]*[a-z0-9])?\z").message("Use lowercase letters, digits and dashes, like sg-prod-1."))]
    pub name: String,
    #[validate(required, max_length(40))]
    pub region: String,
    #[validate(required, max_length(100))]
    pub size: String,
    #[validate(required, max_length(100))]
    pub image: String,
    #[validate(required, max_length(30))]
    pub price_monthly: String,
    #[validate(not_one_of([ServerRole::Unknown]))]
    #[serde(default)]
    pub role: ServerRole,
    #[validate(not_one_of([WebServer::Unknown]))]
    #[serde(default = "WebServer::suggested")]
    pub web_server: WebServer,
    #[validate(PostgresVersion)]
    pub postgres_version: Option<i16>,
    pub project_id: Option<Uuid>,
    pub replaces: Option<Uuid>,
}

pub async fn store(Authenticated(user): Authenticated<User>, Valid(input): Valid<Order>) -> laravel::Result<Redirect> {
    let server = Box::pin(droplets::create(
        &user,
        NewDroplet {
            attempt: input.attempt,
            name: input.name,
            region: input.region,
            size: input.size,
            image: input.image,
            price_monthly: input.price_monthly,
            role: input.role,
            web_server: input.web_server,
            postgres_version: input.postgres_version.unwrap_or(POSTGRES_DEFAULT),
            project_id: input.project_id,
            replaces: input.replaces,
        },
    ))
    .await?;

    Ok(redirect!(super::servers::show, &server))
}

pub mod retries {
    use super::*;

    #[laravel::input]
    #[validate(authorize(ServerPolicy::provision, route))]
    pub struct Again {
        /// Whether the droplet that Sokmo found is not this server, so that it makes one.
        pub another: Option<bool>,
        /// The number of that droplet, as the page showed it.
        pub droplet: Option<i64>,
    }

    pub async fn store(
        server: Server,
        Authenticated(user): Authenticated<User>,
        Valid(input): Valid<Again>,
    ) -> laravel::Result<Redirect> {
        let said = input.another.map(|another| Said {
            droplet: input.droplet,
            another,
        });
        Box::pin(droplets::retry(&user, &server, said)).await?;

        // The page of the server, or the page of the project while it shows two servers on their way.
        Ok(Redirect::back())
    }
}
