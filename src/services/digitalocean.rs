//! The few DigitalOcean API calls that creating a droplet needs.
//!
//! No error here carries the token or the user data. `POST /v2/droplets` has no idempotency key, so
//! a request without a clear answer is [`ApiError::Unclear`] and must never be sent again blindly.

use std::cmp::Ordering;
use std::fmt;
use std::net::Ipv4Addr;

use laravel::config::app::Environment;
use laravel::http::client::{self, reqwest};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Number, Value, json};

use crate::config::sokmo::Sokmo;
use crate::models::{ApiToken, Droplet, DropletProblem};

/// A request makes its droplet at once, or not at all. A younger one is another request's.
const MADE_WITHIN_MINUTES: i64 = 10;

const API: &str = "https://api.digitalocean.com";
const PER_PAGE: usize = 200;
const MAX_PAGES: usize = 20;

/// Ubuntu releases Sokmo sets up, newest first, as `(slug, label)`. The same as `ops/provision`.
pub const IMAGES: [(&str, &str); 2] = [
    ("ubuntu-26-04-x64", "Ubuntu 26.04 LTS"),
    ("ubuntu-24-04-x64", "Ubuntu 24.04 LTS"),
];

/// Sokmo needs 1 GB of memory: the setup checks refuse less.
const MIN_MEMORY_MB: u32 = 1024;

/// The token's scopes: the first two do the work, and DigitalOcean asks for the rest with them.
pub const SCOPES: [&str; 10] = [
    "droplet:create",
    "tag:create",
    "actions:read",
    "droplet:read",
    "image:read",
    "regions:read",
    "sizes:read",
    "snapshot:read",
    "tag:read",
    "vpc:read",
];

