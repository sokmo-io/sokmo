//! Setting a site up on a server (US-2), and saving its `.env` (US-5).
//!
//! The files come from `ops/templates/`: the web and worker units, the web server's site file and the
//! scheduler timer and service. [`SiteTemplates::render`] fills their `{{placeholders}}` from a checked
//! [`SiteTarget`], and [`SitePlan`] installs them after [`root_account`]:
//!
//! 1. `user`: the site's managed Unix user, with its home at mode 750.
//! 2. `directories`: `releases/` and `shared/storage/{app,logs}` as the site's user, and the
//!    first `shared/.env` (mode 600) when one is given and none exists yet.
//! 3. `units`: `/etc/systemd/system/<slug>-web.service` and the template unit
//!    `<slug>-worker@.service`, `daemon-reload`, then `enable` the web unit and one worker
//!    instance per worker (`<slug>-worker@1.service`, ...). Instances beyond the count, and the
//!    single `<slug>-worker.service` of earlier versions, are stopped and removed. The first deploy
//!    starts the units; afterwards running units are restarted to pick up changes, and new worker
//!    instances are started.
//! 4. `caddy`, or the server's other [`WebServer`]: the site's file for it, checked with the whole
//!    configuration (the previous file comes back if it is rejected), then `systemctl reload`.
//! 5. Install and enable the scheduler timer.
//!
//! Each file is written to a hidden temporary name in the same directory and renamed into place,
//! so systemd and the web server never read half a file.

use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::deploy::as_user_prefix;
use crate::error::{PlanError, ValidationError};
use crate::php::room::PhpPool;
use crate::php::{extensions, jobs};
use crate::runner::{RemoteCommand, Runner};
use crate::shell::quote;
use crate::step::{self, Observer, PlannedStep};
use crate::target::{Runtime, ServerTarget, SiteTarget};
use crate::uploads;
use crate::web_server::WebServer;
use crate::{horizon, laravel_php};

/// Seconds systemd gives a queue worker to finish its current job before it is killed
/// (`TimeoutStopSec` in the worker unit): 150, or more than twice the app's longest job timeout.
pub const WORKER_STOP_SECS: u32 = 150;

/// How long a command that stops or restarts the site's units may take: the workers' stop time
/// plus 30 seconds. Shorter, and a worker draining a long job would fail the deploy that restarts
/// it, and roll it back for nothing.
pub const UNIT_RESTART_TIMEOUT: Duration = Duration::from_secs(WORKER_STOP_SECS as u64 + 30);

/// A template could not be read or filled.
#[derive(Debug, thiserror::Error)]
pub enum TemplateError {
    /// A template file could not be read.
    #[error("could not read the template {path}: {source}")]
    Read {
        /// The file.
        path: PathBuf,
        /// The underlying error.
        source: std::io::Error,
    },
    /// A placeholder was left after filling, so the file would be broken.
    #[error("the template {template} still holds {{{{{placeholder}}}}} after filling")]
    Unfilled {
        /// The template's file name.
        template: &'static str,
        /// The placeholder's name.
        placeholder: String,
    },
    /// A value is not valid.
    #[error(transparent)]
    Invalid(#[from] ValidationError),
}

/// The site templates from `ops/templates/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteTemplates {
    /// The web server that `site` and `php_site` are for.
    pub web_server: WebServer,
    /// `site-web.service`.
    pub web: String,
    /// `site-worker.service`.
    pub worker: String,
    /// The web server's file for an app on a port, such as `Caddyfile.site`.
    pub site: String,
    /// Scheduler oneshot.
    pub scheduler: String,
    /// Scheduler timer.
    pub timer: String,
    /// `site-php-web.service`.
    pub php_web: String,
    /// `site-php-web.socket`.
    pub php_socket: String,
    /// `site-php-web.conf`.
    pub php_pool: String,
    /// The web server's file for a PHP site, such as `Caddyfile.php`.
    pub php_site: String,
    /// `site-hold.socket`.
    pub hold_socket: String,
    /// `site-hold.service`.
    pub hold_service: String,
}

/// One rendered file and where it goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteFile {
    /// The absolute path on the server.
    pub path: String,
    /// The file's contents.
    pub contents: String,
}

/// The rendered files for one site.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteFiles {
    /// `/etc/systemd/system/<slug>-web.service`.
    pub web: SiteFile,
    /// `/etc/systemd/system/<slug>-worker@.service`, the template every worker instance runs.
    pub worker: SiteFile,
    /// The web server that `site` is for.
    pub web_server: WebServer,
    /// The web server's file for the site, such as `/etc/caddy/sites/<slug>.caddy`.
    pub site: SiteFile,
    /// Scheduler oneshot.
    pub scheduler: SiteFile,
    /// Scheduler timer.
    pub timer: SiteFile,
    /// Only a PHP site has these.
    pub php: Option<PhpFiles>,
    /// Only an app on a port has these, behind a web server that does not hold visitors itself.
    pub hold: Option<HoldFiles>,
}

/// Where visitors wait while the app restarts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoldFiles {
    /// `/etc/systemd/system/<slug>-hold.socket`.
    pub socket: SiteFile,
    /// `/etc/systemd/system/<slug>-hold.service`, which passes them on.
    pub service: SiteFile,
}

/// What only a PHP site has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhpFiles {
    /// `/etc/systemd/system/<slug>-web.socket`.
    pub socket: SiteFile,
    /// The PHP-FPM settings, `/etc/systemd/system/<slug>-web.conf`. systemd ignores the file.
    pub pool: SiteFile,
    /// What PHP loads before each request while the site checks uploaded files. The pool names it.
    pub uploads: Option<SiteFile>,
}

/// Match the old job byte for byte before removing it during a timer migration.
pub fn legacy_cron(site: &SiteTarget) -> Result<SiteFile, TemplateError> {
    site.validate()?;
    Ok(SiteFile {
        path: format!("/etc/cron.d/sokmo-{}", site.slug()),
        contents: render_template(
            "cron.scheduler",
            include_str!("legacy/cron.scheduler"),
            &[
                ("site", site.slug()),
                ("domain", &site.domain),
                ("user", &site.user),
                ("base_dir", &site.base_dir),
                ("binary", &site.binary_name),
            ],
        )?,
    })
}

/// The next run would otherwise end what `runInBackground()` started.
const PHP_BACKGROUND: &str =
    "# Tasks with runInBackground() go on after this run. Removing the site ends them.\nKillMode=process\n";

/// A web server follows links out of `public/`, and it can read the certificates of every site.
const PHP_LIMITS: &str = "# {name} would follow a link in public/ to files that only {name} may read.\n\
    SystemCallFilter=~symlink symlinkat io_uring_setup io_uring_enter io_uring_register\n";

impl SiteTemplates {
    /// Reads the templates from `dir`, such as the repository's `ops/templates/`.
    pub fn from_dir(dir: &Path, web_server: WebServer) -> Result<Self, TemplateError> {
        let read = |name: &str| {
            let path = dir.join(name);
            std::fs::read_to_string(&path).map_err(|source| TemplateError::Read { path, source })
        };
        let [site, php_site] = web_server.templates();
        Ok(Self {
            web_server,
            web: read("site-web.service")?,
            worker: read("site-worker.service")?,
            site: read(site)?,
            scheduler: read("site-scheduler.service")?,
            timer: read("site-scheduler.timer")?,
            php_web: read("site-php-web.service")?,
            php_socket: read("site-php-web.socket")?,
            php_pool: read("site-php-web.conf")?,
            php_site: read(php_site)?,
            hold_socket: read("site-hold.socket")?,
            hold_service: read("site-hold.service")?,
        })
    }

