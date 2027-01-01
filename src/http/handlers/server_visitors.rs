//! What visitors get who come to a server and to none of its sites.

use base64ct::{Base64, Encoding};
use laravel::http::UploadedFile;
use laravel::inertia;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;
use serde::Serialize;
use serde_json::{Value, json};

use crate::actions::server_visitors::{self, Arrival, Wish};
use crate::http::handlers::{servers, status};
use crate::models::{Server, ServerPolicy, ServerStatus, Site, User, VisitorAnswer, VisitorChoice, VisitorQuestion};
use crate::services::dns::Resolver;
use crate::services::remote::Remote;

/// The card in the settings of a server that has sites.
#[derive(Serialize)]
pub struct ServerVisitors {
    #[serde(skip_serializing_if = "Option::is_none")]
    refusal: Option<&'static str>,
    /// The agent version that the server still needs for this.
    #[serde(skip_serializing_if = "Option::is_none")]
    agent_needed: Option<String>,
    /// `None` where nobody has answered, and the web server does what it did before.
    address: Option<AnswerView>,
    domain: Option<AnswerView>,
    sites: Vec<SiteOption>,
}

#[derive(Serialize)]
struct AnswerView {
    answer: VisitorChoice,
    /// The server has not confirmed it yet.
    waiting: bool,
    site: Option<Uuid>,
    to: Option<String>,
    /// The owner's own page. `None` is the standard one.
    page: Option<OwnPageView>,
}

#[derive(Serialize)]
struct OwnPageView {
    title: String,
    text: String,
    logo: Option<String>,
}

/// A site that can answer.
#[derive(Serialize)]
pub struct SiteOption {
    pub id: Uuid,
    name: String,
    domain: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    favicon_url: Option<String>,
}

impl From<Site> for SiteOption {
    fn from(site: Site) -> Self {
        Self {
            favicon_url: site.favicon_url(),
            id: site.public_id,
            name: site.name,
            domain: site.domain,
        }
    }
}

impl ServerVisitors {
    /// `None` for a server without sites, and for one that is not set up.
    pub async fn of(server: &Server) -> laravel::Result<Option<Self>> {
        if server.known_status() != ServerStatus::Ready || !server.role.can_create_site() {
            return Ok(None);
        }
        let answers = VisitorAnswer::on(server.id).await?;
        let sites = Site::query()
            .filter(Site::server_id.eq(server.id))
            .with(Site::favicon_version)
            .get()
            .await?;
        let view = |question| {
            let answer = answers.iter().find(|answer| answer.question == question)?;
            let site = sites.iter().find(|site| Some(site.id) == answer.site_id);
            Some(AnswerView {
                // The server shows the standard page in place of a site that is gone.
                answer: match answer.answer {
                    VisitorChoice::Site if site.is_none() => VisitorChoice::Page,
                    answer => answer,
                },
                waiting: answer.applied_at.is_none(),
                site: site.map(|site| site.public_id),
                to: answer.address.clone(),
                page: answer.title.as_ref().map(|title| OwnPageView {
                    title: title.clone(),
                    text: answer.text.clone().unwrap_or_default(),
                    logo: answer.logo_version.clone(),
                }),
            })
        };
        Ok(Some(Self {
            refusal: (!answers.iter().all(VisitorAnswer::known)).then_some(VisitorAnswer::UPDATE),
            agent_needed: (server.agent_version.is_some() && !server_visitors::supported(server))
                .then(server_visitors::needed),
            address: view(VisitorQuestion::Address),
            domain: view(VisitorQuestion::Domain),
            sites: server_visitors::sites(server.id)
                .await?
                .into_iter()
                .map(SiteOption::from)
                .collect(),
        }))
    }
}

#[laravel::input]
#[validate(authorize(ServerPolicy::provision, route))]
pub struct Answers {
    pub address: Option<Wish>,
    pub domain: Option<Wish>,
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    server: Server,
    remote: Inject<dyn Remote>,
    dns: Inject<dyn Resolver>,
    Valid(input): Valid<Answers>,
) -> laravel::Result<Redirect> {
    let wishes = [
        (VisitorQuestion::Address, input.address),
        (VisitorQuestion::Domain, input.domain),
    ]
    .into_iter()
    .filter_map(|(question, wish)| Some((question, wish?)))
    .collect();
    match Box::pin(server_visitors::change(&user, &server, wishes, &*remote, &*dns)).await? {
        Arrival::Now => inertia::flash("success", "Visitors see it now.")?,
        Arrival::Later => inertia::flash(
            "info",
            "Saved, but the server did not answer. Sokmo sends it again by itself.",
        )?,
    }
    Ok(redirect!(servers::show, server.public_id, "settings"))
}

pub mod logos {
    //! The logo of an own page: what an upload will look like, and the saved ones.

    use super::*;

    #[laravel::input]
    #[validate(authorize(ServerPolicy::provision, route))]
    pub struct Upload {
        #[validate(
            required.message("Choose a picture."),
            max_kilobytes(1_024).message("Choose a picture of at most 1 MB."),
        )]
        file: UploadedFile,
    }

    /// Keeps nothing: the form sends the picture again when it is saved.
    pub async fn store(_server: Server, Valid(input): Valid<Upload>) -> laravel::Result<Json<Value>> {
        match server_visitors::logo(input.file.bytes().await?.to_vec()).await? {
            Ok((bytes, _)) => Ok(Json(json!({ "logo": Base64::encode_string(&bytes) }))),
            Err(why) => invalid!(file => why),
        }
    }

    #[derive(serde::Deserialize)]
    pub struct File {
        /// The logo's version with `.png`.
        file: String,
    }

    pub async fn show(
        Authenticated(user): Authenticated<User>,
        server: Server,
        Params(File { file }): Params<File>,
    ) -> laravel::Result<Response> {
        user.authorize(ServerPolicy::view, &server).await?;
        let version = file.strip_suffix(".png").or_abort(404)?;
        let logo = VisitorAnswer::query()
            .filter(VisitorAnswer::server_id.eq(server.id) & VisitorAnswer::logo_version.eq(version))
            .value(VisitorAnswer::logo)
            .await?
            .flatten()
            .or_abort(404)?;
        Ok(status::png(logo))
    }
}