/// One cheap read for each scope that can be checked without creating anything.
const PROBES: [(&str, &str); 5] = [
    ("regions:read", "/v2/regions"),
    ("sizes:read", "/v2/sizes"),
    ("image:read", "/v2/images"),
    ("droplet:read", "/v2/droplets"),
    ("tag:read", "/v2/tags"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiError {
    /// 401: the token is wrong, deleted or expired.
    Token,
    /// 403: the token has too few scopes.
    Scopes,
    /// 429.
    Busy,
    NotFound,
    /// Any other 4xx, with DigitalOcean's reason when it is safe to show.
    Refused(DropletProblem, Option<String>),
    /// No answer, a 5xx or one that makes no sense: the request may have worked.
    Unclear,
}

impl ApiError {
    pub fn problem(&self) -> DropletProblem {
        match self {
            Self::Token => DropletProblem::Token,
            Self::Scopes => DropletProblem::Scopes,
            Self::Busy => DropletProblem::Busy,
            Self::NotFound => DropletProblem::Refused,
            Self::Refused(problem, _) => *problem,
            Self::Unclear => DropletProblem::Unanswered,
        }
    }
}

/// What the form offers. Anything DigitalOcean calls unavailable is left out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Catalog {
    pub regions: Vec<RegionOption>,
    /// Cheapest first.
    pub sizes: Vec<SizeOption>,
    pub images: Vec<ImageOption>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RegionOption {
    pub slug: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SizeOption {
    pub slug: String,
    /// DigitalOcean's name for the family, such as `Basic`.
    pub family: String,
    pub memory_mb: u32,
    pub vcpus: u32,
    pub disk_gb: u32,
    /// US dollars, exactly as the API gives it. Text, so the browser sends back the same digits.
    pub price_monthly: String,
    pub regions: Vec<String>,
}

impl SizeOption {
    pub fn label(&self) -> String {
        format!("{} MB · {} vCPU · {} GB", self.memory_mb, self.vcpus, self.disk_gb)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageOption {
    pub slug: String,
    pub name: String,
}

#[derive(Deserialize)]
struct Region {
    slug: String,
    name: String,
    available: bool,
}

#[derive(Deserialize)]
struct Size {
    slug: String,
    memory: u32,
    vcpus: u32,
    disk: u32,
    price_monthly: Number,
    #[serde(default)]
    regions: Vec<String>,
    available: bool,
    #[serde(default)]
    description: String,
    gpu_info: Option<Value>,
}

#[derive(Deserialize)]
struct Image {
    slug: Option<String>,
}

#[derive(Deserialize)]
struct Vpc {
    id: String,
    region: String,
    #[serde(default)]
    default: bool,
}

/// A droplet as the API describes it, cut down to what Sokmo reads.
#[derive(Debug, Clone, Deserialize)]
pub struct RemoteDroplet {
    pub id: i64,
    pub status: String,
    #[serde(default)]
    networks: Networks,
    created_at: Option<String>,
    size_slug: Option<String>,
    region: Option<RemoteRegion>,
    #[serde(default)]
    tags: Vec<String>,
    /// The private network it is in.
    pub vpc_uuid: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct Networks {
    #[serde(default)]
    v4: Vec<NetworkV4>,
}

#[derive(Debug, Clone, Deserialize)]
struct NetworkV4 {
    ip_address: Ipv4Addr,
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Debug, Clone, Deserialize)]
struct RemoteRegion {
    slug: String,
}

/// What a search for the droplet of a request ends with.
#[derive(Debug)]
pub enum Search {
    /// The one that the request made.
    Ours(RemoteDroplet),
    /// It has the same name, place and size, but only a person can say whether the request made it.
    Alike(RemoteDroplet),
    Nothing,
}

impl RemoteDroplet {
    /// What tells it from another one with the same name, short enough for its column: DigitalOcean allows many
    /// long tags.
    pub fn described(&self) -> String {
        const MAX_CHARS: usize = 255;
        let made = self.created_at.as_deref().and_then(|at| at.parse::<Timestamp>().ok());
        let made = made.map_or_else(String::new, |at| {
            format!(", created on {}", at.strftime("%-d %b %Y at %H:%M UTC"))
        });
        let start = format!("droplet {}{made}", self.id);
        let with = |shown: usize| match (&self.tags[..shown], self.tags.len() - shown) {
            ([], 0) => format!("{start}, no tags"),
            ([], 1) => format!("{start}, 1 tag"),
            ([], more) => format!("{start}, {more} tags"),
            (tags, 0) => format!("{start}, tags: {}", tags.join(", ")),
            (tags, more) => format!("{start}, tags: {} and {more} more", tags.join(", ")),
        };
        (1..=self.tags.len())
            .rev()
            .map(with)
            .find(|text| text.chars().count() <= MAX_CHARS)
            .unwrap_or_else(|| with(0))
    }

    /// The public address, once the droplet runs.
    pub fn address(&self) -> Option<Ipv4Addr> {
        self.networks
            .v4
            .iter()
            .find(|network| self.status == "active" && network.kind == "public")
            .map(|network| network.ip_address)
    }
}

/// One droplet to create.
pub struct Request<'a> {
    pub name: &'a str,
    pub region: &'a str,
    pub size: &'a str,
    pub image: &'a str,
    pub tag: &'a str,
    pub user_data: &'a str,
    /// The private network to join. Without one, DigitalOcean takes the region's own.
    pub network: Option<&'a str>,
}

pub struct DigitalOcean<'a> {
    token: &'a ApiToken,
}

impl fmt::Debug for DigitalOcean<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DigitalOcean([redacted])")
    }
}

/// DigitalOcean, or a stand-in during local development. No other environment may send tokens elsewhere.
fn base(env: &Environment, stand_in: Option<&str>) -> String {
    let elsewhere = matches!(env, Environment::Local | Environment::Testing);
    stand_in
        .filter(|url| elsewhere && !url.is_empty())
        .unwrap_or(API)
        .to_owned()
}

impl<'a> DigitalOcean<'a> {
    pub fn new(token: &'a ApiToken) -> Self {
        Self { token }
    }

    /// `POST` with a body, `GET` without.
    async fn send(&self, path: &str, query: &[(&str, &str)], body: Option<&Value>) -> Result<Value, ApiError> {
        let config = laravel::config();
        let stand_in = config.section::<Sokmo>().digitalocean_api.as_deref();
        let url = format!("{}{path}", base(&config.app.env, stand_in));
        let mut request = match body {
            Some(body) => client::post(&url).json(body),
            None => client::get(&url).query(query),
        };
        request = request
            .token(&self.token.0)
            .header("User-Agent", "sokmo")
            .timeout(20.seconds())
            .redact_url()
            // A redirect must not take the token to another host.
            .configure_transport(|transport| transport.redirect(reqwest::redirect::Policy::none()));
        let Ok(response) = request.await else {
            return Err(ApiError::Unclear);
        };
        let status = response.status().as_u16();
        let answer = response.json::<Value>().ok();
        match status {
            200..=299 => answer.ok_or(ApiError::Unclear),
            401 => Err(ApiError::Token),
            403 => Err(ApiError::Scopes),
            404 => Err(ApiError::NotFound),
            429 => Err(ApiError::Busy),
            400..=499 => {
                let message = answer
                    .as_ref()
                    .and_then(|answer| answer["message"].as_str())
                    .unwrap_or_default();
                Err(ApiError::Refused(refusal(status, message), self.showable(message)))
            }
            _ => Err(ApiError::Unclear),
        }
    }

    /// DigitalOcean's reason, unless it repeats something secret or odd.
    fn showable(&self, message: &str) -> Option<String> {
        let plain = (1..=200).contains(&message.len())
            && message.bytes().all(|byte| byte == b' ' || byte.is_ascii_graphic())
            && !message.contains(&self.token.0)
            && !message.contains("/connect/");
        plain.then(|| message.to_owned())
    }

    /// Every item of a paginated list.
    async fn all<T: DeserializeOwned>(
        &self,
        path: &str,
        key: &str,
        filter: &[(&str, &str)],
    ) -> Result<Vec<T>, ApiError> {
        let mut items = Vec::new();
        for page in 1..=MAX_PAGES {
            let (page, per_page) = (page.to_string(), PER_PAGE.to_string());
            let mut query = filter.to_vec();
            query.extend([("per_page", per_page.as_str()), ("page", page.as_str())]);
            let mut answer = self.send(path, &query, None).await?;
            let rows: Vec<T> = serde_json::from_value(answer[key].take()).map_err(|_| ApiError::Unclear)?;
            let empty = rows.is_empty();
            items.extend(rows);
            if empty || !answer["links"]["pages"]["next"].is_string() {
                break;
            }
        }
        Ok(items)
    }

    /// The scopes this token lacks, of those that a read can show. `droplet:create` and `tag:create`
    /// only show when a droplet is created.
    pub async fn missing_scopes(&self) -> Result<Vec<&'static str>, ApiError> {
        let mut missing = Vec::new();
        for (scope, path) in PROBES {
            match self.send(path, &[("per_page", "1")], None).await {
                Ok(_) => {}
                Err(ApiError::Scopes) => missing.push(scope),
                Err(error) => return Err(error),
            }
        }
        Ok(missing)
    }

    pub async fn catalog(&self) -> Result<Catalog, ApiError> {
        let regions: Vec<Region> = self.all("/v2/regions", "regions", &[]).await?;
        let sizes: Vec<Size> = self.all("/v2/sizes", "sizes", &[]).await?;
        let images: Vec<Image> = self.all("/v2/images", "images", &[("type", "distribution")]).await?;
        Ok(catalog(regions, sizes, &images))
    }

    /// The private network that new droplets of a region join. An account has none in a region where it
    /// never had anything.
    pub async fn default_network(&self, region: &str) -> Result<Option<String>, ApiError> {
        let networks: Vec<Vpc> = self.all("/v2/vpcs", "vpcs", &[]).await?;
        let own = networks
            .into_iter()
            .find(|network| network.default && network.region == region);
        Ok(own.map(|network| network.id))
    }

    pub async fn create(&self, request: &Request<'_>) -> Result<RemoteDroplet, ApiError> {
        let mut body = json!({
            "name": request.name,
            "region": request.region,
            "size": request.size,
            "image": request.image,
            "tags": [request.tag],
            "user_data": request.user_data,
        });
        if let Some(network) = request.network {
            body["vpc_uuid"] = network.into();
        }
        let mut answer = self.send("/v2/droplets", &[], Some(&body)).await?;
        serde_json::from_value(answer["droplet"].take()).map_err(|_| ApiError::Unclear)
    }

    /// The droplet an earlier request made. Its tag is put on after it exists, so one that never got
    /// its tag is recognised by its name, place, size and age. A person can have changed the tags since,
    /// or made another one like it later.
    pub async fn find(&self, request: &Request<'_>, sent_at: Option<Timestamp>) -> Result<Search, ApiError> {
        let tagged: Vec<RemoteDroplet> = self
            .all("/v2/droplets", "droplets", &[("tag_name", request.tag)])
            .await?;
        if let Some(droplet) = tagged.into_iter().min_by_key(|droplet| droplet.id) {
            return Ok(Search::Ours(droplet));
        }
        let Some(sent_at) = sent_at else {
            return Ok(Search::Nothing);
        };
        let since = sent_at.minus(1.minutes());
        let until = sent_at.plus(MADE_WITHIN_MINUTES.minutes());
        let named: Vec<RemoteDroplet> = self.all("/v2/droplets", "droplets", &[("name", request.name)]).await?;
        // Whether it was made too late or has tags, so the surest one comes first.
        let alike = named.into_iter().filter_map(|droplet| {
            let made = droplet.created_at.as_deref()?.parse::<Timestamp>().ok()?;
            let same = droplet.size_slug.as_deref() == Some(request.size)
                && droplet.region.as_ref()?.slug == request.region
                && made >= since
                && !droplet.tags.iter().any(|tag| of_an_order(tag));
            same.then_some((made > until || !droplet.tags.is_empty(), droplet))
        });
        Ok(match alike.min_by_key(|(unsure, droplet)| (*unsure, droplet.id)) {
            Some((false, droplet)) => Search::Ours(droplet),
            Some((true, droplet)) => Search::Alike(droplet),
            None => Search::Nothing,
        })
    }

    pub async fn get(&self, id: i64) -> Result<RemoteDroplet, ApiError> {
        let mut answer = self.send(&format!("/v2/droplets/{id}"), &[], None).await?;
        serde_json::from_value(answer["droplet"].take()).map_err(|_| ApiError::Unclear)
    }
}

