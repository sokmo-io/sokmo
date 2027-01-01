use crate::host::Host;
use anyhow::{Context, Result, ensure};
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::php::room::{database_cache, postgres_buffers, postgres_connections, sites_memory_beside};

// One name, because `configure` holds the lock of the server. Step 2 of the setup has its own.
const UNFINISHED_SWAP: &str = "/swapfile.sokmo.tmp";

pub struct Tuning {
    ram: u64,
    other: Option<DatabaseKind>,
    pub buffers: u64,
    pub cache: u64,
    pub work: u64,
    pub maintenance: u64,
    pub connections: u64,
    pub wal: u64,
    swap: u64,
}

impl Tuning {
    pub fn memory(host: &impl Host) -> Result<u64> {
        let memory = host.exec("/usr/bin/cat", &["/proc/meminfo"])?;
        let ram = memory
            .lines()
            .find_map(|line| line.strip_prefix("MemTotal:"))
            .and_then(|line| line.split_whitespace().next()?.parse::<u64>().ok())
            .context("Missing MemTotal")?
            / 1024;
        ensure!(ram > 0, "Invalid MemTotal");
        Ok(ram)
    }

    pub fn detect(host: &impl Host) -> Result<Self> {
        let ram = Self::memory(host)?;
        let disk = host.exec("/usr/bin/df", &["-B1", "--output=size", "/var/lib/postgresql"])?;
        Ok(
            Self::new(ram, disk.lines().last().context("Missing disk size")?.trim().parse()?)
                .beside(crate::database::there(host)?),
        )
    }

    /// PostgreSQL takes less when it shares the server with MySQL or MariaDB, and so do the sites.
    pub(super) fn beside(mut self, other: Option<DatabaseKind>) -> Self {
        self.other = other;
        self.buffers = database_cache(self.ram, other.is_some());
        self
    }

    pub(super) fn new(ram: u64, disk_bytes: u64) -> Self {
        // MemTotal excludes some kernel reservations. Use the nearest GiB for the tier,
        // but reserve memory for the OS from the actual amount available.
        let gb = (ram + 512) / 1024;
        let connections = postgres_connections(ram);
        let buffers = postgres_buffers(ram);
        let work_floor = match gb {
            0..=3 => 4,
            4..=7 => 8,
            _ => 16,
        };
        Self {
            ram,
            other: None,
            buffers,
            cache: ram / 2,
            work: (ram.saturating_sub(buffers) / (4 * connections)).max(work_floor),
            maintenance: (ram / 16).clamp(1, 1024),
            connections,
            wal: if gb >= 4 && disk_bytes >= 50_000_000_000 { 2 } else { 1 },
            swap: if (1500..3000).contains(&ram) { 1024 } else { 2048 },
        }
    }

    pub fn slice(&self, panel: bool) -> String {
        let (high, max) = sites_memory_beside(self.ram, self.other, panel);
        format!("[Slice]\nMemoryHigh={high}M\nMemoryMax={max}M\n")
    }

    pub fn sysctl(host: &impl Host) -> Result<()> {
        const POLICY: &str = "# Managed by Sokmo. Edits are overwritten on the next provision.\nvm.swappiness = 10\n";
        let path = "/etc/sysctl.d/60-sokmo-swap.conf";
        super::change(host, [(path, Some(POLICY))], || Ok(()))?;
        if host.exec("/usr/sbin/sysctl", &["-n", "vm.swappiness"])?.trim() != "10" {
            host.exec("/usr/sbin/sysctl", &["-p", path])?;
        }
        Ok(())
    }

    pub fn swap(&self, host: &impl Host) -> Result<()> {
        let active = host.exec("/usr/sbin/swapon", &["--show=NAME", "--noheadings"])?;
        let cleared = clear_unfinished_swap(host, &active);
        let on = self.turn_swap_on(host, &active);
        match (on, cleared) {
            // The file that stays may be what fills the disk.
            (Err(on), Err(cleared)) => anyhow::bail!("{on:#}. {cleared:#}"),
            (on, cleared) => on.and(cleared),
        }
    }

