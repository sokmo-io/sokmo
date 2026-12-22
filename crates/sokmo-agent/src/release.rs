//! What a deploy runs inside a release of a PHP site: as the site's user, in the sandbox of its
//! services, and nothing but the fixed list in [`ReleaseTask`].

use anyhow::{Context, Result, ensure};
use sokmo_engine::laravel_php::{ReleaseTask, VIEWS};
use sokmo_engine::target::parse_release_folder;
use sokmo_engine::{SiteFiles, SiteTarget, agent::CURRENT};

use crate::SYSTEMCTL;
use crate::host::Host;

/// One at a time for each site: systemd refuses a second unit with this name.
pub fn unit(site: &SiteTarget) -> String {
    format!("{}-artisan.service", site.slug())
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
    let live;
    let folder = if folder == CURRENT {
        live = host.run(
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
        live.trim_end()
            .strip_prefix("releases/")
            .context("current does not point at a release")?
    } else {
        folder
    };
    parse_release_folder(folder)?;
    let unit = unit(site);
    let state = host.run(SYSTEMCTL, &["is-active", &unit], &[], &[0, 3, 4])?;
    ensure!(
        matches!(state.trim(), "inactive" | "failed" | "unknown"),
        "Another command of this site is still running. Wait for it to finish, then try again."
    );
    let release = format!("{}/releases/{folder}", site.base_dir);
    // A client that goes away does not stop the unit.
    let limit = if task == ReleaseTask::Migrate { 900 } else { 300 };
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
        format!("--unit={unit}"),
        format!("--description={} release task (Sokmo)", site.domain),
        format!("--uid={}", site.user),
        format!("--gid={}", site.user),
        format!("--working-directory={release}"),
        // `optimize` writes this path into the cached configuration.
        format!("--setenv=VIEW_COMPILED_PATH={release}/{VIEWS}"),
        // Artisan wraps an error at the width of the terminal, and a deploy quotes its last line.
        "--setenv=COLUMNS=2000".into(),
        format!("--property=RuntimeMaxSec={limit}"),
    ]);
    args.extend(sandbox(&files.scheduler.contents, task)?);
    args.extend(["--".into(), format!("/usr/bin/php{version}")]);
    args.extend(task.args().into_iter().map(String::from));
    Ok(Some(args))
}

/// The protections of the site's own scheduler unit, so the two cannot drift apart.
fn sandbox(unit: &str, task: ReleaseTask) -> Result<Vec<String>> {
    let start = unit
        .find("\nNoNewPrivileges=yes\n")
        .context("The scheduler unit has no sandbox")?;
    Ok(unit[start..]
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        // Laravel makes `public/storage` here. The deploy checks where every link leads.
        .filter(|line| task != ReleaseTask::Link || !line.starts_with("SystemCallFilter=~symlink "))
        .map(|line| format!("--property={line}"))
        .collect())
}
