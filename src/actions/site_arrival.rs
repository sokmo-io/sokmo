//! How visitors arrive at a site: straight, through Cloudflare, or through proxies of the team's own. The
//! web server believes what a header says about the visitor only from there. See
//! `docs/decisions/0032-visitors-behind-a-proxy.md`.

use std::collections::BTreeMap;

use laravel::db::Json;
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::{InvalidInput, invalid};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sokmo_engine::arrival::{ARRIVAL_AGENT, Arrival, MAX_PROXIES, Network, NetworkError};

use super::server_visitors::agent_refusal;
use super::site_domains::{self, DomainCheck, Domains, Seen};
use crate::models::{AuditLog, Server, SetupStatus, Site, SitePolicy, User};
use crate::support::writes::boxed_transaction;

/// What stands in front of a server, as the addresses of a domain say it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Behind {
    Cloudflare,
    Other,
}

/// What the last look at each domain found. A domain that leads straight here is not in it.
pub type BehindOf = BTreeMap<String, Behind>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum How {
    Direct,
    Cloudflare,
    Proxies,
}

impl How {
    pub fn of(arrival: &Arrival) -> Self {
        match arrival {
            Arrival::Direct => Self::Direct,
            Arrival::Cloudflare => Self::Cloudflare,
            Arrival::Proxies(_) => Self::Proxies,
        }
    }

    /// For the Diary.
    fn words(self) -> &'static str {
        match self {
            Self::Direct => "straight",
            Self::Cloudflare => "through Cloudflare",
            Self::Proxies => "through own proxies",
        }
    }
}

/// How visitors should arrive, as a person or an agent asks for it.
#[laravel::input]
#[derive(Clone, Debug)]
#[validate(authorize(SitePolicy::update, route))]
pub struct Wish {
    pub how: How,
    /// For `proxies`: addresses and networks. A row that is still empty says nothing.
    #[serde(default)]
    pub proxies: Vec<Option<String>>,
}

impl Wish {
    /// Reads every row, so that all wrong ones are answered at once.
    pub fn check(&self) -> laravel::Result<Arrival> {
        match self.how {
            How::Direct => return Ok(Arrival::Direct),
            How::Cloudflare => return Ok(Arrival::Cloudflare),
            How::Proxies => {}
        }
        let rows = || {
            let rows = self.proxies.iter().enumerate();
            rows.filter_map(|(index, row)| Some((index, row.as_deref().map(str::trim)?)))
                .filter(|(_, row)| !row.is_empty())
        };
        if rows().count() > MAX_PROXIES {
            invalid!(proxies => format!("{}.", NetworkError::TooMany));
        }
        let mut errors = InvalidInput::default();
        let mut networks = Vec::new();
        for (index, row) in rows() {
            let read = Network::parse(row).and_then(|network| network.may_be_a_proxy().map(|()| network));
            match read {
                Ok(network) if networks.contains(&network) => {}
                Ok(network) => networks.push(network),
                Err(why) => {
                    errors.add(format!("proxies.{index}"), format!("{why}."));
                }
            }
        }
        if !errors.is_empty() {
            return Err(errors.into());
        }
        let arrival = Arrival::Proxies(networks);
        if let Err(why) = arrival.validate() {
            invalid!(proxies => format!("{why}."));
        }
        Ok(arrival)
    }
}

/// How saving ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Saved {
    /// The server has it already.
    Same,
    /// The next setup of the site takes it: its first one, or one that is on its way.
    Later,
    /// The server is being updated.
    Started,
}

pub async fn save(user: &User, site: &Site, arrival: Arrival) -> laravel::Result<(Site, Saved)> {
    // Boxed: the row of a site is large, and a debug build would overflow a worker's stack.
    Box::pin(boxed_transaction(async || {
        let (server, mut site) = site_domains::lock(site).await?;
        if site.removing() {
            invalid!(how => "This site is being removed.");
        }
        let same = site.arrival.0 == arrival;
        let waiting = site.setup_waiting_at.is_some();
        // Saved is not active: after a setup that failed, the same choice is one more try.
        if same && (waiting || site.setup_status != SetupStatus::Failed) {
            let there = !waiting && site.setup_status == SetupStatus::Ok;
            return Ok((site, if there { Saved::Same } else { Saved::Later }));
        }
        if let Some(reason) = refusal(&server).filter(|_| !arrival.is_direct()) {
            invalid!(how => reason);
        }
        if let Some(reason) = site_domains::busy_with(&server, &site).await? {
            invalid!(how => reason);
        }
        let (action, result, meta) = if same {
            ("site.setup", "queued", None)
        } else {
            let (from, to) = (How::of(&site.arrival.0), How::of(&arrival));
            let mut meta = json!({ "from": from.words(), "to": to.words() });
            if let Arrival::Proxies(networks) = &arrival {
                meta["proxies"] = networks.iter().map(Network::short).collect();
            }
            update!(site {
                arrival_reset: arrival.is_direct(),
                arrival: Json(arrival),
            })
            .await?;
            ("site.arrival", "succeeded", Some(meta))
        };
        AuditLog::for_team(user, site.team_id, action, &site.domain, result, meta).await?;
        let started = site.setup_status != SetupStatus::Pending;
        site_domains::apply_soon(&mut site).await?;
        Ok((site, if started { Saved::Started } else { Saved::Later }))
    }))
    .await
}