    /// Fills the templates for `site`. `worker_stop_timeout` is the seconds systemd gives the
    /// worker to finish its jobs: 150, or more than twice the app's longest job timeout.
    /// `php_pool` is how the server lets a PHP site keep its processes, unless somebody chose
    /// otherwise; other sites need none.
    pub fn render(
        &self,
        site: &SiteTarget,
        worker_stop_timeout: u32,
        php_pool: Option<PhpPool>,
    ) -> Result<SiteFiles, TemplateError> {
        site.validate()?;
        let slug = site.slug();
        let port = site.port.to_string();
        let stop = worker_stop_timeout.max(1).to_string();
        let site_values = self.web_server.site_values(site);
        let php_limits = PHP_LIMITS.replace("{name}", self.web_server.name());
        let commands = horizon::Commands::of(site);
        let when_php = |text| if site.php.is_some() { text } else { "" };
        let version = site.php.map_or("", |version| version.as_str());
        let extensions = site
            .php_ini_folder()
            .map(|folder| format!("Environment={}\n", extensions::variable(&folder)))
            .unwrap_or_default();
        let jobs = jobs::environment(site.php_ini_folder().as_deref(), site.php_settings.job_memory);
        let processes = php_pool.map(|usual| site.php_settings.pool(usual).directives());
        let chosen = site
            .php
            .map(|version| site.php_settings.directives(version))
            .unwrap_or_default();
        let max_requests = site.php_settings.more.max_requests().to_string();
        let upload = site.php_settings.upload().to_string();
        let mut values = vec![
            ("site", slug),
            ("domain", site.domain.as_str()),
            ("queue_args", commands.queue_args.as_str()),
            ("worker", commands.worker.as_str()),
            ("only_first", commands.condition),
            ("horizon_limits", commands.limits),
            ("base_dir", site.base_dir.as_str()),
            ("user", site.user.as_str()),
            ("binary", site.binary_name.as_str()),
            ("port", port.as_str()),
            ("worker_stop_timeout", stop.as_str()),
            ("app", commands.app.as_str()),
            ("php", version),
            ("public", laravel_php::PUBLIC),
            ("entry", laravel_php::ENTRY),
            ("php_extensions", extensions.as_str()),
            ("php_jobs", jobs.as_str()),
            ("php_background", when_php(PHP_BACKGROUND)),
            ("php_limits", when_php(&php_limits)),
            ("web_server", self.web_server.name()),
            ("web_server_user", self.web_server.user()),
            ("chosen", chosen.as_str()),
            ("max_requests", max_requests.as_str()),
            ("upload", upload.as_str()),
        ];
        let uploads_values = uploads::values(site);
        values.extend(uploads_values.iter().map(|(name, value)| (*name, value.as_str())));
        values.extend(site_values.iter().map(|(name, value)| (*name, value.as_str())));
        values.extend(processes.as_deref().map(|lines| ("processes", lines)));
        let [app_name, php_name] = self.web_server.templates();
        let (web, front) = if site.php.is_some() {
            (("site-php-web.service", &self.php_web), (php_name, &self.php_site))
        } else {
            (("site-web.service", &self.web), (app_name, &self.site))
        };
        let file = |template: &'static str, text: &str, path: String| -> Result<SiteFile, TemplateError> {
            let mut contents = render_template(template, text, &values)?;
            if !contents.ends_with('\n') {
                contents.push('\n');
            }
            Ok(SiteFile { path, contents })
        };
        Ok(SiteFiles {
            web: file(web.0, web.1, format!("/etc/systemd/system/{}", site.web_unit()))?,
            worker: file(
                "site-worker.service",
                &self.worker,
                format!("/etc/systemd/system/{}", site.worker_template_unit()),
            )?,
            web_server: self.web_server,
            site: file(front.0, front.1, self.web_server.site_path(slug))?,
            scheduler: file(
                "site-scheduler.service",
                &self.scheduler,
                format!("/etc/systemd/system/{}", site.scheduler_unit()),
            )?,
            timer: file(
                "site-scheduler.timer",
                &self.timer,
                format!("/etc/systemd/system/{}", site.scheduler_timer()),
            )?,
            php: site
                .socket_unit()
                .map(|socket| {
                    Ok::<_, TemplateError>(PhpFiles {
                        socket: file(
                            "site-php-web.socket",
                            &self.php_socket,
                            format!("/etc/systemd/system/{socket}"),
                        )?,
                        pool: file(
                            "site-php-web.conf",
                            &self.php_pool,
                            format!("/etc/systemd/system/{slug}-web.conf"),
                        )?,
                        uploads: uploads::file(site).map(|contents| SiteFile {
                            path: uploads::file_path(slug),
                            contents,
                        }),
                    })
                })
                .transpose()?,
            hold: (site.php.is_none() && !self.web_server.holds_visitors())
                .then(|| {
                    Ok::<_, TemplateError>(HoldFiles {
                        socket: file(
                            "site-hold.socket",
                            &self.hold_socket,
                            format!("/etc/systemd/system/{}", site.hold_socket()),
                        )?,
                        service: file(
                            "site-hold.service",
                            &self.hold_service,
                            format!("/etc/systemd/system/{}", site.hold_unit()),
                        )?,
                    })
                })
                .transpose()?,
        })
    }
}

/// Replaces each `{{name}}` in `text` with its value, and refuses a result that still holds
/// `{{`. Values must already be validated: they are inserted as they are.
pub fn render_template(template: &'static str, text: &str, values: &[(&str, &str)]) -> Result<String, TemplateError> {
    let mut rendered = text.to_owned();
    for (name, value) in values {
        rendered = rendered.replace(&format!("{{{{{name}}}}}"), value);
    }
    if let Some(start) = rendered.find("{{") {
        let rest = &rendered[start + 2..];
        let placeholder = rest.split("}}").next().unwrap_or_default().chars().take(40).collect();
        return Err(TemplateError::Unfilled { template, placeholder });
    }
    Ok(rendered)
}

/// How a site setup ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SiteSetupOutcome {
    /// Every step passed.
    Succeeded,
    /// A step failed.
    Failed {
        /// The failed step's place, from 1.
        position: u8,
        /// The failed step's key.
        step: &'static str,
        /// What went wrong.
        reason: String,
    },
}

/// Check the database role even on repeat setups where the panel already has a database.
pub fn root_account(site: &SiteTarget, owner: &str, postgres: bool) -> Result<RemoteCommand, ValidationError> {
    site.validate()?;
    let sql = crate::database::account_sql(site, owner, false).map_err(|_| ValidationError::Registration)?;
    let guard = if postgres {
        "runuser -u postgres -- psql -X -q -v ON_ERROR_STOP=1 -d postgres\n"
    } else {
        ""
    };
    Ok(RemoteCommand {
        key: "site.user".into(),
        script: format!(
            "set -eu\ncd /\n{guard}exec sh -c {} account {} {} {}",
            quote(include_str!("../../../ops/provision/site-account.sh")),
            quote(&site.user),
            quote(owner),
            quote(&site.database)
        ),
        display: format!("Check the role and set up user {}", site.user),
        stdin: postgres.then(|| sql.into_bytes()),
        timeout: UNIT_RESTART_TIMEOUT,
    })
}

/// Install the files after the site account and database are ready. Safe to run again after a change, such as a new
/// port: files are replaced, running units are restarted, and an existing `.env` is kept.
#[derive(Debug, Clone)]
pub struct SitePlan {
    steps: Vec<PlannedStep>,
    commands: Vec<RemoteCommand>,
}

