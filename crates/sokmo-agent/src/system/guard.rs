use std::collections::BTreeSet;

use anyhow::{Context, Result};

use super::{CONFIGURED_STAMP, SYSTEMCTL, install_files};
use crate::{host::Host, registry::Record};

const NFT: &str = "/usr/sbin/nft";
pub(super) const RULES: &str = "/etc/sokmo-guard.nft";
pub(super) const UNIT: &str = "/etc/systemd/system/sokmo-guard.service";
const SERVICE: &str = "sokmo-guard.service";
const BOOT: &str = "[Unit]
Description=Block cloud instance metadata for Sokmo site accounts
DefaultDependencies=no
After=local-fs.target nftables.service ufw.service
Wants=network-pre.target
Before=network-pre.target sysinit.target

[Service]
Type=oneshot
ExecStart=/usr/sbin/nft -f /etc/sokmo-guard.nft

[Install]
WantedBy=sysinit.target
";

fn enabled(host: &impl Host) -> Result<bool> {
    Ok(host.run(SYSTEMCTL, &["is-enabled", SERVICE], &[], &[0, 1, 4])?.trim() == "enabled")
}

pub(super) fn installed(host: &impl Host) -> Result<bool> {
    let Some(saved) = host.config(RULES)? else {
        return Ok(false);
    };
    if host.config(UNIT)?.as_deref() != Some(BOOT) || !enabled(host)? {
        return Ok(false);
    }
    let table = host.exec(NFT, &["-n", "list", "table", "inet", "sokmo_guard"])?;
    Ok(table.contains("hook output")
        && table.contains("169.254.169.254")
        && table.contains("100.100.100.200")
        && table.contains("fd00:ec2::254")
        && table.matches("skuid @site_uids reject").count() == 2
        && members(&table) == members(&saved))
}

// The only named set in this table can be listed in any order and across several lines.
fn members(table: &str) -> BTreeSet<&str> {
    table
        .split_once("elements = {")
        .and_then(|(_, rest)| rest.split_once('}'))
        .map(|(uids, _)| uids.split(',').map(str::trim).collect())
        .unwrap_or_default()
}

fn rules<'a>(records: impl IntoIterator<Item = &'a Record>) -> String {
    let uids: BTreeSet<_> = records.into_iter().map(|r| r.uid).collect();
    let mut elements = String::new();
    if !uids.is_empty() {
        let list = uids.iter().map(u32::to_string).collect::<Vec<_>>().join(", ");
        elements = format!(" elements = {{ {list} }};");
    }
    format!(
        "# Managed by Sokmo.
destroy table inet sokmo_guard
table inet sokmo_guard {{
    set site_uids {{ type uid;{elements} }}
    chain output {{
        type filter hook output priority -1; policy accept;
        ip daddr {{ 169.254.169.254, 100.100.100.200 }} meta skuid @site_uids reject
        ip6 daddr fd00:ec2::254 meta skuid @site_uids reject
    }}
}}
"
    )
}

/// Site operations and configure hold the same lock. Keep removing UIDs until their processes are gone.
pub fn guard<'a>(host: &impl Host, records: impl IntoIterator<Item = &'a Record>) -> Result<()> {
    let result = apply(host, &rules(records));
    if result.is_err() {
        host.install(CONFIGURED_STAMP, None)?;
    }
    result.context("Failed to protect cloud instance metadata with nftables")
}

fn apply(host: &impl Host, rules: &str) -> Result<()> {
    host.check_directory("/etc/systemd/system")?;
    let unit_changed = host.config(UNIT)?.as_deref() != Some(BOOT);
    let mut reloaded = false;
    let result = install_files(host, [(UNIT, Some(BOOT)), (RULES, Some(rules))], |_| {
        host.exec(NFT, &["-c", "-f", RULES])?;
        if unit_changed {
            reloaded = true;
            host.exec(SYSTEMCTL, &["daemon-reload"])?;
        }
        let was_enabled = enabled(host)?;
        // Commit last, in one atomic batch, even on a rerun after a reboot or manual flush.
        let commit = || host.exec(NFT, &["-f", RULES]).map(|_| ());
        if was_enabled {
            return commit();
        }
        let result = host.exec(SYSTEMCTL, &["enable", SERVICE]).and_then(|_| commit());
        if let Err(error) = &result {
            host.exec(SYSTEMCTL, &["disable", SERVICE])
                .with_context(|| format!("Failed to undo enabling {SERVICE} after {error}"))?;
        }
        result
    });
    if let Err(error) = &result
        && reloaded
    {
        host.exec(SYSTEMCTL, &["daemon-reload"])
            .with_context(|| format!("Failed to reload restored {SERVICE} after {error}"))?;
    }
    result
}
