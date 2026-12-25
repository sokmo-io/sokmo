use std::net::IpAddr;

use laravel::model::model;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

/// Sokmo's request for one droplet, recorded before DigitalOcean is asked. Its server connects
/// like any other, with the one-time install command.
#[model]
pub struct Droplet {
    pub id: u64,
    /// Part of the droplet's tag, so Sokmo finds it again when an answer got lost.
    #[default]
    pub public_id: Uuid,
    pub team_id: u64,
    pub server_id: u64,
    pub user_id: Option<u64>,
    /// The form this came from: pressing twice finds the first droplet.
    pub attempt: Uuid,
    #[default]
    pub state: DropletState,
    pub problem: Option<DropletProblem>,
    /// DigitalOcean's own reason, when it is safe to show.
    pub detail: Option<String>,
    pub region: String,
    pub region_name: String,
    pub size: String,
    pub image: String,
    /// US dollars, exactly as the API gave it.
    pub price_monthly: String,
    /// A request was sent and nobody knows yet whether it made a droplet.
    #[default]
    pub maybe_created: bool,
    /// The droplet's ID at DigitalOcean. With [`DropletProblem::Similar`] it only looks like this one.
    pub droplet_id: Option<i64>,
    pub ip_address: Option<IpAddr>,
    /// The private network that Sokmo asks for. Without one, DigitalOcean takes the region's own.
    pub network_id: Option<String>,
    /// The network that the droplet is in, as DigitalOcean says.
    pub joined_network_id: Option<String>,
    pub sent_at: Option<Timestamp>,
    /// When DigitalOcean named the droplet.
    pub made_at: Option<Timestamp>,
    pub active_at: Option<Timestamp>,
    /// Someone is talking to DigitalOcean about this droplet until then.
    pub claimed_until: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum DropletState {
    #[default]
    Queued,
    /// Trying again: looking for a droplet from the last request first.
    Checking,
    /// The request was sent, and the answer has not come or got lost.
    Asking,
    /// DigitalOcean made the droplet, and it is starting.
    Created,
    /// It runs and has an address. Its server reports next.
    Active,
    Failed,
}

impl DropletState {
    pub const LIVE: [Self; 4] = [Self::Queued, Self::Checking, Self::Asking, Self::Created];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum DropletProblem {
    NoAccount,
    Token,
    Scopes,
    Limit,
    Size,
    Refused,
    Busy,
    Unanswered,
    /// There is a droplet like the one that was asked for, and Sokmo cannot tell whether it is that one.
    Similar,
    TokenChanged,
    Gone,
    Panel,
}

impl DropletProblem {
    /// What went wrong and what to do, for the server page.
    pub fn message(self) -> &'static str {
        match self {
            Self::NoAccount => "The DigitalOcean account was removed from Sokmo. Connect it again, then try again.",
            Self::Token => {
                "DigitalOcean did not accept the token. It may be deleted or expired. Replace the token, then try again."
            }
            Self::Scopes => {
                "The token may not create droplets. Make a new token with every scope in the list, replace it, then try again."
            }
            Self::Limit => {
                "The DigitalOcean account can’t have another droplet right now: it reached its droplet limit or has a billing problem. Fix that at DigitalOcean, then try again."
            }
            Self::Size => "This size is sold out in this region. Pick another size or region.",
            Self::Refused => "DigitalOcean refused to create this droplet. Pick other settings, or try again.",
            Self::Busy => "DigitalOcean asked Sokmo to slow down. Wait a few minutes, then try again.",
            Self::Unanswered => {
                "DigitalOcean did not say whether it made the droplet, and Sokmo can’t find it. Trying again looks for it once more before it creates one."
            }
            Self::Similar => {
                "DigitalOcean has a droplet with the name, size and region of this one, but Sokmo can’t tell whether it made it: its tags or its age are not what Sokmo expects. Look at it at DigitalOcean first. If it is this server, Sokmo goes on with it. If not, Sokmo creates another droplet, which costs money too."
            }
            Self::TokenChanged => {
                "The token changed after Sokmo asked for this droplet, and the new token does not show it. Save a token of the DigitalOcean account you used first, then try again. If that account has no droplet with the tag shown here, remove this server and create a new one."
            }
            Self::Gone => {
                "The droplet was deleted at DigitalOcean before it was ready. Trying again creates a new one."
            }
            Self::Panel => {
                "Sokmo could not make the one-time connect address. Check that APP_URL is the panel’s HTTPS address and that whoever started this may still add servers, then try again."
            }
        }
    }
}

impl DropletProblem {
    /// Whether it takes a new token at DigitalOcean to go on.
    pub fn needs_token(self) -> bool {
        matches!(self, Self::NoAccount | Self::Token | Self::Scopes | Self::TokenChanged)
    }
}

impl Droplet {
    /// What the tag of each droplet begins with. The ID of its order comes after that.
    pub const TAG: &str = "sokmo-";

    /// Why DigitalOcean refused the token that the team saved at `since`, or `None` when it worked last
    /// time or nobody used it yet.
    pub async fn token_problem(team_id: u64, since: Timestamp) -> laravel::Result<Option<&'static str>> {
        let last = Self::query()
            .filter(Self::team_id.eq(team_id) & Self::updated_at.gt(since))
            .order_by(Self::updated_at.desc())
            .first()
            .await?;
        Ok(last
            .and_then(|droplet| droplet.problem)
            .filter(|problem| matches!(problem, DropletProblem::Token | DropletProblem::Scopes))
            .map(DropletProblem::message))
    }

    pub async fn for_server(server_id: u64) -> laravel::Result<Option<Self>> {
        Self::first_where(Self::server_id.eq(server_id)).await
    }

    /// DigitalOcean allows letters, digits, `:`, `-` and `_` in a tag.
    pub fn tag(&self) -> String {
        format!("{}{}", Self::TAG, self.public_id)
    }

    /// Whether DigitalOcean named the droplet of this request.
    pub fn is_named(&self) -> bool {
        self.droplet_id.is_some() && self.problem != Some(DropletProblem::Similar)
    }

    /// The number of the droplet that only looks like this server, while Sokmo asks a person about it.
    pub fn similar(&self) -> Option<i64> {
        self.droplet_id
            .filter(|_| self.problem == Some(DropletProblem::Similar))
    }

    /// Whether a request is on its way, so nothing may forget this droplet yet. This ends on its own:
    /// see `droplets::advance`.
    pub fn is_unsettled(&self) -> bool {
        matches!(
            self.state,
            DropletState::Queued | DropletState::Checking | DropletState::Asking
        )
    }

    /// Whether removing the server leaves a droplet that costs money.
    pub fn may_still_run(&self) -> bool {
        self.droplet_id.is_some() || self.maybe_created
    }

    /// The droplet's page in DigitalOcean's control panel, or the list while the ID is unknown.
    pub fn url(&self) -> String {
        match self.droplet_id {
            Some(id) => format!("https://cloud.digitalocean.com/droplets/{id}"),
            None => "https://cloud.digitalocean.com/droplets".to_owned(),
        }
    }
}