impl SitePlan {
    /// Builds the plan. `env` is the first `.env` (such as the baseline with `DATABASE_URL`); it
    /// is written only when the site has none, travels on standard input, and is never shown.
    pub fn new(
        server: &ServerTarget,
        site: &SiteTarget,
        files: &SiteFiles,
        env: Option<String>,
    ) -> Result<Self, PlanError> {
        server.validate()?;
        site.validate()?;
        if server.user == crate::agent::USER {
            return Err(ValidationError::Registration.into());
        }
        if site.runtime == Runtime::Php {
            return Err(PlanError::NeedsAgent(Runtime::Php));
        }
        if !files.web_server.is_default() {
            return Err(PlanError::WebServerNeedsAgent(files.web_server));
        }
        let root = !server.needs_sudo();
        let timeout = UNIT_RESTART_TIMEOUT;
        let directories = directory_script(site, env.as_ref().map(String::len));
        let web = site.web_unit();
        let workers = site.worker_units();
        let units_q = site
            .app_units()
            .iter()
            .map(|unit| quote(unit))
            .collect::<Vec<_>>()
            .join(" ");
        let slug = site.slug();
        let units = format!(
            r#"set -eu
{write_web}{write_worker}legacy={legacy}
if [ -e "/etc/systemd/system/$legacy" ]; then
  systemctl disable --now "$legacy" || true
  rm -f "/etc/systemd/system/$legacy"
  echo "Replaced $legacy with worker instances"
fi
systemctl daemon-reload
wanted={wanted}
set --
for unit in $( {{ systemctl list-units --all --plain --no-legend {pattern} 2>/dev/null | awk '{{print $1}}'; ls /etc/systemd/system/*.wants/ 2>/dev/null | grep -E {pattern_re} || true; }} | sort -u); do
  case " $wanted " in
    *" $unit "*) ;;
    *) set -- "$@" "$unit" ;;
  esac
done
if [ "$#" -gt 0 ]; then systemctl disable --now "$@"; fi
systemctl enable {units_q}
systemctl try-restart {units_q}
if [ -L {current} ]; then systemctl start {units_q}; fi
echo {done}
"#,
            write_web = write_file(&files.web),
            write_worker = write_file(&files.worker),
            legacy = quote(&format!("{slug}-worker.service")),
            wanted = quote(&workers.join(" ")),
            pattern = quote(&format!("{slug}-worker@*.service")),
            pattern_re = quote(&format!("^{slug}-worker@.*\\.service$")),
            current = quote(&format!("{}/current", site.base_dir)),
            done = quote(&format!("Installed and enabled {web} and {} worker(s)", workers.len())),
        );

        let web_server = files.web_server;
        let (program, args) = web_server.check();
        let program = program.rsplit('/').next().unwrap_or(program);
        let front = format!(
            "set -eu\ntarget={target}\nbackup={backup}\nmkdir -p {folder}\n\
             if [ -f \"$target\" ]; then cp -p \"$target\" \"$backup\"; else rm -f \"$backup\"; fi\n\
             {write}\
             if ! {program} {check} || ! systemctl reload {unit}; then\n  \
             if [ -f \"$backup\" ]; then mv -f \"$backup\" \"$target\"; else rm -f \"$target\"; fi\n  \
             echo '{name} rejected the site file, so the previous one was put back.' >&2\n  exit 3\nfi\n\
             rm -f \"$backup\"\necho {done}\n",
            target = quote(&files.site.path),
            backup = quote(&hidden_sibling(&files.site.path, "sokmo-old")),
            folder = web_server.folders()[1],
            write = write_file(&files.site),
            check = args.join(" "),
            unit = web_server.unit(),
            name = web_server.name(),
            done = quote(&format!(
                "{} now serves {}",
                web_server.name(),
                site.hostnames().join(", ")
            )),
        );

        let cron = legacy_cron(site).map_err(|_| ValidationError::Registration)?;
        let scheduler = format!(
            r#"set -eu
old={}
if [ -e "$old" ] || [ -L "$old" ]; then
  test -f "$old" && test ! -L "$old" && test "$(stat -c %u "$old")" = 0 && printf %s {} | cmp -s - "$old" || {{ echo "Unexpected cron file $old" >&2; exit 3; }}
fi
{}{}systemctl daemon-reload
backup={}
if [ -f "$old" ]; then mv -f "$old" "$backup"; fi
if ! systemctl enable --now {}; then
  if [ -f "$backup" ]; then mv -f "$backup" "$old"; fi
  exit 3
fi
rm -f "$backup"
"#,
            quote(&cron.path),
            quote(&cron.contents),
            write_file(&files.scheduler),
            write_file(&files.timer),
            quote(&hidden_sibling(&cron.path, "sokmo-old")),
            quote(&site.scheduler_timer())
        );

        let as_root = |script: String| {
            if root {
                script
            } else {
                format!(
                    "set -eu\nexec sudo -n sh -c {}\n",
                    quote(&format!("umask 022\n{script}"))
                )
            }
        };
        let as_app = |script: String| {
            format!(
                "set -eu\nexec {} -c {}\n",
                as_user_prefix(root, &site.user),
                quote(&script)
            )
        };

        let specs = [
            (
                "directories",
                "Create the site's directories",
                as_app(directories),
                format!("mkdir -p {}/releases {}/shared/storage", site.base_dir, site.base_dir),
                env,
            ),
            (
                "units",
                "Install the systemd units",
                as_root(units),
                format!(
                    "install {} and {}, enable {}",
                    files.web.path,
                    files.worker.path,
                    site.app_units().join(" ")
                ),
                None,
            ),
            (
                web_server.as_str(),
                web_server.site_label(),
                as_root(front),
                format!("install {}, {program} {}, reload", files.site.path, args[0]),
                None,
            ),
            (
                "scheduler",
                "Add the scheduler timer and service",
                as_root(scheduler),
                format!("install {} and enable {}", files.scheduler.path, files.timer.path),
                None,
            ),
        ];
        let mut steps = Vec::with_capacity(specs.len());
        let mut commands = Vec::with_capacity(specs.len());
        for ((key, label, script, display, stdin), position) in specs.into_iter().zip(1u8..) {
            commands.push(RemoteCommand {
                key: format!("site.{key}"),
                script,
                display: display.clone(),
                stdin: stdin.map(String::into_bytes),
                timeout: if key == "units" { timeout * 2 } else { timeout },
            });
            steps.push(PlannedStep {
                position,
                key,
                label,
                command: display,
            });
        }
        Ok(Self { steps, commands })
    }

    /// The file installation steps.
    pub fn steps(&self) -> &[PlannedStep] {
        &self.steps
    }

    /// The command for each step, in order.
    pub fn commands(&self) -> &[RemoteCommand] {
        &self.commands
    }
}

/// Runs the site setup, stopping at the first failure.
pub async fn run_site_setup<R, O>(plan: &SitePlan, runner: &R, observer: &mut O) -> SiteSetupOutcome
where
    R: Runner + ?Sized,
    O: Observer + ?Sized,
{
    match step::run_sequence(runner, observer, &plan.steps, &plan.commands).await {
        None => SiteSetupOutcome::Succeeded,
        Some((position, step, reason)) => SiteSetupOutcome::Failed { position, step, reason },
    }
}

/// A command that replaces the site's `shared/.env` with `contents` (US-5): written as the
/// site's user with mode 600, through a temporary file and a rename. The contents travel on
/// standard input, so they never appear in a process list or a log. Restart the units afterwards
/// for the app to read it.
///
/// `seen` is what [`app_key_command`] printed. A lost key signs every visitor out and makes encrypted data
/// unreadable, so when the server has other lines by now, nothing is written and the command says
/// [`ENV_KEY_MOVED`].
pub fn env_write_command(
    server: &ServerTarget,
    site: &SiteTarget,
    contents: &str,
    seen: &[String],
) -> Result<RemoteCommand, PlanError> {
    env_command(server, site, contents, &same_key_or_stop(seen))
}

/// The lines of `.env` that may give the app its `APP_KEY`: the name stands before the first `=`, and is no part of
/// a longer one. The loaders also take `export` and spaces. What else it finds is for a person to look at.
macro_rules! app_key_line {
    () => {
        "^([^#=]*[^A-Za-z0-9_#=])?APP_KEY"
    };
}

/// For `grep -aE` with `LC_ALL=C`, and in single quotes.
pub(crate) const APP_KEY_LINE: &str = concat!(app_key_line!(), "([^A-Za-z0-9_]|$)");

/// The same with a letter or a number behind it, so there can be a key.
pub(crate) const APP_KEY_GIVEN: &str = concat!(app_key_line!(), "[^A-Za-z0-9_].*[[:alnum:]]");

/// A line without a value, or with a comment instead of one, as the panel reads it too.
pub(crate) const APP_KEY_EMPTY: &str = r#"^[[:space:]]*(export[[:space:]]+)?APP_KEY[[:space:]]*=[[:space:]]*(""|'\'''\'')?([[:space:]]+#.*)?[[:space:]]*$"#;

/// Whether [`APP_KEY_LINE`] finds this line.
fn names_app_key(line: &str) -> bool {
    let part = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'_';
    line.match_indices("APP_KEY").any(|(at, name)| {
        let (before, after) = (&line.as_bytes()[..at], &line.as_bytes()[at + name.len()..]);
        !before.iter().any(|byte| b"#=".contains(byte))
            && !before.last().is_some_and(part)
            && !after.first().is_some_and(part)
    })
}

/// Shell lines that put those lines of `$env` into `$keys`, each with its number. grep exits 1 for no match, which is
/// fine, and 2 when it cannot read the file, which must end the script.
fn find_app_key(on_read_error: &str) -> String {
    format!(
        r#"keys=
if [ -f "$env" ]; then
  keys=$(LC_ALL=C grep -anE '{APP_KEY_LINE}' "$env" || [ $? -eq 1 ]{on_read_error})
  keys=$(printf '%s' "$keys" | LC_ALL=C tr '\r' ' ')
fi
"#
    )
}

/// Prints the lines of `shared/.env` that may give the app its `APP_KEY`, as `<number>:<line>`. Its output is a
/// secret: read it, never log it. It reads as the site's user, never as root: the site owns the file, so it could be
/// a link to a file only root may read.
pub fn app_key_command(site: &SiteTarget, root: bool) -> RemoteCommand {
    let body = format!(
        "set -eu\nenv={}/shared/.env\n[ ! -L \"$env\" ] || exit 3\n{}[ -z \"$keys\" ] || printf '%s\\n' \"$keys\"\n",
        quote(&site.base_dir),
        // Keep a failed read distinct from sudo refusing (1), a shell error (2) and a link (3).
        find_app_key(" || exit 4"),
    );
    RemoteCommand {
        key: "site.app_key".to_owned(),
        script: format!(
            "set -eu\nexec {} -c {}\n",
            as_user_prefix(root, &site.user),
            quote(&body)
        ),
        display: "read APP_KEY from shared/.env (not shown)".to_owned(),
        stdin: None,
        timeout: Duration::from_secs(30),
    }
}

/// Compares hashes, so that no key stands in the command.
fn same_key_or_stop(seen: &[String]) -> String {
    let expected = if seen.is_empty() {
        "none".to_owned()
    } else {
        hash(&seen.iter().map(|line| format!("{line}\n")).collect::<String>())
    };
    format!(
        r#"{find}now=none
[ -z "$keys" ] || now=$(printf '%s\n' "$keys" | sha256sum | cut -d ' ' -f 1)
[ "$now" = {expected} ] || {{ rm -f "$new"; echo {said} >&2; exit 7; }}
"#,
        find = find_app_key(""),
        said = quote(ENV_KEY_MOVED),
    )
}

fn hash(text: &str) -> String {
    Sha256::digest(text).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The same, but only over one of `known`. When somebody changed the file on the server, nothing is written and
/// the command says [`ENV_NOT_KNOWN`]. The lines about `APP_KEY` are left out there: `seen` is what [`app_key_command`]
/// printed, the caller knows which key they give, and with other ones by now the command says [`ENV_KEY_MOVED`].
pub fn env_replace_command(
    server: &ServerTarget,
    site: &SiteTarget,
    contents: &str,
    known: &[&str],
    seen: &[String],
) -> Result<RemoteCommand, PlanError> {
    let guard = known_or_stop(known) + &same_key_or_stop(seen);
    env_command(server, site, contents, &guard)
}

/// Compares hashes, so that no value stands in the command. Each file has a random password or key in it.
fn known_or_stop(known: &[&str]) -> String {
    let known: Vec<String> = known
        .iter()
        .map(|contents| {
            let lines = contents.split_terminator('\n').filter(|line| !names_app_key(line));
            hash(&lines.map(|line| format!("{line}\n")).collect::<String>())
        })
        .collect();
    format!(
        r#"there=missing
[ ! -f "$env" ] || there=$(LC_ALL=C grep -avE '{APP_KEY_LINE}' "$env" | sha256sum | cut -d ' ' -f 1)
case "$there" in
  {known}) ;;
  *) rm -f "$new"; echo {said} >&2; exit 6 ;;
esac
"#,
        known = known.join("|"),
        said = quote(ENV_NOT_KNOWN),
    )
}

/// `guard` runs with the lock, when the new file has arrived.
fn env_command(
    server: &ServerTarget,
    site: &SiteTarget,
    contents: &str,
    guard: &str,
) -> Result<RemoteCommand, PlanError> {
    server.validate()?;
    site.validate()?;
    let body = format!(
        r#"set -eu
umask 027
base={base}
env="$base/shared/.env"
new="$base/shared/.env.sokmo-new"
trap '[ $? -eq 0 ] || echo {unchanged} >&2' EXIT
mkdir -p "$base/shared"
{LOCK_ENV}(umask 077; cat > "$new")
{whole}{guard}chmod 600 "$new"
if [ -L "$env" ] || {{ [ -e "$env" ] && [ ! -f "$env" ]; }}; then exit 3; fi
if ! grep -Eq '^APP_KEY=.*[[:alnum:]]' "$new" && [ -f "$env" ]; then
  saved=$(grep -E '^APP_KEY=.*[[:alnum:]]' "$env" || [ $? -eq 1 ])
  if [ -n "$saved" ]; then
    (umask 077; {{ grep -v '^APP_KEY=' "$new" || [ $? -eq 1 ]; printf '%s\n' "$saved" | tail -n 1; }} > "$new.key")
    mv -f "$new.key" "$new"
    echo 'Kept the APP_KEY already on the server.'
  fi
fi
# A rename that ends badly can have happened, so from here on nothing says that the file is as it was.
trap - EXIT
mv -f "$new" "$env"
echo 'Saved shared/.env (mode 600)'
"#,
        unchanged = quote(ENV_UNCHANGED).replace('\'', "\""),
        whole = whole_or_stop("$new", contents.len(), ENV_NOT_REPLACED),
        base = quote(&site.base_dir)
    );
    let script = format!(
        "set -eu\nexec {} -c {}\n",
        as_user_prefix(!server.needs_sudo(), &site.user),
        quote(&body)
    );
    Ok(RemoteCommand {
        key: "site.env".to_owned(),
        script,
        display: format!("write {}/shared/.env (contents not shown)", site.base_dir),
        stdin: Some(contents.as_bytes().to_vec()),
        timeout: Duration::from_secs(60),
    })
}

/// Once the helper has registered the site, all writes below its home run as the site user.
pub fn agent_directories(site: &SiteTarget, env: String) -> Result<RemoteCommand, ValidationError> {
    site.validate()?;
    Ok(RemoteCommand {
        key: "site.directories".into(),
        script: format!(
            "exec {} -c {}",
            as_user_prefix(false, &site.user),
            quote(&directory_script(site, Some(env.len())))
        ),
        display: "Create release and storage directories".into(),
        stdin: Some(env.into_bytes()),
        timeout: UNIT_RESTART_TIMEOUT,
    })
}

/// Shell lines that wait until no other command writes the `.env` of the site in `$base`. A command whose
/// connection broke goes on, so the next one can start beside it. The lock ends with the script.
pub(crate) const LOCK_ENV: &str = r#"exec 9< "$base/shared"
flock -w 50 9 || { echo 'Another change of shared/.env is still going. Try again in a minute.' >&2; exit 5; }
"#;

/// What the server says when only a part of a new `.env` arrived.
pub const ENV_NOT_REPLACED: &str = "The connection broke while saving. The old .env is still in place.";

/// What the server says last whenever a write stopped before the new file took the place of the old one.
pub const ENV_UNCHANGED: &str = "shared/.env is as it was.";

/// What the server says when its `APP_KEY` is not the one that the panel just read.
pub const ENV_KEY_MOVED: &str = "The APP_KEY on the server changed meanwhile. Nothing was written.";

/// What the server says when its `.env` is not one that the panel knows.
pub const ENV_NOT_KNOWN: &str = "The .env on the server is another one. Nothing was changed.";

/// Shell lines that stop when `file`, just read from standard input, does not have all its bytes. A
/// connection that breaks looks like the end of the input.
fn whole_or_stop(file: &str, bytes: usize, said: &str) -> String {
    format!(
        "if [ \"$(($(wc -c < \"{file}\")))\" -ne {bytes} ]; then rm -f \"{file}\"; echo {} >&2; exit 4; fi\n",
        quote(said)
    )
}

/// `env` is the size of the first `.env`, which arrives on standard input.
fn directory_script(site: &SiteTarget, env: Option<usize>) -> String {
    let base = quote(&site.base_dir);
    let mut directories = format!(
        "set -eu\numask 027\nbase={base}\nmkdir -p \"$base/releases\" \"$base/shared/storage/app\" \"$base/shared/storage/logs\"\n\
             echo \"Created $base/releases and $base/shared/storage\"\n"
    );
    if let Some(bytes) = env {
        let whole = whole_or_stop(
            "$base/shared/.env.sokmo-new",
            bytes,
            "The connection broke while saving. Nothing was written to shared/.env.",
        );
        directories.push_str(&format!(
            "{LOCK_ENV}if [ -f \"$base/shared/.env\" ]; then\n  echo \"Kept the existing shared/.env\"\nelse\n  \
                 (umask 077; cat > \"$base/shared/.env.sokmo-new\")\n  {whole}  \
                 mv -f \"$base/shared/.env.sokmo-new\" \"$base/shared/.env\"\n  \
                 echo \"Wrote shared/.env (mode 600)\"\nfi\n",
        ));
    }

    directories
}

/// `/dir/name` becomes `/dir/.name.<suffix>`: a name systemd, the web server's import and cron all
/// ignore.
fn hidden_sibling(path: &str, suffix: &str) -> String {
    match path.rsplit_once('/') {
        Some((dir, name)) => format!("{dir}/.{name}.{suffix}"),
        None => format!(".{path}.{suffix}"),
    }
}

/// Shell lines that write `file` (mode 644, root) through a temporary file and a rename.
fn write_file(file: &SiteFile) -> String {
    format!(
        "tmp={tmp}\nprintf '%s' {contents} > \"$tmp\"\nchmod 644 \"$tmp\"\nmv -f \"$tmp\" {path}\n",
        tmp = quote(&hidden_sibling(&file.path, "sokmo-new")),
        contents = quote(&file.contents),
        path = quote(&file.path),
    )
}

/// `flock` with `-s`, `-n` and `-w` on 9 for tests, also on a Mac, which has no such program (131 is the system call).
#[cfg(test)]
pub(crate) const FLOCK: &str = "[ -x /usr/bin/flock ] && exec /usr/bin/flock \"$@\"\nexec perl -e '$how = 6; $end = 0; while (defined($_ = shift)) { $how = 5 if $_ eq \"-s\"; $end = time + shift if $_ eq \"-w\" } while (syscall(131, 9, $how) != 0) { exit 1 if time >= $end; select undef, undef, undef, 0.05 }' -- \"$@\"";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::{FakeResponse, FakeRunner, LocalRunner, OutputLine};
    use crate::target::{Runtime, Workers};

    fn server(user: &str) -> ServerTarget {
        ServerTarget {
            host: "203.0.113.10".into(),
            port: 22,
            user: user.into(),
            key_path: "/tmp/key".into(),
            web_server: WebServer::Caddy,
        }
    }

    fn write_stub(path: &Path, body: &str) {
        crate::runner::write_program(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    }

    /// A PATH whose `sudo` drops `-n -u <user> --` and runs the command as this user, since the
    /// site user does not exist here.
    fn switch_user_stub(dir: &Path) -> String {
        let bin = dir.join("stub-bin");
        std::fs::create_dir_all(&bin).unwrap();
        write_stub(
            &bin.join("sudo"),
            "[ \"$1\" = -n ] && shift\n[ \"$1\" = -u ] && shift 3\numask 002\nexec sh \"$@\"",
        );
        write_stub(&bin.join("flock"), FLOCK);
        write_stub(
            &bin.join("sha256sum"),
            "[ -x /usr/bin/sha256sum ] && exec /usr/bin/sha256sum\nexec /usr/bin/shasum -a 256",
        );
        format!("{}:/usr/bin:/bin", bin.display())
    }

    fn site() -> SiteTarget {
        SiteTarget {
            domain: "app.example.com".into(),
            runtime: Runtime::Go,
            php: None,
            php_settings: Default::default(),
            php_extensions: Default::default(),
            binary_name: "app".into(),
            id: 1,
            database: "site_1".into(),
            user: "site_1".into(),
            base_dir: "/home/site_1/app-example-com".into(),
            port: 8001,
            health_path: "/up".into(),
            aliases: Vec::new(),
            www_redirect: false,
            redirects: Vec::new(),
            arrival: Default::default(),
            protection: Default::default(),
            workers: Workers::default(),
        }
    }

    fn templates() -> SiteTemplates {
        SiteTemplates {
            web_server: WebServer::Caddy,
            web:
                "ExecStart={{base_dir}}/current/{{binary}} # {{site}} {{port}}\nWorkingDirectory={{base_dir}}/current\n"
                    .into(),
            worker: "ExecStart={{worker}}\nTimeoutStopSec={{worker_stop_timeout}}\n".into(),
            site: "{{addresses}} {\n\treverse_proxy 127.0.0.1:{{port}}\n}\n{{redirects}}".into(),
            scheduler: "ExecStart={{base_dir}}/current/{{binary}} schedule:run".into(),
            timer: "OnCalendar=*:*:00".into(),
            php_web: "ExecStart=/usr/sbin/php-fpm{{php}}\n".into(),
            php_socket: String::new(),
            php_pool: "{{processes}}\n".into(),
            php_site: String::new(),
            hold_socket: String::new(),
            hold_service: String::new(),
        }
    }

    #[test]
    fn renders_every_placeholder_and_places_each_file() {
        let files = templates().render(&site(), 150, None).unwrap();
        assert_eq!(files.web.path, "/etc/systemd/system/app-example-com-web.service");
        assert_eq!(files.worker.path, "/etc/systemd/system/app-example-com-worker@.service");
        assert_eq!(files.site.path, "/etc/caddy/sites/app-example-com.caddy");
        assert_eq!(files.timer.path, "/etc/systemd/system/app-example-com-scheduler.timer");
        assert!(
            files
                .web
                .contents
                .contains("ExecStart=/home/site_1/app-example-com/current/app # app-example-com 8001")
        );
        assert!(files.worker.contents.contains("TimeoutStopSec=150"));
        assert!(files.worker.contents.contains("/current/app queue:work\n"));
        assert_eq!(
            files.site.contents,
            "app.example.com {\n\treverse_proxy 127.0.0.1:8001\n}\n"
        );
        assert!(files.scheduler.contents.ends_with("app schedule:run\n"));
    }

    #[test]
    fn renders_aliases_the_www_redirect_and_queues() {
        let site = SiteTarget {
            aliases: vec!["app.example.net".into(), "shop.example.org".into()],
            www_redirect: true,
            workers: Workers {
                count: 2,
                queues: vec!["high".into(), "default".into()],
                horizon: false,
            },
            ..site()
        };
        let files = templates().render(&site, 150, None).unwrap();
        assert!(
            files
                .site
                .contents
                .starts_with("app.example.com, app.example.net, shop.example.org {\n")
        );
        assert!(
            files
                .site
                .contents
                .ends_with("www.app.example.com {\n\theader Cache-Control no-cache\n\tredir https://app.example.com{uri} permanent\n}\n")
        );
        assert!(
            files
                .worker
                .contents
                .contains("/current/app queue:work --queue=high,default\n")
        );
        let bad = SiteTarget {
            aliases: vec!["*.example.net".into()],
            ..site
        };
        assert!(matches!(
            templates().render(&bad, 150, None),
            Err(TemplateError::Invalid(_))
        ));
    }

    #[test]
    fn other_domains_redirect_to_the_main_one() {
        let plain = templates().render(&site(), 150, None).unwrap().site.contents;
        let site = SiteTarget {
            redirects: vec!["old.example.net".into(), "shop.example.org".into()],
            www_redirect: true,
            ..site()
        };
        let caddy = templates().render(&site, 150, None).unwrap().site.contents;
        // The block that serves the site never names them.
        assert!(caddy.starts_with("app.example.com {\n"));
        assert!(caddy.starts_with(plain.trim_end()));
        assert!(caddy.contains("\nwww.app.example.com {\n\theader Cache-Control no-cache\n\tredir "));
        assert!(caddy.ends_with(
            "\nold.example.net, shop.example.org {\n\theader Cache-Control no-cache\n\tredir https://app.example.com{uri} permanent\n}\n"
        ));
    }

    /// The real Caddyfile must still parse with aliases and the redirect block. Runs only where
    /// `caddy` is installed.
    #[tokio::test]
    async fn the_real_caddy_file_passes_caddy_adapt() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ops/templates");
        let Ok(templates) = SiteTemplates::from_dir(&dir, WebServer::Caddy) else {
            eprintln!("ops/templates is not there; skipping");
            return;
        };
        let site = SiteTarget {
            aliases: vec!["app.example.net".into()],
            redirects: vec!["old.example.net".into(), "shop.example.org".into()],
            www_redirect: true,
            ..site()
        };
        let files = templates.render(&site, 150, None).unwrap();
        let work = std::env::temp_dir().join(format!("sokmo-engine-caddy-{}", std::process::id()));
        std::fs::create_dir_all(&work).unwrap();
        let path = work.join("Caddyfile");
        std::fs::write(&path, &files.site.contents).unwrap();
        let output = tokio::process::Command::new("caddy")
            .args(["adapt", "--validate", "--adapter", "caddyfile", "--config"])
            .arg(&path)
            .output()
            .await;
        let _ = std::fs::remove_dir_all(&work);
        let Ok(output) = output else {
            eprintln!("caddy is not installed; skipping");
            return;
        };
        let json = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        assert!(json.contains("\"try_duration\":30000000000"), "{json}");
        assert!(json.contains("\"try_interval\":500000000"), "{json}");
        assert!(json.contains("www.app.example.com"), "{json}");
        assert!(json.contains("https://app.example.com{http.request.uri}"), "{json}");
    }

    #[tokio::test]
    async fn the_units_step_runs_every_worker_instance_and_stops_the_rest() {
        let site = SiteTarget {
            workers: Workers {
                count: 2,
                queues: Vec::new(),
                horizon: false,
            },
            ..site()
        };
        let files = templates().render(&site, 150, None).unwrap();
        let plan = SitePlan::new(&server("root"), &site, &files, None).unwrap();
        let units = &plan.commands()[1].script;
        assert!(units.contains(
            "systemctl enable 'app-example-com-web.service' 'app-example-com-worker@1.service' 'app-example-com-worker@2.service'"
        ));
        assert!(units.contains("legacy='app-example-com-worker.service'"));
        assert!(units.contains("wanted='app-example-com-worker@1.service app-example-com-worker@2.service'"));
        assert!(plan.steps()[1].command.contains("app-example-com-worker@2.service"));
    }

    /// The units script against stub `systemctl`, `ls` and file paths: the old single worker unit
    /// is removed, an instance above the count is stopped, and wanted ones are left alone.
    #[tokio::test]
    async fn the_units_script_stops_workers_above_the_count() {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("sokmo-engine-units-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("bin")).unwrap();
        let log = root.join("log");
        let stub = format!(
            "#!/bin/sh\necho \"systemctl $*\" >> '{log}'\nif [ \"$1\" = list-units ]; then printf '%s\\n' 'app-example-com-worker@1.service loaded active running x' 'app-example-com-worker@3.service loaded active running x'; fi\nexit 0\n",
            log = log.display()
        );
        crate::runner::write_program(root.join("bin/systemctl"), stub).unwrap();

        let site = SiteTarget {
            user: "site_1".into(),
            base_dir: root.join("app-example-com").display().to_string(),
            workers: Workers {
                count: 2,
                queues: Vec::new(),
                horizon: false,
            },
            ..site()
        };
        let mut files = templates().render(&site, 150, None).unwrap();
        files.web.path = root.join("web.service").display().to_string();
        files.worker.path = root.join("worker@.service").display().to_string();
        let plan = SitePlan::new(&server("root"), &site, &files, None).unwrap();
        let script = plan.commands()[1].script.clone();
        let command = RemoteCommand {
            key: "units".into(),
            script,
            display: String::new(),
            stdin: None,
            timeout: Duration::from_secs(10),
        };
        let path = format!("{}:/usr/bin:/bin", root.join("bin").display());
        let exit = LocalRunner::new()
            .with_path(&path)
            .run(&command)
            .await
            .unwrap()
            .wait()
            .await
            .unwrap();
        let log = std::fs::read_to_string(&log).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&root);
        assert!(exit.success(), "{log}");
        assert!(
            log.contains("systemctl disable --now app-example-com-worker@3.service"),
            "{log}"
        );
        assert!(!log.contains("disable --now app-example-com-worker@1.service"), "{log}");
        assert!(log.contains(
            "systemctl enable app-example-com-web.service app-example-com-worker@1.service app-example-com-worker@2.service"
        ));
        // No release yet, so nothing is started.
        assert!(!log.contains("systemctl start"), "{log}");
    }

    #[test]
    fn refuses_unknown_placeholders_and_bad_sites() {
        let mut broken = templates();
        broken.web.push_str("Owner={{owner}}\n");
        let error = broken.render(&site(), 150, None).unwrap_err();
        assert!(
            matches!(&error, TemplateError::Unfilled { placeholder, .. } if placeholder == "owner"),
            "{error}"
        );
        let bad = SiteTarget {
            domain: "x.com\nUser=root".into(),
            ..site()
        };
        assert!(matches!(
            templates().render(&bad, 150, None),
            Err(TemplateError::Invalid(_))
        ));
    }

    #[test]
    fn renders_the_real_ops_templates() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ops/templates");
        if !dir.is_dir() {
            eprintln!("ops/templates is not there; skipping");
            return;
        }
        let files = SiteTemplates::from_dir(&dir, WebServer::Caddy)
            .unwrap()
            .render(&site(), 150, None)
            .unwrap();
        for file in [&files.web, &files.worker, &files.site, &files.scheduler, &files.timer] {
            assert!(!file.contents.contains("{{"), "{}", file.path);
        }
        assert!(files.web.contents.contains("SERVER_PORT=8001"));
        assert!(
            files
                .timer
                .contents
                .contains("OnCalendar=*:*:00\nAccuracySec=1s\nPersistent=false")
        );
        assert!(files.scheduler.contents.contains("Type=oneshot"));
        assert!(files.scheduler.contents.contains("TimeoutStartSec=10min"));
        assert!(
            files
                .scheduler
                .contents
                .contains("ExecStart=/home/site_1/app-example-com/current/app schedule:run")
        );
        for (unit, connections, weight) in [(&files.web, 10, 100), (&files.worker, 2, 50), (&files.scheduler, 2, 50)] {
            let text = &unit.contents;
            assert!(text.contains(&format!("Environment=DB_MAX_CONNECTIONS={connections}\n")));
            assert!(text.contains(&format!("CPUWeight={weight}\nIOWeight={weight}")));
            for line in [
                "Slice=sokmo-sites.slice",
                "MemoryHigh=70%",
                "MemoryMax=75%",
                "IPAddressDeny=169.254.169.254/32",
                "OOMScoreAdjust=500",
                "LimitNOFILE=65536",
                "ProtectProc=invisible",
                "SystemCallFilter=@system-service\nSystemCallFilter=~@privileged @resources",
            ] {
                assert!(text.contains(line), "{line}");
            }
            assert_eq!(
                text.contains("RestartSteps=5\nRestartMaxDelaySec=60s"),
                unit != &files.scheduler
            );
        }
        assert!(
            files
                .worker
                .contents
                .contains("ExecStopPost=-+/usr/sbin/sokmo-agent worker ended %n ${EXIT_CODE} ${EXIT_STATUS}\n")
        );
        let plan = SitePlan::new(&server("root"), &site(), &files, None).unwrap();
        let script = &plan.commands()[3].script;
        assert!(script.contains("cmp -s"));
        assert!(script.contains("systemctl enable --now 'app-example-com-scheduler.timer'"));
    }

    #[test]
    fn a_php_site_runs_in_the_same_sandbox() {
        let templates = SiteTemplates::from_dir(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ops/templates"),
            WebServer::Caddy,
        )
        .unwrap();
        let other = templates.render(&site(), 150, None).unwrap();
        let site = SiteTarget {
            runtime: Runtime::Php,
            php: Some(crate::php::PhpVersion::V8_4),
            ..site()
        };
        assert!(templates.render(&site, 150, None).is_err());
        let pool = PhpPool {
            processes: 8,
            ready: true,
        };
        let files = templates.render(&site, 150, Some(pool)).unwrap();
        for (php, other) in [
            (&files.web, &other.web),
            (&files.worker, &other.worker),
            (&files.scheduler, &other.scheduler),
        ] {
            let sandbox = &other.contents[other.contents.find("NoNewPrivileges").unwrap()..];
            for line in sandbox.lines().filter(|line| line.contains('=')) {
                assert!(php.contents.contains(&format!("{line}\n")), "{} {line}", php.path);
            }
            assert!(
                php.contents
                    .contains("SystemCallFilter=~symlink symlinkat io_uring_setup")
            );
            assert!(!other.contents.contains("symlink symlinkat"));
        }
        let artisan = "ExecStart=/usr/bin/php8.4 /home/site_1/app-example-com/current/artisan";
        assert!(files.web.contents.contains("ExecStart=/usr/sbin/php-fpm8.4 "));
        assert!(
            files
                .worker
                .contents
                .contains(&format!("{artisan} queue:work --max-time=3600\n"))
        );
        assert!(files.scheduler.contents.contains(&format!("{artisan} schedule:run\n")));
        assert!(files.scheduler.contents.contains("KillMode=process\n"));
        assert!(!files.worker.contents.contains("KillMode"));
        let php = files.php.unwrap();
        assert!(php.socket.contents.contains("SocketUser=caddy\nSocketMode=0600\n"));

        // Its own extensions are one line more in the web unit, the workers and the scheduler.
        let site = SiteTarget {
            php_extensions: extensions::PhpExtensions::of(["imagick"]).unwrap(),
            ..site
        };
        let with = templates.render(&site, 150, Some(pool)).unwrap();
        let line = format!("Environment=PHP_INI_SCAN_DIR=:{}\n", site.php_ini_folder().unwrap());
        for (with, without) in [
            (&with.web, &files.web),
            (&with.worker, &files.worker),
            (&with.scheduler, &files.scheduler),
        ] {
            assert_eq!(with.contents.matches(&line).count(), 1, "{}", with.path);
            assert_eq!(with.contents.replace(&line, ""), without.contents);
        }
        assert_eq!((&with.php.unwrap(), &with.site), (&php, &files.site));

        // The memory for one job is only in the units for background work.
        let mut limited = site.clone();
        limited.php_settings.job_memory = Some(256);
        let after = templates.render(&limited, 150, Some(pool)).unwrap();
        for (after, before) in [(&after.worker, &with.worker), (&after.scheduler, &with.scheduler)] {
            let lines = format!(
                "{}:{}\nEnvironment=SOKMO_JOB_MEMORY=256M\n",
                line.trim_end(),
                jobs::FOLDER
            );
            assert_eq!(after.contents, before.contents.replace(&line, &lines), "{}", after.path);
        }
        assert_eq!((&after.web, &after.site), (&with.web, &with.site));
        assert_eq!(after.php.unwrap(), php);
        assert!(php.pool.contents.contains("pm.max_children = 8\n"));
        assert!(files.site.contents.contains("unix//run/app-example-com-web.sock"));
        assert!(SitePlan::new(&server("root"), &site, &other, None).is_err());
    }

    #[tokio::test]
    async fn every_script_is_valid_sh_and_quotes_contents() {
        let mut nasty = templates();
        nasty.site.push_str("# it's $(reboot) `id`\n");
        let files = nasty.render(&site(), 150, None).unwrap();
        for user in ["root", "ubuntu"] {
            let plan = SitePlan::new(&server(user), &site(), &files, Some("APP_KEY=\n".into())).unwrap();
            for command in plan.commands() {
                let output = tokio::process::Command::new("sh")
                    .arg("-n")
                    .arg("-c")
                    .arg(&command.script)
                    .output()
                    .await
                    .unwrap();
                assert!(
                    output.status.success(),
                    "{}: {}",
                    command.key,
                    String::from_utf8_lossy(&output.stderr)
                );
                assert!(!command.display.contains("APP_KEY"));
            }
        }
        let root = SitePlan::new(&server("root"), &site(), &files, None).unwrap();
        assert!(
            root.commands()[0]
                .script
                .starts_with("set -eu\nexec runuser -u site_1 -- sh -c ")
        );
        assert!(
            root.commands()[1]
                .script
                .contains("\nsystemctl enable 'app-example-com-web.service'")
        );
        assert!(!root.commands()[1].script.contains("sudo"));
        let other = SitePlan::new(&server("ubuntu"), &site(), &files, None).unwrap();
        assert!(
            other.commands()[0]
                .script
                .starts_with("set -eu\nexec sudo -n -u site_1 /usr/bin/dash -c ")
        );
        assert!(other.commands()[2].script.starts_with("set -eu\nexec sudo -n sh -c "));
    }

    #[tokio::test]
    async fn the_write_lines_reproduce_the_file_exactly() {
        let dir = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("sokmo-engine-site-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = SiteFile {
            path: dir.join("x.caddy").display().to_string(),
            contents: "a 'quoted' $(line) `x` \\n\n%s %d\n".into(),
        };
        let command = RemoteCommand {
            key: "t".into(),
            script: format!("set -eu\n{}", write_file(&file)),
            display: String::new(),
            stdin: None,
            timeout: Duration::from_secs(5),
        };
        let exit = LocalRunner::new().run(&command).await.unwrap().wait().await.unwrap();
        assert!(exit.success());
        assert_eq!(std::fs::read_to_string(&file.path).unwrap(), file.contents);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn env_is_written_from_stdin_with_mode_600() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("sokmo-engine-env-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let site = SiteTarget {
            user: "site_1".into(),
            base_dir: dir.join("app-example-com").display().to_string(),
            ..site()
        };
        let secret = "DATABASE_URL=postgres://app:s3cret@127.0.0.1/app\n";
        let command = env_write_command(&server("ubuntu"), &site, secret, &[]).unwrap();
        assert!(!command.script.contains("s3cret") && !command.display.contains("s3cret"));
        assert!(!format!("{command:?}").contains("s3cret"));
        let exit = LocalRunner::new()
            .with_path(switch_user_stub(&dir))
            .run(&command)
            .await
            .unwrap()
            .wait()
            .await
            .unwrap();
        assert!(exit.success());
        let path = dir.join("app-example-com/shared/.env");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), secret);
        assert_eq!(
            std::fs::metadata(path.parent().unwrap()).unwrap().permissions().mode() & 0o777,
            0o750
        );
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The first deploy generates `APP_KEY` on the server, so the panel's copy of `.env` does not
    /// have it. Saving that copy must not drop the key: a new key would sign everyone out and
    /// make every encrypted value unreadable.
    #[tokio::test]
    async fn saving_env_keeps_the_app_key_the_server_generated() {
        let dir = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("sokmo-engine-env-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let site = SiteTarget {
            user: "site_1".into(),
            base_dir: dir.join("app-example-com").display().to_string(),
            ..site()
        };
        let env = dir.join("app-example-com/shared/.env");
        std::fs::create_dir_all(env.parent().unwrap()).unwrap();
        std::fs::write(&env, "APP_ENV=production\nAPP_KEY=base64:c2VydmVyLWtleQ==\n").unwrap();

        let path = switch_user_stub(&dir);
        let run = |contents: &'static str| {
            let (site, path) = (site.clone(), path.clone());
            async move {
                let seen = app_key_lines(&site, &path).await;
                let command = env_write_command(&server("ubuntu"), &site, contents, &seen).unwrap();
                let mut running = LocalRunner::new().with_path(&path).run(&command).await.unwrap();
                let mut lines = Vec::new();
                while let Some(line) = running.next_line().await {
                    lines.push(line.text);
                }
                assert!(running.wait().await.unwrap().success(), "{lines:?}");
                lines
            }
        };

        // No key, or an empty one: the server's key stays, and is never printed.
        for contents in ["APP_ENV=production\nAPP_DEBUG=false", "APP_KEY=\nAPP_DEBUG=false\n"] {
            let lines = run(contents).await;
            let saved = std::fs::read_to_string(&env).unwrap();
            assert_eq!(saved.matches("APP_KEY=").count(), 1, "{saved}");
            assert!(saved.contains("APP_KEY=base64:c2VydmVyLWtleQ==\n"), "{saved}");
            assert!(saved.contains("APP_DEBUG=false\n"), "{saved}");
            assert!(!lines.iter().any(|line| line.contains("c2VydmVyLWtleQ")), "{lines:?}");
        }

        // A key the owner sets on purpose replaces it.
        run("APP_KEY=base64:bmV3LWtleQ==\n").await;
        assert_eq!(std::fs::read_to_string(&env).unwrap(), "APP_KEY=base64:bmV3LWtleQ==\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The server cannot tell the end of the text from a connection that broke.
    #[tokio::test]
    async fn env_that_arrives_in_part_changes_nothing() {
        let dir = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("sokmo-engine-env-part-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let site = SiteTarget {
            user: "site_1".into(),
            base_dir: dir.join("app-example-com").display().to_string(),
            ..site()
        };
        let shared = dir.join("app-example-com/shared");
        let env = shared.join(".env");
        let old = "APP_KEY=base64:c2VydmVyLWtleQ==\nDATABASE_URL=postgres://app:old@127.0.0.1/app\n";
        let new = "APP_NAME=Überraschung\nDATABASE_URL=postgres://app:new@127.0.0.1/app\n";
        let path = switch_user_stub(&dir);
        let run = async |mut command: RemoteCommand, arrived: usize| {
            command.stdin.as_mut().unwrap().truncate(arrived);
            let mut running = LocalRunner::new().with_path(&path).run(&command).await.unwrap();
            let mut lines = Vec::new();
            while let Some(line) = running.next_line().await {
                lines.push(line.text);
            }
            (running.wait().await.unwrap().success(), lines.join("\n"))
        };

        // The first file of a new site.
        let first = || agent_directories(&site, old.to_owned()).unwrap();
        for arrived in [0, old.len() / 2] {
            let (saved, said) = run(first(), arrived).await;
            assert!(!saved && said.contains("The connection broke while saving."), "{said}");
            assert_eq!(
                std::fs::read_dir(&shared)
                    .unwrap()
                    .filter(|entry| {
                        entry
                            .as_ref()
                            .unwrap()
                            .file_name()
                            .to_string_lossy()
                            .starts_with(".env")
                    })
                    .count(),
                0
            );
        }
        assert!(run(first(), old.len()).await.0);
        assert_eq!(std::fs::read_to_string(&env).unwrap(), old);

        let seen = app_key_lines(&site, &path).await;
        let save = || env_write_command(&server("ubuntu"), &site, new, &seen).unwrap();
        for arrived in [0, new.len() / 2, new.len() - 1] {
            let (saved, said) = run(save(), arrived).await;
            assert!(!saved && said.contains(ENV_NOT_REPLACED), "{said}");
            assert_eq!(std::fs::read_to_string(&env).unwrap(), old);
            assert!(!shared.join(".env.sokmo-new").exists());
        }
        assert!(run(save(), new.len()).await.0);
        assert!(std::fs::read_to_string(&env).unwrap().starts_with(new));
        let _ = std::fs::remove_dir_all(&dir);
    }

    async fn app_key_lines(site: &SiteTarget, path: &str) -> Vec<String> {
        let command = app_key_command(site, false);
        let mut running = LocalRunner::new().with_path(path).run(&command).await.unwrap();
        let mut lines = Vec::new();
        while let Some(line) = running.next_line().await {
            lines.push(line.text);
        }
        assert!(running.wait().await.unwrap().success(), "the lines could not be read");
        lines
    }

    #[tokio::test]
    async fn a_failed_key_read_has_its_own_exit_beside_sudo_the_shell_and_a_link() {
        let (dir, site, env, path) = env_lab("read-exits");
        let read = async || {
            let command = app_key_command(&site, false);
            let mut running = LocalRunner::new().with_path(&path).run(&command).await.unwrap();
            while running.next_line().await.is_some() {}
            running.wait().await.unwrap().code
        };
        std::os::unix::fs::symlink("missing", &env).unwrap();
        assert_eq!(read().await, Some(3));
        std::fs::remove_file(&env).unwrap();
        std::fs::write(&env, "APP_KEY=value").unwrap();
        let bin = dir.join("stub-bin");
        write_stub(&bin.join("grep"), "exit 2");
        let failed_read = read().await;
        write_stub(&bin.join("sudo"), "exit 1");
        assert_eq!(read().await, Some(1));
        write_stub(&bin.join("sudo"), "exec sh -c 'if'");
        assert_eq!(read().await, Some(2));
        assert_eq!(failed_read, Some(4));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn every_line_that_may_give_an_app_key_is_found() {
        let (dir, site, env, path) = env_lab("find");
        for (text, found) in [
            ("", vec![]),
            ("APP_NAME=Shop\n# APP_KEY=old\n  #APP_KEY=old\n", vec![]),
            (
                "MY_APP_KEY=a\nAPP_KEYS=b\nAPP_KEY_OLD=c\nVITE=${APP_KEY}\nNOTE=\"the APP_KEY\"\n",
                vec![],
            ),
            ("APP_NAME=Shop\nAPP_KEY=a\n", vec!["2:APP_KEY=a"]),
            ("APP_KEY=a", vec!["1:APP_KEY=a"]),
            ("export APP_KEY=a # b\n", vec!["1:export APP_KEY=a # b"]),
            ("\t APP_KEY = a\r\nX=1\r\n", vec!["1:\t APP_KEY = a "]),
            ("'APP_KEY'=a\nAPP_KEY: b\n", vec!["1:'APP_KEY'=a", "2:APP_KEY: b"]),
            ("\u{feff}APP_KEY=a\n", vec!["1:\u{feff}APP_KEY=a"]),
            ("APP_KEY=\nAPP_KEY=a\n", vec!["1:APP_KEY=", "2:APP_KEY=a"]),
        ] {
            std::fs::write(&env, text).unwrap();
            assert_eq!(app_key_lines(&site, &path).await, found, "{text:?}");
        }
        std::fs::remove_file(&env).unwrap();
        assert!(app_key_lines(&site, &path).await.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Between the look and the write somebody can restore a copy, or put an old key back.
    #[tokio::test]
    async fn a_key_that_was_not_seen_is_never_replaced() {
        let (dir, site, env, path) = env_lab("moved");
        const NEW: &str = "APP_KEY=base64:bmV3LWtleQ==\n";
        let a = "APP_NAME=Shop\nAPP_KEY=base64:c2VydmVyLWtleQ==\n";
        for (seen, there, replaces) in [
            (None, None, true),
            (None, Some("APP_NAME=Shop\n"), true),
            (Some(a), Some(a), true),
            (Some("export APP_KEY=a # b\r\n"), Some("export APP_KEY=a # b\r\n"), true),
            // Another setting is no reason to stop.
            (Some(a), Some("APP_NAME=Other\nAPP_KEY=base64:c2VydmVyLWtleQ==\n"), true),
            (None, Some(a), false),
            (None, Some("export APP_KEY=a\n"), false),
            (Some("APP_KEY=\n"), Some(a), false),
            (Some(a), Some("APP_NAME=Shop\nAPP_KEY=base64:b3RoZXI=\n"), false),
            (Some(a), Some("APP_NAME=Shop\n"), false),
            (Some(a), None, false),
        ] {
            let put = |text: Option<&str>| match text {
                Some(text) => std::fs::write(&env, text).unwrap(),
                None => drop(std::fs::remove_file(&env)),
            };
            put(seen);
            let lines = app_key_lines(&site, &path).await;
            put(there);
            let command = env_write_command(&server("ubuntu"), &site, NEW, &lines).unwrap();
            assert!(!format!("{} {}", command.script, command.display).contains("c2Vydm"));
            let mut running = LocalRunner::new().with_path(&path).run(&command).await.unwrap();
            let mut said = Vec::new();
            while let Some(line) = running.next_line().await {
                said.push(line.text);
            }
            let ended = running.wait().await.unwrap();
            assert_eq!(ended.success(), replaces, "{seen:?} {there:?} {said:?}");
            let now = std::fs::read_to_string(&env).ok();
            if replaces {
                assert_eq!(now.as_deref(), Some(NEW));
            } else {
                assert_eq!(
                    (now.as_deref(), said),
                    (there, vec![ENV_KEY_MOVED.to_owned(), ENV_UNCHANGED.to_owned()])
                );
            }
            assert!(!env.with_file_name(".env.sokmo-new").exists());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A folder with a site, its `.env`, and a `PATH` for the scripts.
    fn env_lab(name: &str) -> (PathBuf, SiteTarget, PathBuf, String) {
        let dir = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("sokmo-engine-env-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let site = SiteTarget {
            user: "site_1".into(),
            base_dir: dir.join("app-example-com").display().to_string(),
            ..site()
        };
        let shared = dir.join("app-example-com/shared");
        std::fs::create_dir_all(&shared).unwrap();
        let path = switch_user_stub(&dir);
        (dir, site, shared.join(".env"), path)
    }

    #[tokio::test]
    async fn an_env_that_somebody_changed_on_the_server_is_not_replaced() {
        let dir = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("sokmo-engine-env-known-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let site = SiteTarget {
            user: "site_1".into(),
            base_dir: dir.join("app-example-com").display().to_string(),
            ..site()
        };
        let shared = dir.join("app-example-com/shared");
        std::fs::create_dir_all(&shared).unwrap();
        let env = shared.join(".env");
        let path = switch_user_stub(&dir);
        const KEY: &str = "APP_KEY=base64:c2VydmVyLWtleQ==\n";
        let old = "DATABASE_URL=postgres://app:secret@127.0.0.1/app\nNAME=\"A shop\"\n\n# end";
        let new = "DATABASE_URL=postgres://app:secret@127.0.0.1/app?host=/run\n";
        let with_key = format!("{old}\n{KEY}");
        for (on_server, known, replaces) in [
            (old.to_owned(), vec![old], true),
            (format!("{old}\n"), vec![old], true),
            // Either side can have the only key, wherever it stands and however it is written.
            (format!("{KEY}{old}"), vec![old], true),
            (old.to_owned(), vec![with_key.as_str()], true),
            (format!("{KEY}{old}"), vec![with_key.as_str()], true),
            (
                format!("APP_KEY=\"base64:c2VydmVyLWtleQ==\"\n{old}"),
                vec![with_key.as_str()],
                true,
            ),
            (
                format!("export APP_KEY=base64:c2VydmVyLWtleQ== # production\n{old}"),
                vec![with_key.as_str()],
                true,
            ),
            (new.to_owned(), vec![old, new], true),
            // Names that only look like it are settings as the others.
            (format!("MY_APP_KEY=a\n{old}"), vec![old], false),
            (format!("# APP_KEY=a\n{old}"), vec![old], false),
            (format!("NAME=\"the APP_KEY\"\n{old}"), vec![old], false),
            (old.replace("127.0.0.1", "db.example.com"), vec![old, new], false),
            (format!("{old}\nMAIL_HOST=own"), vec![old], false),
            (format!("{old}\n\n"), vec![old], false),
            (String::new(), vec![old], false),
        ] {
            std::fs::write(&env, &on_server).unwrap();
            let seen = app_key_lines(&site, &path).await;
            let command = env_replace_command(&server("ubuntu"), &site, new, &known, &seen).unwrap();
            assert!(!command.script.contains("secret") && !command.script.contains("c2Vydm"));
            let mut running = LocalRunner::new().with_path(&path).run(&command).await.unwrap();
            let mut said = Vec::new();
            while let Some(line) = running.next_line().await {
                said.push(line.text);
            }
            let ended = running.wait().await.unwrap();
            assert_eq!(ended.success(), replaces, "{on_server:?} {said:?}");
            let now = std::fs::read_to_string(&env).unwrap();
            if replaces {
                assert!(now.starts_with(new), "{now}");
            } else {
                let not_known = vec![ENV_NOT_KNOWN.to_owned(), ENV_UNCHANGED.to_owned()];
                assert_eq!((now, said), (on_server, not_known));
            }
            assert!(!shared.join(".env.sokmo-new").exists());
        }
        // Another key came after the look.
        std::fs::write(&env, format!("{KEY}{old}")).unwrap();
        let seen = ["1:APP_KEY=base64:b3RoZXI=".to_owned()];
        let command = env_replace_command(&server("ubuntu"), &site, new, &[old], &seen).unwrap();
        let mut running = LocalRunner::new().with_path(&path).run(&command).await.unwrap();
        assert_eq!(running.next_line().await.unwrap().text, ENV_KEY_MOVED);
        while running.next_line().await.is_some() {}
        assert!(!running.wait().await.unwrap().success());
        assert_eq!(std::fs::read_to_string(&env).unwrap(), format!("{KEY}{old}"));

        std::fs::remove_file(&env).unwrap();
        let command = env_replace_command(&server("ubuntu"), &site, new, &[old], &[]).unwrap();
        let mut running = LocalRunner::new().with_path(&path).run(&command).await.unwrap();
        while running.next_line().await.is_some() {}
        assert!(!running.wait().await.unwrap().success() && !env.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Only what the server says itself counts: the panel lets a permission to replace the key come back for it.
    #[tokio::test]
    async fn a_write_that_stops_says_that_nothing_changed_only_when_that_is_so() {
        // The tool that ends badly, what it does before, whether the server speaks of the old file, and what is there.
        for (stops, stub, says, stays) in [
            ("chmod", "exit 1", true, true),
            // Nobody can tell a rename that did nothing from one that ended badly after it.
            ("mv", "exit 1", false, true),
            ("mv", "/bin/mv \"$@\"\nexit 1", false, false),
            ("mv", "/bin/mv \"$@\"\nkill -9 $PPID", false, false),
        ] {
            let (dir, site, env, path) = env_lab(&format!("stops-{stops}"));
            let old = "APP_NAME=Shop\n";
            std::fs::write(&env, old).unwrap();
            write_stub(&dir.join("stub-bin").join(stops), stub);
            let command = env_write_command(&server("ubuntu"), &site, "APP_NAME=New\n", &[]).unwrap();
            let mut running = LocalRunner::new().with_path(&path).run(&command).await.unwrap();
            let mut said = Vec::new();
            while let Some(line) = running.next_line().await {
                said.push(line.text);
            }
            assert!(!running.wait().await.unwrap().success(), "{stub}");
            assert_eq!(said.iter().any(|line| line == ENV_UNCHANGED), says, "{stub}: {said:?}");
            assert_eq!(std::fs::read_to_string(&env).unwrap() == old, stays, "{stub}");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// A command whose connection broke can go on while the next one already writes.
    #[tokio::test]
    async fn two_saves_at_the_same_time_leave_a_whole_env_and_the_newer_one_wins() {
        let old = "APP_KEY=base64:c2VydmVyLWtleQ==\nAPP_NAME=First\n";
        let new = "APP_KEY=base64:c2VydmVyLWtleQ==\nAPP_NAME=Second\nAPP_URL=https://app.example.com\n";
        for (arrived, ends) in [(new.len() / 2, old), (new.len(), new)] {
            let dir = std::env::temp_dir()
                .canonicalize()
                .unwrap()
                .join(format!("sokmo-engine-env-twice-{}-{arrived}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let site = SiteTarget {
                user: "site_1".into(),
                base_dir: dir.join("app-example-com").display().to_string(),
                ..site()
            };
            let env = dir.join("app-example-com/shared/.env");
            let path = switch_user_stub(&dir);
            // The first save stops before its rename, and the second one right after it wrote its file.
            let wait = |name: &str, for_file: &str, nth: &str| {
                let at = dir.display();
                let body = format!(
                    "if {nth} mkdir {at}/{name}-1 2>/dev/null; then\n  while [ ! -e {at}/{for_file} ]; do sleep 0.02; done\nfi\nexec /usr/bin/env PATH=/usr/bin:/bin {name} \"$@\""
                );
                write_stub(&dir.join("stub-bin").join(name), &body);
            };
            wait("chmod", "first-goes-on", "");
            wait("wc", "second-goes-on", "!");
            let run = |contents: &'static str, arrived: usize, seen: &[String]| {
                let mut command = env_write_command(&server("ubuntu"), &site, contents, seen).unwrap();
                command.stdin.as_mut().unwrap().truncate(arrived);
                let runner = LocalRunner::new().with_path(&path);
                tokio::spawn(async move {
                    let mut running = runner.run(&command).await.unwrap();
                    while running.next_line().await.is_some() {}
                    running.wait().await.unwrap().success()
                })
            };
            let first = run(old, old.len(), &[]);
            while !dir.join("chmod-1").exists() {
                assert!(!first.is_finished(), "the first save never got to its file");
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let second = run(new, arrived, &["1:APP_KEY=base64:c2VydmVyLWtleQ==".to_owned()]);
            tokio::time::sleep(Duration::from_millis(300)).await;
            std::fs::write(dir.join("first-goes-on"), "").unwrap();
            assert!(first.await.unwrap());
            if arrived < new.len() {
                assert_eq!(
                    std::fs::read_to_string(&env).unwrap(),
                    old,
                    "never a part of the second"
                );
            }
            std::fs::write(dir.join("second-goes-on"), "").unwrap();
            assert_eq!(second.await.unwrap(), arrived == new.len());
            assert_eq!(std::fs::read_to_string(&env).unwrap(), ends);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[tokio::test]
    async fn setup_stops_at_a_rejected_caddy_file() {
        let files = templates().render(&site(), 150, None).unwrap();
        let plan = SitePlan::new(&server("root"), &site(), &files, None).unwrap();
        let runner = FakeRunner::new();
        runner.on_key(
            "site.caddy",
            FakeResponse::exit(3).stderr("Caddy rejected the site file, so the previous one was put back."),
        );
        let mut lines: Vec<OutputLine> = Vec::new();
        let outcome = run_site_setup(&plan, &runner, &mut |event| {
            if let crate::step::StepEvent::Output { line, .. } = event {
                lines.push(line);
            }
        })
        .await;
        let SiteSetupOutcome::Failed { position, step, .. } = outcome else {
            panic!("expected a failure")
        };
        assert_eq!((position, step), (3, "caddy"));
        assert_eq!(runner.keys(), ["site.directories", "site.units", "site.caddy"]);
        assert_eq!(lines.len(), 1);
    }
}