/// Why this server cannot do it.
pub fn refusal(server: &Server) -> Option<String> {
    agent_refusal(server, ARRIVAL_AGENT)
}

/// Said with every answer that has such a network: it is right only when nobody else is in it.
pub fn private_note(arrival: &Arrival) -> Option<String> {
    let Arrival::Proxies(networks) = arrival else {
        return None;
    };
    let private: Vec<_> = networks
        .iter()
        .filter(|network| network.is_private())
        .map(Network::short)
        .collect();
    match private.as_slice() {
        [] => None,
        [one] => Some(format!(
            "{one} is a private network: everything in it may say who a visitor is."
        )),
        more => Some(format!(
            "{} are private networks: everything in them may say who a visitor is.",
            more.join(", ")
        )),
    }
}

/// Keeps what the check of the domains found, for the page. When the DNS did not answer, what is known by
/// now stays, also in `checks`: another check can have seen more since `site` was read.
pub async fn remember(site: &Site, checks: &mut [DomainCheck]) -> laravel::Result<()> {
    let silent = checks.iter().any(|check| check.state == Seen::Unknown);
    let with = |known: &BehindOf| {
        let mut next = known.clone();
        for check in checks.iter().filter(|check| check.state != Seen::Unknown) {
            match check.behind {
                Some(behind) => next.insert(check.name.clone(), behind),
                None => next.remove(&check.name),
            };
        }
        next
    };
    if !silent && with(&site.behind) == site.behind.0 {
        return Ok(());
    }
    let known = boxed_transaction(async || {
        let mut site = Site::query().lock_for_update().find_or_fail(site.id).await?;
        let mut next = with(&site.behind);
        let domains = Domains::of(&site);
        next.retain(|name, _| *name == domains.main || domains.role(name).is_some());
        if next != site.behind.0 {
            update!(site { behind: Json(next) }).await?;
        }
        Ok::<_, laravel::Error>(site.behind.0)
    })
    .await?;
    for check in checks.iter_mut().filter(|check| check.state == Seen::Unknown) {
        check.behind = known.get(&check.name).copied();
    }
    Ok(())
}

#[derive(Debug, Serialize)]
pub struct Proxy {
    pub network: String,
    private: bool,
}

#[derive(Debug, Serialize)]
struct SeenDomain {
    name: String,
    main: bool,
    behind: Option<Behind>,
}

/// How visitors arrive, for the site's page.
#[derive(Debug, Serialize)]
pub struct SiteArrival {
    pub how: How,
    pub proxies: Vec<Proxy>,
    domains: Vec<SeenDomain>,
    pub suggested: Option<How>,
    /// Some domains are behind Cloudflare and others behind another proxy.
    mixed: bool,
    /// Why the server cannot do it.
    blocked: Option<String>,
}

impl SiteArrival {
    /// `site` has its server.
    pub fn of(site: &Site) -> Self {
        let others = Domains::of(site).others().into_iter().map(|(name, _)| name);
        let domains: Vec<_> = std::iter::once(site.domain.clone())
            .chain(others)
            .enumerate()
            .map(|(at, name)| SeenDomain {
                behind: site.behind.get(&name).copied(),
                main: at == 0,
                name,
            })
            .collect();
        let any = |behind| domains.iter().any(|domain| domain.behind == Some(behind));
        let mixed = any(Behind::Cloudflare) && any(Behind::Other);
        // Who comes straight keeps their address with every choice, so only what stands in front counts.
        let first = domains.first().and_then(|main| main.behind).filter(|_| mixed);
        let first = first.or_else(|| {
            [Behind::Cloudflare, Behind::Other]
                .into_iter()
                .find(|behind| any(*behind))
        });
        Self {
            how: How::of(&site.arrival.0),
            proxies: match &site.arrival.0 {
                Arrival::Proxies(networks) => networks
                    .iter()
                    .map(|network| Proxy {
                        network: network.short(),
                        private: network.is_private(),
                    })
                    .collect(),
                _ => Vec::new(),
            },
            suggested: first.map(|behind| match behind {
                Behind::Cloudflare => How::Cloudflare,
                Behind::Other => How::Proxies,
            }),
            mixed,
            blocked: refusal(&site.server),
            domains,
        }
    }
}