/// Whether Sokmo gave a droplet this tag, for one order. A person can use other tags that begin like it.
fn of_an_order(tag: &str) -> bool {
    tag.strip_prefix(Droplet::TAG)
        .is_some_and(|id| id.parse::<Uuid>().is_ok())
}

/// Sorts a refusal by its words: the API gives the same `id` for most of them, and its documentation
/// does not list them. Anything unknown stays `Refused` and shows DigitalOcean's own reason.
fn refusal(status: u16, message: &str) -> DropletProblem {
    let message = message.to_ascii_lowercase();
    let says = |words: &[&str]| words.iter().any(|word| message.contains(word));
    if status == 402 || says(&["limit", "billing", "payment", "credit", "balance"]) {
        DropletProblem::Limit
    } else if says(&["size", "region"]) && says(&["available", "restricted", "capacity", "sold out"]) {
        DropletProblem::Size
    } else {
        DropletProblem::Refused
    }
}

fn catalog(regions: Vec<Region>, sizes: Vec<Size>, images: &[Image]) -> Catalog {
    let mut regions: Vec<_> = regions.into_iter().filter(|region| region.available).collect();
    let mut sizes: Vec<_> = sizes
        .into_iter()
        .filter(|size| size.available && size.gpu_info.is_none() && size.memory >= MIN_MEMORY_MB)
        .map(|size| SizeOption {
            regions: size
                .regions
                .into_iter()
                .filter(|slug| regions.iter().any(|region| region.slug == *slug))
                .collect(),
            slug: size.slug,
            family: if size.description.is_empty() {
                "Other".to_owned()
            } else {
                size.description
            },
            memory_mb: size.memory,
            vcpus: size.vcpus,
            disk_gb: size.disk,
            price_monthly: size.price_monthly.to_string(),
        })
        .filter(|size| !size.regions.is_empty())
        .collect();
    sizes.sort_by(|a, b| {
        let price = |size: &SizeOption| size.price_monthly.parse().unwrap_or(f64::MAX);
        price(a)
            .partial_cmp(&price(b))
            .unwrap_or(Ordering::Equal)
            .then_with(|| (a.memory_mb, a.vcpus, &a.slug).cmp(&(b.memory_mb, b.vcpus, &b.slug)))
    });
    regions.retain(|region| sizes.iter().any(|size| size.regions.contains(&region.slug)));
    regions.sort_by(|a, b| a.name.cmp(&b.name));
    Catalog {
        regions: regions
            .into_iter()
            .map(|region| RegionOption {
                slug: region.slug,
                name: region.name,
            })
            .collect(),
        sizes,
        images: IMAGES
            .iter()
            .filter(|(slug, _)| images.iter().any(|image| image.slug.as_deref() == Some(slug)))
            .map(|(slug, name)| ImageOption {
                slug: (*slug).to_owned(),
                name: (*name).to_owned(),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_development_panel_talks_to_a_stand_in() {
        let stand_in = Some("http://127.0.0.1:9");
        assert_eq!(base(&Environment::Local, stand_in), "http://127.0.0.1:9");
        assert_eq!(base(&Environment::Testing, stand_in), "http://127.0.0.1:9");
        assert_eq!(base(&Environment::Production, stand_in), API);
        assert_eq!(base(&Environment::Local, None), API);
    }

    #[test]
    fn refusals_are_sorted_by_their_words() {
        for (status, message, problem) in [
            (
                422,
                "creating this/these droplet(s) will exceed your droplet limit",
                DropletProblem::Limit,
            ),
            (402, "", DropletProblem::Limit),
            (422, "Size is not available in this region.", DropletProblem::Size),
            (422, "Name is not valid.", DropletProblem::Refused),
            (400, "", DropletProblem::Refused),
        ] {
            assert_eq!(refusal(status, message), problem, "{message}");
        }
    }

    #[test]
    fn a_reason_that_repeats_a_secret_is_dropped() {
        let token = ApiToken("dop_v1_example".to_owned());
        let api = DigitalOcean::new(&token);
        assert_eq!(
            api.showable("Name is not valid.").as_deref(),
            Some("Name is not valid.")
        );
        for message in [
            "",
            "bad token dop_v1_example",
            "curl https://panel.test/connect/abc",
            "two\nlines",
            &"x".repeat(201),
        ] {
            assert_eq!(api.showable(message), None, "{message}");
        }
        assert!(!format!("{token:?} {api:?}").contains("dop_v1"));
    }
}
