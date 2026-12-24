//! How visitors arrive at a site, for agents.

use sokmo_mcp::ArrivalWay;

use super::{Result, refused};
use crate::actions::site_arrival::{self, How, SiteArrival, Wish};
use crate::models::{Site, User};

fn way(how: How) -> ArrivalWay {
    match how {
        How::Direct => ArrivalWay::Direct,
        How::Cloudflare => ArrivalWay::Cloudflare,
        How::Proxies => ArrivalWay::Proxies,
    }
}

/// `site` has its server.
pub(super) fn of(site: &Site) -> sokmo_mcp::Arrival {
    let now = SiteArrival::of(site);
    sokmo_mcp::Arrival {
        how: way(now.how),
        suggested: now.suggested.map(way),
        note: site_arrival::private_note(&site.arrival),
        proxies: now.proxies.into_iter().map(|proxy| proxy.network).collect(),
    }
}

pub(super) async fn set(user: &User, site: &Site, input: sokmo_mcp::SetArrival) -> Result<sokmo_mcp::Arrival> {
    let wish = Wish {
        how: match input.how {
            ArrivalWay::Direct => How::Direct,
            ArrivalWay::Cloudflare => How::Cloudflare,
            ArrivalWay::Proxies => How::Proxies,
        },
        proxies: input.proxies.unwrap_or_default().into_iter().map(Some).collect(),
    };
    let arrival = wish.check().map_err(refused)?;
    let (saved, _) = site_arrival::save(user, site, arrival).await.map_err(refused)?;
    let mut now = site.clone();
    now.arrival = saved.arrival;
    Ok(of(&now))
}
