//! What a deploy runs inside a release of a PHP site: as the site's user, in the sandbox of its
//! services, and nothing but the fixed list in [`ReleaseTask`].

use std::time::Duration;

use anyhow::{Context, Result, ensure};
use sokmo_engine::laravel_php::{MIGRATE_CONFIG, ReleaseTask, VIEWS};
use sokmo_engine::php::extensions::VARIABLE;
use sokmo_engine::target::parse_release_folder;
use sokmo_engine::{SiteFiles, SiteTarget, agent::CURRENT};

use crate::SYSTEMCTL;
use crate::host::Host;

/// One at a time for each site: systemd refuses a second unit with this name.
pub fn unit(site: &SiteTarget) -> String {
    site.artisan_unit()
}

pub fn runs(host: &impl Host, site: &SiteTarget) -> Result<bool> {
    let state = host.run(SYSTEMCTL, &["is-active", &unit(site)], &[], &[0, 3, 4])?;
    Ok(!matches!(state.trim(), "inactive" | "failed" | "unknown"))
}

/// The folder name of the release that `current` points at. Only the site's user may resolve paths
/// below its home.
pub fn live(host: &impl Host, site: &SiteTarget) -> Result<Option<String>> {
    let live = host.run(
        "/usr/sbin/runuser",
        &[
            "-u",
            &site.user,
            "--",
            "/usr/bin/readlink",
            "--",
            &format!("{}/{CURRENT}", site.base_dir),
        ],
        &[],
        &[0, 1],
    )?;
    if live.is_empty() {
        return Ok(None);
    }
    let folder = live
        .trim_end()
        .strip_prefix("releases/")
        .context("current does not point at a release")?;
    parse_release_folder(folder)?;
    Ok(Some(folder.into()))
}

/// For a sleeping site, where nobody would see that one of these had nothing to work with.
pub fn require_ready(host: &impl Host, site: &SiteTarget, folder: &str, task: &str) -> Result<()> {
    if !matches!(
        ReleaseTask::parse(task),
        Some(ReleaseTask::Optimize | ReleaseTask::Link)
    ) {
        return Ok(());
    }
    ensure!(
        folder != CURRENT || live(host, site)?.is_some(),
        "The site has no release yet."
    );
    // Only the site user may resolve paths below its home.
    let file = format!("{}/shared/.env", site.base_dir);
    let look = ["-u", &site.user, "--", "/usr/bin/test", "-f", &file];
    host.exec("/usr/sbin/runuser", &look)
        .context("The site has no shared/.env file yet.")?;
    Ok(())
}

/// How long systemd lets a command run that somebody wrote.
pub const OWN_LIMIT: Duration = Duration::from_secs(600);

/// Runs what somebody wrote, with the PHP of the site as `php`. The text comes on standard input, because the
/// arguments of a unit can be read by everybody on the server.
const OWN: &str = r#"own=$(cat); eval "$own" </dev/null"#;

/// How long systemd lets a task run.
pub fn limit(task: &str) -> Duration {
    ReleaseTask::parse(task).unwrap_or(ReleaseTask::Check).limit()
}

/// The `systemd-run` arguments for a task, or `None` when `current` is asked for and there is none.
pub fn prepare(
    host: &impl Host,
    site: &SiteTarget,
    files: &SiteFiles,
    folder: &str,
    task: &str,
) -> Result<Option<Vec<String>>> {
    let version = site.php.context("Only PHP sites have release tasks")?;
    let task = ReleaseTask::parse(task).context("Unknown task")?;
    let current;
    let folder = if folder == CURRENT {
        let Some(live) = live(host, site)? else {
            return Ok(None);
        };
        current = live;
        &current
    } else {
        folder
    };
    let mut args = unit_args(host, site, files, folder, limit(task.as_str()), |line| {
        // Laravel makes `public/storage` here. The deploy checks where every link leads.
        task != ReleaseTask::Link || !line.starts_with("SystemCallFilter=~symlink ")
    })?;
    if task == ReleaseTask::Migrate {
        let release = format!("{}/releases/{folder}", site.base_dir);
        args.push(format!("--setenv=APP_CONFIG_CACHE={release}/{MIGRATE_CONFIG}"));
    }
    args.extend(["--".into(), format!("/usr/bin/php{version}")]);
    args.extend(task.args().into_iter().map(String::from));
    Ok(Some(args))
}

/// The same for a command that somebody wrote for the deploys of the site.
pub fn own_command(
    host: &impl Host,
    site: &SiteTarget,
    files: &SiteFiles,
    folder: &str,
    command: &[u8],
) -> Result<Vec<String>> {
    let version = site.php.context("Only PHP sites have commands")?;
    ensure!(
        std::str::from_utf8(command).is_ok_and(sokmo_engine::build::is_command),
        "Invalid command"
    );
    let mut args = unit_args(host, site, files, folder, OWN_LIMIT, |_| true)?;
    args.extend(["--", "/bin/bash", "-e", "-o", "pipefail", "-c"].map(String::from));
    args.push(format!(
        "php() {{ /usr/bin/php{version} \"$@\"; }}; export -f php; {OWN}"
    ));
    Ok(args)
}

fn unit_args(
    host: &impl Host,
    site: &SiteTarget,
    files: &SiteFiles,
    folder: &str,
    limit: Duration,
    keep: impl Fn(&str) -> bool,
) -> Result<Vec<String>> {
    parse_release_folder(folder)?;
    ensure!(
        !runs(host, site)?,
        "Another command of this site is still running. Wait for it to finish, then try again."
    );
    let release = format!("{}/releases/{folder}", site.base_dir);
    let mut args: Vec<String> = [
        "--quiet",
        "--pipe",
        "--wait",
        "--collect",
        "--service-type=exec",
        "--expand-environment=no",
    ]
    .map(String::from)
    .to_vec();
    args.extend([
        format!("--unit={}", unit(site)),
        format!("--description={} release task (Sokmo)", site.domain),
        format!("--uid={}", site.user),
        format!("--gid={}", site.user),
        format!("--working-directory={release}"),
        // `optimize` writes this path into the cached configuration.
        format!("--setenv=VIEW_COMPILED_PATH={release}/{VIEWS}"),
        // Artisan wraps an error at the width of the terminal, and a deploy quotes its last line.
        "--setenv=COLUMNS=2000".into(),
        // A client that goes away does not stop the unit.
        format!("--property=RuntimeMaxSec={}", limit.as_secs()),
    ]);
    args.extend(
        protections(&files.scheduler.contents)?
            .filter(|line| keep(line))
            .map(|line| format!("--property={line}")),
    );
    args.extend(extensions(&files.scheduler.contents));
    Ok(args)
}

/// What makes PHP read the site's own extensions, as one of its units says it.
pub fn extensions(unit: &str) -> Option<String> {
    unit.lines()
        .filter_map(|line| line.strip_prefix("Environment="))
        .find(|value| value.split('=').next() == Some(VARIABLE))
        .map(|value| format!("--setenv={value}"))
}

/// The protections in one of the site's own units, so a temporary unit cannot drift apart from it.
pub fn protections(unit: &str) -> Result<impl Iterator<Item = &str>> {
    let start = unit
        .find("\nNoNewPrivileges=yes\n")
        .context("The unit has no sandbox")?;
    Ok(unit[start..]
        .lines()
        .take_while(|line| *line != "[Install]")
        .filter(|line| !line.is_empty() && !line.starts_with('#')))
}
