//! The temporary service shared by PHP changes and release trials.

use super::*;

/// What the services, the files and the folder of a trial begin with. No site can have `_` in its name,
/// so none of them is ever the service of another site.
pub(super) fn trial_name(site: &SiteTarget) -> String {
    format!("{}_trial", site.slug())
}

/// The name up to agent 0.15.0, for a trial that was cut off.
pub(super) fn old_trial_name(site: &SiteTarget) -> String {
    format!("{}-trial", site.slug())
}

pub(super) fn pool_path(trial: &str) -> String {
    format!("/run/{trial}.conf")
}

/// Whether a trial was cut off, also one of agent 0.15.0.
pub(super) fn trial_left(host: &impl Host, site: &SiteTarget) -> Result<bool> {
    Ok(host.exists(&pool_path(&trial_name(site)))? || host.exists(&pool_path(&old_trial_name(site)))?)
}

pub(super) fn trial_socket(site: &SiteTarget) -> String {
    format!("/run/{}/web.sock", trial_name(site))
}

/// Ends what a cut left. Without its pool file, a service with such a name is not from Sokmo.
pub fn end_trials(host: &impl Host, site: &SiteTarget) -> Result<()> {
    for name in [trial_name(site), old_trial_name(site)] {
        if host.exists(&pool_path(&name))? {
            end_trial(host, site, &name)?;
        }
    }
    Ok(())
}

pub(super) fn end_trial(host: &impl Host, site: &SiteTarget, trial: &str) -> Result<()> {
    let unit = format!("{trial}.service");
    let properties = host.exec(SYSTEMCTL, &["show", "--property=Transient,Description,User", &unit])?;
    if is_ours(site, &properties) {
        // Exit 5: it is already gone.
        host.run(SYSTEMCTL, &["stop", &unit], &[], &[0, 5])?;
    }
    host.install(&pool_path(trial), None)
}

fn is_ours(site: &SiteTarget, properties: &str) -> bool {
    let has = |property: &str| properties.lines().any(|line| line == property);
    has("Transient=yes")
        && has(&format!("User={}", site.user))
        && PhpVersion::ALL
            .into_iter()
            .any(|version| has(&format!("Description={}", description(site, version))))
}

fn description(site: &SiteTarget, version: PhpVersion) -> String {
    format!("{} trial of PHP {version} (Sokmo)", site.domain)
}

/// The site's own pool, on other sockets and with one process.
pub(super) fn trial_pool(site: &SiteTarget, pool: &str) -> Result<String> {
    let (slug, name) = (site.slug(), trial_name(site));
    let mut trial = pool.to_owned();
    for (live, own) in [
        (format!("/run/{slug}-web.sock"), trial_socket(site)),
        (
            format!("/run/{slug}-web/status.sock"),
            format!("/run/{name}/status.sock"),
        ),
        (
            format!("/run/{slug}-web/requests.log"),
            format!("/run/{name}/requests.log"),
        ),
    ] {
        ensure!(trial.contains(&live), "The pool has no {live}");
        trial = trial.replace(&live, &own);
    }
    let count = trial
        .lines()
        .find(|line| line.starts_with("pm.max_children = "))
        .context("The pool has no number of processes")?
        .to_owned();
    Ok(trial.replace(&count, "pm.max_children = 1"))
}

pub(super) fn trial_args(site: &SiteTarget, version: PhpVersion, web: &str, job: Option<&str>) -> Result<Vec<String>> {
    let command = web
        .lines()
        .find_map(|line| line.strip_prefix("ExecStart="))
        .context("The unit has no command")?;
    let (program, pool) = command
        .rsplit_once(' ')
        .filter(|(program, _)| program.ends_with(" --fpm-config"))
        .context("The unit does not end with its pool file")?;
    ensure!(pool.ends_with("-web.conf"), "Unknown pool file {pool}");
    // `notify` waits until PHP-FPM says that it is ready.
    let mut args = sandbox_args(site, version, web, job, &site.trial_unit(), &["--service-type=notify"])?;
    args.extend(program.split(' ').map(String::from));
    args.push(pool_path(&trial_name(site)));
    Ok(args)
}

/// Like the web unit, up to the program. It ends with the job, whatever ends that.
pub(super) fn sandbox_args(
    site: &SiteTarget,
    version: PhpVersion,
    web: &str,
    job: Option<&str>,
    unit: &str,
    kind: &[&str],
) -> Result<Vec<String>> {
    let name = trial_name(site);
    let mut args: Vec<String> = ["--quiet", "--collect", "--expand-environment=no"]
        .iter()
        .chain(kind)
        .map(|arg| arg.to_string())
        .collect();
    args.extend([
        format!("--unit={unit}"),
        format!("--description={}", description(site, version)),
        format!("--uid={}", site.user),
        format!("--gid={}", site.user),
        format!("--working-directory={}", site.base_dir),
    ]);
    if let Some(job) = job {
        args.extend([format!("--property=BindsTo={job}"), format!("--property=After={job}")]);
    }
    let own = [
        "RuntimeMaxSec=120".into(),
        "TimeoutStartSec=30".into(),
        "TimeoutStopSec=15".into(),
        "KillSignal=SIGQUIT".into(),
        "KillMode=mixed".into(),
        format!("RuntimeDirectory={name}"),
        "RuntimeDirectoryMode=0700".into(),
        format!("SyslogIdentifier={name}"),
    ];
    args.extend(own.iter().map(|line| format!("--property={line}")));
    args.extend(release::protections(web)?.map(|line| format!("--property={line}")));
    args.extend(release::extensions(web));
    args.push("--".into());
    Ok(args)
}
