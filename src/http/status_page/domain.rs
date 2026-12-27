//! What the panel shows about a page's own domain.

use std::net::IpAddr;

use laravel::cache;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::actions::certificates::{CertificateReason, OwnServer};
use crate::actions::status_domains::{self, Target};
use crate::models::{CloudflareList, DomainState, StatusPage};
use crate::services::dns::Resolver;

#[derive(Serialize)]
pub struct DomainView {
    name: String,
    state: DomainState,
    /// Where it pointed at the last check.
    addresses: Vec<IpAddr>,
    checked_at: Option<Timestamp>,
    https_since: Option<Timestamp>,
    /// The DNS did not answer at the last check.
    unanswered: bool,
    /// Visitors use it now.
    live: bool,
    /// Why there is no certificate yet, as far as the panel's own server knows it.
    certificate: Option<CertificateReason>,
}

impl DomainView {
    pub async fn new(page: &StatusPage) -> laravel::Result<Option<Self>> {
        let Some(name) = page.domain.clone() else {
            return Ok(None);
        };
        let waits = page.published && page.domain_state == DomainState::Ready && page.domain_live_at.is_none();
        Ok(Some(Self {
            certificate: if waits {
                no_certificate(&name, &page.domain_addresses.0).await?
            } else {
                None
            },
            name,
            state: page.domain_state,
            addresses: page.domain_addresses.0.clone(),
            checked_at: page.domain_checked_at,
            https_since: page.domain_https_since,
            unanswered: page.domain_unanswered_at.is_some(),
            live: page.own_address().is_some(),
        }))
    }
}

async fn no_certificate(name: &str, found: &[IpAddr]) -> laravel::Result<Option<CertificateReason>> {
    let Some(known) = laravel::resolve::<OwnServer>().await?.why(name).await else {
        return Ok(None);
    };
    let cloudflare = CloudflareList::current().await?.list();
    Ok(CertificateReason::new(
        known,
        &target().await?.known(),
        found,
        &cloudflare,
    ))
}

/// What a DNS record has to name to reach this panel.
#[derive(Serialize)]
pub struct Record {
    host: Option<String>,
    addresses: Vec<IpAddr>,
    /// Where the domain led at the last check that is not this panel.
    wrong: Vec<IpAddr>,
}

/// `found` is where the domain pointed at the last check.
pub async fn record(found: Vec<IpAddr>) -> laravel::Result<Record> {
    let target = target().await?;
    Ok(Record {
        wrong: target
            .known()
            .wrong(&found)
            .into_iter()
            .map(|record| record.address)
            .collect(),
        host: target.host,
        addresses: target.addresses,
    })
}

async fn target() -> laravel::Result<Target> {
    const KEY: &str = "status-page-record";
    let store = cache::store("memory")?;
    if let Some(kept) = store.get::<Target>(KEY).await? {
        return Ok(kept);
    }
    let dns = laravel::resolve::<dyn Resolver>().await?;
    let Some(target) = status_domains::target(&*dns).await else {
        return Ok(Target::default());
    };
    store.put(KEY, &target, 5.minutes()).await?;
    Ok(target)
}
