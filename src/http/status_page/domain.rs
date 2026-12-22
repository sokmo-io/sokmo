//! What the panel shows about a page's own domain.

use std::net::IpAddr;

use laravel::cache;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::actions::status_domains;
use crate::models::{DomainState, StatusPage};
use crate::services::dns::Resolver;

#[derive(Serialize)]
pub struct DomainView {
    name: String,
    state: DomainState,
    /// Where it pointed at the last check.
    addresses: Vec<IpAddr>,
    checked_at: Option<Timestamp>,
    https_since: Option<Timestamp>,
    /// Visitors use it now.
    live: bool,
}

impl DomainView {
    pub fn new(page: &StatusPage) -> Option<Self> {
        Some(Self {
            name: page.domain.clone()?,
            state: page.domain_state,
            addresses: page.domain_addresses.0.clone(),
            checked_at: page.domain_checked_at,
            https_since: page.domain_https_since,
            live: page.own_address().is_some(),
        })
    }
}

/// What a DNS record has to name to reach this panel.
#[derive(Clone, Serialize, Deserialize)]
pub struct Record {
    host: Option<String>,
    addresses: Vec<IpAddr>,
}

pub async fn record() -> laravel::Result<Record> {
    const KEY: &str = "status-page-record";
    let store = cache::store("memory")?;
    if let Some(kept) = store.get::<Record>(KEY).await? {
        return Ok(kept);
    }
    let dns = laravel::resolve::<dyn Resolver>().await?;
    let Some(target) = status_domains::target(&*dns).await else {
        return Ok(Record {
            host: None,
            addresses: Vec::new(),
        });
    };
    let record = Record {
        host: target.host,
        addresses: target.addresses,
    };
    store.put(KEY, &record, 5.minutes()).await?;
    Ok(record)
}
