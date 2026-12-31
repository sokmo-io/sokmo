//! The companies whose servers people connect.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Where a server runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    /// A `DigitalOcean` droplet created by Sokmo.
    Digitalocean,
    /// A Hetzner Cloud server.
    Hetzner,
    /// An AWS EC2 instance.
    Aws,
    /// A Vultr server.
    Vultr,
    /// An Akamai (Linode) server.
    Akamai,
    /// A Google Cloud instance.
    Google,
    /// An UpCloud server.
    Upcloud,
    /// A Hostinger server.
    Hostinger,
    /// A Contabo server.
    Contabo,
    /// An OVHcloud server.
    Ovh,
    /// An Alibaba Cloud server.
    Alibaba,
    /// A server the team brought itself.
    Custom,
    #[serde(untagged)]
    Unknown(String),
}