    fn turn_swap_on(&self, host: &impl Host, active: &str) -> Result<()> {
        if active.trim().is_empty() {
            if host.exists("/swapfile")? {
                let kind = host.exec("/usr/sbin/blkid", &["-o", "value", "-s", "TYPE", "/swapfile"])?;
                ensure!(kind.trim() == "swap", "Existing /swapfile is not swap");
            } else {
                ensure!(
                    !host.exists(UNFINISHED_SWAP)?,
                    "{UNFINISHED_SWAP} is in the way of a swap file. Remove it and run the setup again"
                );
                let free = host.exec("/usr/bin/df", &["-BM", "--output=avail", "/"])?;
                let available: u64 = free
                    .lines()
                    .last()
                    .context("Missing free space")?
                    .trim()
                    .trim_end_matches('M')
                    .parse()?;
                ensure!(
                    available >= self.swap + 2048,
                    "Not enough free space for swap and 2 GiB of headroom"
                );
                // Private from the first byte. An interrupted run leaves the final path free.
                host.exec(
                    "/usr/bin/dash",
                    &[
                        "-ec",
                        r#"tmp=$2
umask 077
(set -C; : > "$tmp")
trap 'rm -f "$tmp"' EXIT
fallocate -l "$1"M "$tmp" || dd if=/dev/zero of="$tmp" bs=1M count="$1" status=none
mkswap "$tmp"
mv -nT "$tmp" /swapfile"#,
                        "swap",
                        &self.swap.to_string(),
                        UNFINISHED_SWAP,
                    ],
                )?;
            }
            host.exec("/usr/sbin/swapon", &["/swapfile"])?;
        } else if !active.lines().any(|name| name.trim() == "/swapfile") {
            return Ok(());
        }
        let mut fstab = host.config("/etc/fstab")?.context("Missing fstab")?;
        if !fstab.lines().any(|line| {
            matches!(
                line.split_whitespace().collect::<Vec<_>>().as_slice(),
                ["/swapfile", _, "swap", ..]
            )
        }) {
            if !fstab.ends_with('\n') {
                fstab.push('\n');
            }
            fstab.push_str("/swapfile none swap sw 0 0\n");
            host.install("/etc/fstab", Some(&fstab))?;
        }
        Ok(())
    }
}

/// What a setup left behind that lost its power while it made the swap file.
fn clear_unfinished_swap(host: &impl Host, active: &str) -> Result<()> {
    let script = r#"export LC_ALL=C
tmp=$1
shift
for file in "$tmp" /swapfile.sokmo.????????; do
    case "${file#*.sokmo.}" in *[!a-zA-Z0-9]*) continue ;; esac
    for name do
        [ "$file" != "$name" ] || continue 2
    done
    [ ! -L "$file" ] && [ -f "$file" ] || continue
    [ "$(stat -c %u:%h "$file")" = 0:1 ] || continue
    rm -f "$file" || echo "$file"
done"#;
    let mut args = vec!["-ec", script, "swap-clean", UNFINISHED_SWAP];
    args.extend(active.lines().map(str::trim));
    let left = host.exec("/usr/bin/dash", &args)?;
    ensure!(
        left.trim().is_empty(),
        "Could not remove an unfinished swap file: {}. Remove it by hand",
        left.split_whitespace().collect::<Vec<_>>().join(", ")
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_and_disk_budgets() {
        for (ram, buffers, work, connections, max, swap) in [
            (1024, 128, 4, 100, 512, 2048),
            (2048, 256, 4, 100, 1408, 1024),
            (4096, 768, 8, 150, 2944, 2048),
            (8192, 2048, 16, 200, 5760, 2048),
        ] {
            let t = Tuning::new(ram, 50_000_000_000);
            assert_eq!(
                (t.buffers, t.cache, t.work, t.maintenance, t.connections, t.swap),
                (buffers, ram / 2, work, ram / 16, connections, swap)
            );
            assert_eq!(
                t.slice(false),
                format!("[Slice]\nMemoryHigh={}M\nMemoryMax={max}M\n", max * 9 / 10)
            );
            assert_eq!(t.wal, if ram >= 4096 { 2 } else { 1 });
            assert_eq!(Tuning::new(ram, 49_999_999_999).wal, 1);
        }
        assert_eq!(Tuning::new(65536, 0).maintenance, 1024);
        assert_eq!(Tuning::new(3900, 0).connections, 150);
        assert_eq!(Tuning::new(3000, 0).swap, 2048);
        assert!(Tuning::new(512, 0).slice(false).contains("MemoryMax=256M"));
    }
}
