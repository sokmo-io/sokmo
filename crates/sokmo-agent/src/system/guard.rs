use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result};
use sokmo_engine::database::DatabaseKind;

use super::{CONFIGURED_STAMP, SYSTEMCTL, install_files};
use crate::{host::Host, registry::Record};

const NFT: &str = "/usr/sbin/nft";
pub(super) const RULES: &str = "/etc/sokmo-guard.nft";
pub(super) const UNIT: &str = "/etc/systemd/system/sokmo-guard.service";
const SERVICE: &str = "sokmo-guard.service";
const BOOT: &str = "[Unit]
Description=Restrict metadata and loopback access for Sokmo site accounts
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
    let uids = members(&saved);
    let live = loopback_ports(&table);
    Ok(table.contains("hook output")
        && table.contains("169.254.169.254")
        && table.contains("100.100.100.200")
        && table.contains("fd00:ec2::254")
        && table.matches("skuid @site_uids reject").count() == 2
        && members(&table) == uids
        && (table.contains("ct direction reply accept") || table.contains("ct direction 1 accept"))
        && live.len() == uids.len()
        && live == loopback_ports(&saved))
}

// nft may reorder or wrap anonymous port sets when it lists the live table.
fn loopback_ports(table: &str) -> BTreeMap<&str, BTreeSet<&str>> {
    table
        .split(r#"oifname "lo" "#)
        .skip(1)
        .filter_map(|rule| {
            let rule = rule.strip_prefix("meta ").unwrap_or(rule).strip_prefix("skuid ")?;
            let (uid, rest) = rule.split_once(" tcp dport != {")?;
            let (ports, verdict) = rest.split_once('}')?;
            verdict
                .trim_start()
                .starts_with("drop")
                .then(|| (uid, ports.split(',').map(str::trim).collect()))
        })
        .collect()
}

// The only named set in this table can be listed in any order and across several lines.
fn members(table: &str) -> BTreeSet<&str> {
    table
        .split_once("elements = {")
        .and_then(|(_, rest)| rest.split_once('}'))
        .map(|(uids, _)| uids.split(',').map(str::trim).collect())
        .unwrap_or_default()
}

fn rules<'a>(records: impl IntoIterator<Item = &'a Record>, other: Option<DatabaseKind>) -> String {
    let mut ports = BTreeMap::<u32, BTreeSet<u16>>::new();
    for record in records {
        ports
            .entry(record.uid)
            .or_insert_with(|| [53, 5432].into_iter().chain(other.map(DatabaseKind::port)).collect())
            .insert(record.site.port);
    }
    let mut elements = String::new();
    if !ports.is_empty() {
        let list = ports.keys().map(u32::to_string).collect::<Vec<_>>().join(", ");
        elements = format!(" elements = {{ {list} }};");
    }
    // Replies to Caddy have ephemeral destination ports. Apply the allowlist only after those pass.
    let mut loopback = String::new();
    for (uid, allowed) in ports {
        let list = allowed.iter().map(u16::to_string).collect::<Vec<_>>().join(", ");
        loopback.push_str(&format!(
            "        oifname \"lo\" meta skuid {uid} tcp dport != {{ {list} }} drop\n"
        ));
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
        oifname \"lo\" ct direction reply accept
{loopback}    }}
}}
"
    )
}

/// Site operations and configure hold the same lock. Keep removing UIDs until their processes are gone.
pub fn guard<'a>(host: &impl Host, records: impl IntoIterator<Item = &'a Record>) -> Result<()> {
    let result = crate::database::other(host).and_then(|other| apply(host, &rules(records, other)));
    if result.is_err() {
        host.install(CONFIGURED_STAMP, None)?;
    }
    result.context("Failed to restrict site access to metadata and loopback with nftables")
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
