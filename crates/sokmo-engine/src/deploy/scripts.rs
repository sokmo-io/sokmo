//! Shell commands for a release.
use super::*;

const RELEASE_CHECKS: &str = r#"
complete() {
  dir="releases/$1"
  [ ! -L "$dir" ] && [ -f "$dir/.sokmo-release" ] && [ ! -L "$dir/.sokmo-release" ] &&
    printf '%s\n' "$1" | cmp -s - "$dir/.sokmo-release" &&
    {app} &&
    views_present
}
linked() {
  complete "$1" && [ -L "releases/$1/.env" ] && [ -L "releases/$1/storage" ]
}
kept() {
  set --
  for marker in releases/*/.sokmo-release; do
    name=${marker#releases/}
    name=${name%/.sokmo-release}
    case "$name" in ''|*[!0-9a-f-]*) continue ;; esac
    printf '%s\n' "$name" | grep -Eq '^[0-9a-f]{7,64}(-[1-9][0-9]{0,19})?$' || continue
    if linked "$name"; then set -- "$@" "$marker"; fi
  done
  if [ "$#" -gt 0 ]; then
    markers=$(ls -1t "$@") || return 1
    for marker in $markers; do
      name=${marker#releases/}
      echo "${name%/.sokmo-release}"
    done
  fi
}
"#;

/// Deletes the releases that never went live, except the newest one: a second try of it needs no
/// download. A switch that was cut off can leave the mark on the live release, so that one and the one
/// before it (`$1`) stay too.
const PRUNE_NOT_LIVE: &str = r#"
prune_not_live() {
  live=''
  if [ -L current ]; then live=$(basename "$(readlink current)"); fi
  newest=''
  for mark in $(ls -1t releases/*/.sokmo-not-live 2>/dev/null || true); do
    name=${mark#releases/}
    name=${name%/.sokmo-not-live}
    printf '%s\n' "$name" | grep -Eq '^[0-9a-f]{7,64}(-[1-9][0-9]{0,19})?$' || continue
    if [ "$name" = "$folder" ] || [ "$name" = "$live" ] || [ "$name" = "$1" ]; then continue; fi
    if [ -z "$newest" ]; then newest=$name; continue; fi
    if rm -f -- "releases/$name/.sokmo-release" && rm -rf -- "releases/$name"; then
      echo "Removed release $name, which never went live"
    else
      echo "Could not remove release $name" >&2
    fi
  done
}
"#;

/// A page that was open before a deploy still asks for the scripts and styles it was built with. So the
/// release that goes live also gets those of the other releases that were live, as hard links, which take
/// no space. Only files with a hash in their name: another content always has another name.
/// `.sokmo-older-files` names what came from elsewhere. It is made anew each time and never handed on, so
/// the files of a release that is gone stay for a few deploys at most.
const OLDER_FILES: &str = r#"
older_files() {
  at=public/build/assets
  list="$rel/.sokmo-older-files"
  hashed='^[A-Za-z0-9_][A-Za-z0-9_.-]*-[A-Za-z0-9_-]{8}[.][a-z0-9]+([.](map|gz|br))?$'
  for dir in public public/build "$at"; do
    if [ -L "$rel/$dir" ]; then return 0; fi
  done
  if [ -f "$list" ]; then
    if [ -d "$rel/$at" ]; then
      grep -E "$hashed" "$list" | (cd "$rel/$at" && xargs rm -f --) || return 1
    fi
    rm -f -- "$list"
  fi
  for name in $(kept); do
    from="releases/$name"
    if [ "$name" = "$folder" ] || [ ! -d "$from/$at" ] || [ -L "$from/$at" ]; then continue; fi
    if [ -f "$from/.sokmo-not-live" ] && [ "$name" != "$previous" ]; then continue; fi
    not_its_own=/dev/null
    if [ -f "$from/.sokmo-older-files" ]; then not_its_own="$from/.sokmo-older-files"; fi
    find "$from/$at" -maxdepth 1 -type f | sed 's|.*/||' | grep -E "$hashed" | grep -vxF -f "$not_its_own" |
      while read -r file; do
        # A web server sends app.js.gz in place of app.js, so both have to come from one build.
        plain=${file%.gz}
        plain=${plain%.br}
        if [ -e "$rel/$at/$file" ] || [ -e "$rel/$at/$plain" ]; then continue; fi
        printf '%s\n' "$file"
      done > "$list.new"
    if [ ! -s "$list.new" ]; then continue; fi
    mkdir -p -- "$rel/$at" || return 1
    cat "$list.new" >> "$list" || return 1
    (cd "$from/$at" && xargs sh -c 'ln -- "$@" "$0"' "$base/$rel/$at") < "$list.new" || return 1
  done
  rm -f -- "$list.new"
  if [ -f "$list" ]; then
    echo "Kept $(wc -l < "$list" | tr -d ' ') scripts and styles of earlier releases for pages that are still open"
  fi
}
older_files || echo "Pages that are open now may miss their old scripts and styles." >&2
"#;

/// The build workflow writes one line, such as `Go 1.27.1`, next to the binary. Older builds have no such file.
const BUILT_WITH: &str = r#"
built_with() {
  file="releases/$folder/.sokmo-built-with"
  if [ -f "$file" ] && [ ! -L "$file" ]; then
    echo "sokmo:built_with=$(head -c 64 "$file" | head -n 1)"
  fi
}
"#;

const INTERRUPT_FAILED: &str = "schedule:interrupt failed; the scheduler picks up the release at the next minute.";

/// What a PHP release must hold. The archive comes from a build we do not control.
const PHP_RELEASE: &str = r#"for item in artisan vendor/autoload.php public/index.php; do
  [ -f "$tmp/$item" ] || fail "The artifact has no $item. Build it with composer install, and pack the app at its top level."
done
[ ! -L "$tmp/public" ] || fail "public in the artifact is a link. It must be a directory."
odd=$(find "$tmp" ! -type f ! -type d ! -type l | wc -l)
[ "$odd" -eq 0 ] || fail "The artifact has files that are not plain files, such as devices or pipes."
"#;

/// A web server follows links, and it can read more than a site may show, such as the certificates of other
/// sites. PHP could move a link from another folder into `public/`, so this holds for the whole release.
const PHP_LINKS_STAY_INSIDE: &str = r#"find "$rel" -type l -exec sh -c '
root=$(realpath -- "$1") || exit 1
shift
for link do
  to=$(realpath -m -- "$link") || to=
  case "$to" in
    "$root"/*) ;;
    *) printf "%s\n" "$link" | tr -d "[:cntrl:]" >&2; echo >&2; exit 1 ;;
  esac
done' sh "$base" {} + || fail "The release has a link that leads out of the site (above). Remove it from the build."
"#;

/// Caches from the build or from an earlier environment must not decide which database is migrated.
/// The release that serves keeps its own until `optimize` replaces them, and migrates without it, see
/// [`MIGRATE_CONFIG`](crate::laravel_php::MIGRATE_CONFIG).
const PHP_PREPARE: &str = r#"mkdir -p -- "$rel/bootstrap/cache"
rm -f -- "$rel/{migrate_config}"
if [ ! -L current ] || [ "$(basename "$(readlink current)")" != "$folder" ]; then
  rm -f -- "$rel/bootstrap/cache/config.php" "$rel/bootstrap/cache/events.php" "$rel"/bootstrap/cache/routes-*.php
fi
setfacl -m u:{user}:x -- "$rel"
setfacl -R -m u:{user}:rX,d:u:{user}:rx -- "$rel/public"
"#;

impl Scripts {
    pub(super) fn command(&self, key: &str, script: String, display: String, timeout: Duration) -> RemoteCommand {
        RemoteCommand {
            key: format!("deploy.{key}"),
            script,
            display,
            stdin: None,
            timeout,
        }
    }

    /// A whole script that runs `body` as the app user.
    pub(super) fn as_app(&self, body: String) -> String {
        format!("set -eu\nexec {} -c {}\n", self.app_prefix(), quote(&body))
    }

    /// What runs a command as the site's user.
    fn app_prefix(&self) -> String {
        as_user_prefix(self.root, &self.site.user)
    }

    /// One line that runs `body` in a child shell as the app user.
    pub(super) fn app_line(&self, body: &str) -> String {
        format!("{} -c {}", self.app_prefix(), quote(body))
    }

    /// The lines every script starts with. `folder` may be empty for scripts that do not need it.
    pub(super) fn header(&self, folder: &str) -> String {
        format!(
            "set -eu\n\
             umask 027\n\
             fail() {{ printf '%s\\n' \"$*\" >&2; exit 1; }}\n\
             base={base}\n\
             bin={bin}\n\
             folder={folder}\n\
             rel=\"releases/$folder\"\n\
             cd \"$base\" || fail \"The site directory $base does not exist.\"\n\
             views_present() {{ {views}; }}\n\
             {checks}\n",
            base = quote(&self.site.base_dir),
            bin = quote(&self.site.binary_name),
            folder = quote(folder),
            checks = RELEASE_CHECKS.replace(
                "{app}",
                if self.site.php.is_some() {
                    r#"[ -f "$dir/artisan" ] && [ -f "$dir/vendor/autoload.php" ] &&
    [ -d "$dir/public" ] && [ ! -L "$dir/public" ] && [ -f "$dir/public/index.php" ]"#
                } else {
                    r#"[ -x "$dir/$bin" ] && [ -d "$dir/public" ]"#
                }
            ),
            views = if self.site.runtime == Runtime::Rust {
                r#"[ -d "$dir/resources/views" ]"#
            } else {
                ":"
            },
        )
    }

    /// `built_here` is the build on this server that made the release.
    pub(super) fn download(&self, release: &Release, built_here: Option<&str>) -> String {
        let folder = release_folder(&release.sha, release.build_id);
        let Some(url) = release.artifact_url.as_deref().or(built_here) else {
            return self.as_app(format!(
                r#"{}{BUILT_WITH}complete "$folder" || fail "Release $folder is no longer complete."
echo "Release $folder is already on the server."
built_with
"#,
                self.header(&folder)
            ));
        };
        let scheme = if url.starts_with("file:") { "=file" } else { "=https" };
        let rust = self.site.runtime == Runtime::Rust;
        let app_check = if self.site.php.is_some() {
            PHP_RELEASE
        } else {
            r#"[ -f "$tmp/$bin" ] || fail "The artifact has no file named $bin at its top level."
chmod 0755 "$tmp/$bin"
[ -d "$tmp/public" ] || fail "The artifact has no public/ directory."
"#
        };
        let views_check = if rust {
            "[ -d \"$tmp/resources/views\" ] || fail \"The artifact has no resources/views/ directory, which a Laravel for Rust app reads at runtime.\"\n"
        } else {
            ""
        };
        let source = match built_here {
            Some(_) => FROM_BUILD.to_owned(),
            None => include_str!("download.sh").replace("{scheme}", scheme),
        };
        let body = self.unpack(release, &folder, &source, app_check, views_check);
        match built_here {
            // The packed release goes when it is unpacked, and with the next build when this is cut off.
            Some(build) => format!(
                "set -eu\n{HELPER} build take {build} | {}\n{HELPER} build drop {build}\n",
                self.app_line(&body)
            ),
            None => self.as_app(body),
        }
    }

    fn unpack(&self, release: &Release, folder: &str, source: &str, app_check: &str, views_check: &str) -> String {
        format!(
            r#"{header}{BUILT_WITH}{PRUNE_NOT_LIVE}mkdir -p releases shared/storage
# Partial downloads that a killed deploy left behind.
find releases -maxdepth 1 -name '.partial-*' -mmin +1440 -exec rm -rf {{}} + 2>/dev/null || true
# The migration of an earlier deploy can still run, and it needs its release.
(
  flock -n 9 && {rests} || exit 0
  prune_not_live ''
) 9< releases
if [ -f "$rel/.sokmo-release" ]; then
  if complete "$folder"; then
    echo "Release $folder is already on the server; using it as it is."
    built_with
    exit 0
  fi
  echo "Release $folder is on the server but incomplete; downloading it again."
fi
not_live() {{
  if [ -L current ] && [ "$(basename "$(readlink current)")" = "$folder" ]; then
    fail "current points at the incomplete release $folder. Point it at a complete release first."
  fi
}}
not_live
tmp="releases/.partial-$folder"
rm -rf -- "$tmp"
mkdir -- "$tmp"
trap 'rm -rf -- "$tmp"' EXIT
trap 'exit 1' HUP INT TERM
{source}echo "Downloaded $(wc -c < "$tmp/.artifact" | tr -d ' ') bytes"
want={sha256}
if [ -n "$want" ]; then
  if command -v sha256sum >/dev/null 2>&1; then
    got=$(sha256sum "$tmp/.artifact" | cut -d ' ' -f 1)
  else
    got=$(shasum -a 256 "$tmp/.artifact" | cut -d ' ' -f 1)
  fi
  [ "$got" = "$want" ] || fail "The artifact does not match the SHA-256 digest its build recorded ($want), so it was changed or damaged on the way. Not deploying it."
  echo "The artifact matches the SHA-256 digest its build recorded"
fi
if unzip -tq "$tmp/.artifact" >/dev/null 2>&1; then
  mkdir -- "$tmp/.unzipped"
  unzip -q "$tmp/.artifact" -d "$tmp/.unzipped"
  set -- "$tmp"/.unzipped/*.tar.gz
  if [ "$#" -eq 1 ] && [ -f "$1" ]; then
    tar -xzf "$1" -C "$tmp"
  else
    cp -R "$tmp/.unzipped/." "$tmp/"
  fi
  rm -rf -- "$tmp/.unzipped"
else
  tar -xzf "$tmp/.artifact" -C "$tmp"
fi
rm -f -- "$tmp/.artifact"
{app_check}{views_check}rm -f -- "$tmp/.sokmo-release"
printf '%s\n' "$folder" > "$tmp/.sokmo-release"
rm -rf -- "$tmp/.sokmo-not-live" "$tmp/.sokmo-older-files"
: > "$tmp/.sokmo-not-live"
if [ -e "$rel" ] || [ -L "$rel" ]; then
  # Another command can use what is there, or can have repaired it during the download.
  {lock}{rests} || {STILL_RUNNING}
  if complete "$folder"; then
    echo "Release $folder is already on the server; using it as it is."
    built_with
    exit 0
  fi
  not_live
  rm -rf -- "$rel"
fi
mv -T -- "$tmp" "$rel"
trap - EXIT HUP INT TERM
echo "Release $folder is ready in $rel"
built_with
"#,
            header = self.header(folder),
            rests = artisan_rests(&self.site),
            lock = lock_releases(5),
            sha256 = quote(release.artifact_sha256.as_deref().unwrap_or_default()),
        )
    }
    pub(super) fn link_shared(&self, folder: &str) -> String {
        let php = self.site.php.is_some();
        let (prepare, new_key) = if php {
            (
                format!(
                    "{PHP_LINKS_STAY_INSIDE}{}",
                    PHP_PREPARE
                        .replace("{user}", self.web_server.user())
                        .replace("{migrate_config}", crate::laravel_php::MIGRATE_CONFIG)
                ),
                "  key=base64:$(head -c 32 /dev/urandom | base64)\n",
            )
        } else {
            (
                String::new(),
                r#"  out=$(cd "$rel" && "./$bin" key:generate --show </dev/null)
  key=$(printf '%s\n' "$out" | tail -n 1)
"#,
            )
        };
        let body = format!(
            r#"{header}complete "$folder" || fail "Release $folder was not downloaded completely."
[ -f shared/.env ] || fail "shared/.env is missing. Save the site's environment before deploying."
key_given() {{
  lines=$(LC_ALL=C grep -aE '{APP_KEY_GIVEN}' shared/.env) || return
  printf '%s\n' "$lines" | LC_ALL=C grep -aqvE '{APP_KEY_EMPTY}'
}}
key_missing=0
key_given || key_missing=$?
[ "$key_missing" -le 1 ] || fail "Sokmo cannot read shared/.env as the site's user. Check who owns the file."
mkdir -p shared/storage
for item in .env storage; do
  if [ -L "$rel/$item" ] && [ "$(readlink "$rel/$item")" = "$base/shared/$item" ]; then
    continue
  fi
  rm -rf -- "$rel/$item"
  ln -s "$base/shared/$item" "$rel/$item"
done
echo "Linked shared/.env and shared/storage into $rel"
{prepare}{LOCK_ENV}if [ "$key_missing" -eq 1 ] && ! key_given; then
{new_key}  case "$key" in
    base64:?*) ;;
    *) fail "key:generate --show did not print a key." ;;
  esac
  (umask 077; {{ LC_ALL=C grep -avE '{APP_KEY_LINE}' shared/.env || [ $? -eq 1 ]; printf 'APP_KEY=%s\n' "$key"; }} > shared/.env.sokmo-new)
  mv -f shared/.env.sokmo-new shared/.env
  echo "Generated APP_KEY on the server and saved it in shared/.env. It is not shown here."
fi
"#,
            header = self.header(folder),
        );
        if php {
            let check = self.task(folder, ReleaseTask::Check);
            format!("set -eu\n{}\n{check}\n", self.app_line(&body))
        } else {
            self.as_app(body)
        }
    }

    pub(super) fn task(&self, folder: &str, task: ReleaseTask) -> String {
        crate::agent::release_task(self.site.id, folder, task)
    }

    /// How much longer a command may take when it also runs `task`, which only PHP sites have.
    pub(super) fn time_of(&self, task: ReleaseTask) -> Duration {
        if self.site.php.is_some() {
            task.limit()
        } else {
            Duration::ZERO
        }
    }

    /// Removes the good releases beyond the newest ones. Only for a release that passed its health check:
    /// one that is taken back must not have pushed out another.
    pub(super) fn prune_command(&self, folder: &str, previous: Option<&str>) -> RemoteCommand {
        let body = format!(
            r#"{header}{lock}previous={previous}
for name in {never_worked}; do
  if [ "$name" != "$folder" ] && [ -f "releases/$name/.sokmo-release" ]; then
    : > "releases/$name/.sokmo-not-live"
  fi
done
n=0
for name in $(kept); do
  if [ -f "releases/$name/.sokmo-not-live" ]; then continue; fi
  n=$((n + 1))
  if [ "$n" -le {keep} ] || [ "$name" = "$folder" ] || [ "$name" = "$previous" ]; then
    continue
  fi
  # The marker goes first, so a prune cut short never leaves a release that looks complete.
  if rm -f -- "releases/$name/.sokmo-release" && rm -rf -- "releases/$name"; then
    echo "Removed old release $name"
  else
    echo "Could not remove old release $name" >&2
  fi
done
"#,
            header = self.header(folder),
            lock = lock_releases(SWITCH_WAITS),
            previous = quote(previous.unwrap_or_default()),
            never_worked = self
                .never_worked
                .iter()
                .map(|name| quote(name))
                .collect::<Vec<_>>()
                .join(" "),
            keep = self.keep_releases,
        );
        let display = "remove old releases".to_owned();
        self.command("prune", self.as_app(body), display, self.prune_timeout())
    }

    pub(super) fn switch_step(&self, position: &mut u8, folder: &str, kept: bool) -> Change {
        let body = format!(
            r#"{header}{PRUNE_NOT_LIVE}{lock}linked "$folder" || fail "Release $folder was not downloaded completely, so current stays where it is."
{links}previous=''
if [ -L current ]; then
  previous=$(basename "$(readlink current)")
  if ! linked "$previous"; then
    echo "current pointed at $previous, which is not a complete release, so there is nothing to roll back to."
    previous=''
  fi
elif [ -e current ]; then
  fail "current is not a symlink. Move it away by hand."
fi
echo "sokmo:previous=$previous"
{OLDER_FILES}touch "$rel/.sokmo-release"
rm -f -- "$rel/.sokmo-not-live"
ln -sfn "$rel" current.sokmo-new
mv -T -- current.sokmo-new current
rm -f -- {GOING_BACK}
echo "sokmo:switched"
echo "sokmo:switched_at=$(date +%s)"
echo "current now points at $rel"
prune_not_live "$previous"
"#,
            header = self.header(folder),
            lock = lock_releases(SWITCH_WAITS),
            links = self.links_stay_inside(),
        );
        let label = if kept {
            "Switch to the chosen release"
        } else {
            "Switch to the new release"
        };
        let mut step = self.step(
            position,
            keys::SWITCH,
            label,
            self.as_app(body),
            format!("ln -sfn releases/{folder} current.sokmo-new && mv -T current.sokmo-new current"),
            self.command_timeout,
        );
        if kept && !self.tries && self.site.php.is_some() {
            step.command = self.prepared_again(folder, step.command);
            let mark = self.app_line(&format!("{}: > {GOING_BACK}\n", self.header(folder)));
            step.command.script = format!("set -eu\n{mark}\n{}", step.command.script);
        }
        Change::Switch(step)
    }

    /// What somebody wrote travels on standard input, so no process list has it.
    pub(super) fn own_step(
        &self,
        position: &mut u8,
        key: &'static str,
        label: &'static str,
        folder: &str,
        own: &str,
    ) -> Result<CommandStep, PlanError> {
        if self.site.php.is_none() || !self.agent || !crate::build::is_command(own) {
            return Err(ValidationError::Job.into());
        }
        let mut step = self.step(
            position,
            key,
            label,
            format!("{HELPER} site command {} {folder}", self.site.id),
            "your own command".into(),
            OWN_COMMAND_TIMEOUT,
        );
        step.command.stdin = Some(own.as_bytes().to_vec());
        Ok(step)
    }

    pub(super) fn trial_step(&self, position: &mut u8, folder: &str, kept: bool) -> Result<CommandStep, PlanError> {
        let label = if kept {
            "Try the chosen release"
        } else {
            "Try the new release"
        };
        let mut display = format!("GET {} from releases/{folder} on this server", self.site.health_path);
        if kept && let Some(version) = self.site.php {
            display = format!("{}; {display}", ReleaseTask::Optimize.display(version));
        }
        let mut step = self.step(
            position,
            keys::TRY_RELEASE,
            label,
            trial::command(self.site.id, folder, &self.site.health_path)?,
            display,
            trial::LONGEST,
        );
        if kept {
            step.command = self.prepared_again(folder, step.command);
        }
        Ok(step)
    }

    /// Whether the release of a failed trial is the one that serves. Any other gets the mark when it is `bad`.
    pub(super) fn after_trial_command(&self, folder: &str, bad: bool) -> RemoteCommand {
        let mark = if bad {
            "if [ -d \"$rel\" ]; then : > \"$rel/.sokmo-not-live\"; fi\n"
        } else {
            ""
        };
        let body = format!(
            r#"{header}if [ -L current ] && [ "$(basename "$(readlink current)")" = "$folder" ]; then
  echo "sokmo:tried=live"
  exit 0
fi
echo "sokmo:tried=other"
{mark}"#,
            header = self.header(folder),
        );
        let display = format!("look whether releases/{folder} is live");
        self.command("after_trial", self.as_app(body), display, self.command_timeout)
    }

    /// `storage:link` makes the links the app's configuration names, so they are checked again.
    fn links_stay_inside(&self) -> &'static str {
        if self.site.php.is_some() {
            PHP_LINKS_STAY_INSIDE
        } else {
            ""
        }
    }

    /// Checks and caches a kept PHP release before `command`.
    fn prepared_again(&self, folder: &str, mut command: RemoteCommand) -> RemoteCommand {
        let kept = format!(
            "{}linked \"$folder\" || fail \"Release $folder is not complete, so current stays where it is.\"\n{}",
            self.header(folder),
            self.links_stay_inside(),
        );
        // The app's own output must not pass for what `command` prints on standard output.
        command.script = format!(
            "set -eu\n{}\n{} >&2\n{} >&2\n{}",
            self.app_line(&kept),
            self.task(folder, ReleaseTask::Check),
            self.task(folder, ReleaseTask::Optimize),
            command.script,
        );
        command.timeout += self.time_of(ReleaseTask::Check) + self.time_of(ReleaseTask::Optimize);
        command
    }

    pub(super) fn unit(&self, action: &str) -> String {
        format!("{HELPER} unit {} {action}", self.site.id)
    }

    /// PHP workers get the new release. The web server reads it from the next request on, so a
    /// deploy only makes sure that it runs. A reload is the way back: the PHP that runs serves the older
    /// release too, so the check of uploaded files must not stop it.
    fn php_restart_lines(&self, reload: bool) -> String {
        let (web, done) = if reload {
            let reload = format!(
                "code=0\nsaid=$({} 2>&1) || code=$?\n[ -z \"$said\" ] || printf '%s\\n' \"$said\" >&2\n\
                 case \"$code $said\" in\n'0 '*) ;;\n*{}*) echo 'PHP was not reloaded and goes on.' >&2 ;;\n\
                 *) exit \"$code\" ;;\nesac",
                self.unit("reload web"),
                quote(crate::uploads::UNUSABLE),
            );
            (reload, "reloaded")
        } else {
            (self.unit("start web"), "started if it was not running")
        };
        format!(
            "{}\n{web}\necho {}\n",
            self.unit("restart workers"),
            quote(&format!(
                "Restarted {}; {} {done}",
                self.site.worker_units().join(", "),
                self.site.web_unit(),
            )),
        )
    }

    fn restart_units(&self) -> String {
        if self.agent {
            return self.unit("restart all");
        }
        let sudo = if self.root { "" } else { "sudo -n " };
        let units = self
            .site
            .app_units()
            .iter()
            .map(|unit| quote(unit))
            .collect::<Vec<_>>()
            .join(" ");
        format!("{sudo}systemctl restart {units}")
    }

    /// For Go, `queue:restart`, then `systemctl restart` for both units.
    ///
    /// `queue:restart` stores a new signal that every worker compares with the one it started
    /// with. Sent first, it reaches only the old worker, which systemd replaces anyway; sent
    /// after, it would make the worker that just started on the new release quit again. It only
    /// matters for workers Sokmo does not run, so a failure (such as a cache that keeps nothing)
    /// is a warning, not a reason to roll back.
    fn restart_lines(&self) -> String {
        let units = self.site.app_units();
        let mut lines = String::new();
        if self.site.runtime == Runtime::Go {
            let body = format!(
                "{}cd \"$base/current\"\n\"./$bin\" queue:restart </dev/null || echo {} >&2\n",
                self.header(""),
                quote("queue:restart failed; the workers are restarted by systemd anyway."),
            );
            lines.push_str(&self.app_line(&body));
            lines.push('\n');
        }
        lines.push_str(&format!(
            "{}\necho {}\n",
            self.restart_units(),
            quote(&format!("Restarted {}", units.join(", "))),
        ));
        lines
    }

    pub(super) fn restart_step(&self, position: &mut u8, reload: bool) -> Change {
        let label = "Restart the app and workers";
        let timeout = self.command_timeout.max(crate::site::UNIT_RESTART_TIMEOUT);
        if self.site.php.is_some() {
            let web = if reload { "reload web" } else { "start web" };
            let display = format!("{}; {}", self.unit("restart workers"), self.unit(web));
            let script = format!("set -eu\n{}", self.php_restart_lines(reload));
            return Change::Restart(self.step(position, keys::RESTART, label, script, display, timeout));
        }
        let mut display = String::new();
        if self.site.runtime == Runtime::Go {
            display.push_str(&format!("./{} queue:restart; ", self.site.binary_name));
        }
        display.push_str(&self.restart_units());
        let script = format!("set -eu\n{}", self.restart_lines());
        Change::Restart(self.step(position, keys::RESTART, label, script, display, timeout))
    }

    /// `schedule:interrupt` only writes a signal to the cache for a `schedule:run` that repeats
    /// sub-minute tasks. A failure (such as a cache that keeps nothing) says nothing about the
    /// release, so it is a warning: the scheduler picks the new release up at the next minute.
    fn interrupt_body(&self) -> String {
        format!(
            "{}cd \"$base/current\"\n\"./$bin\" schedule:interrupt </dev/null || echo {} >&2\n",
            self.header(""),
            quote(INTERRUPT_FAILED),
        )
    }

    fn php_interrupt_line(&self) -> String {
        format!(
            "{} >&2 || echo {} >&2\n",
            self.task(crate::agent::CURRENT, ReleaseTask::Interrupt),
            quote(INTERRUPT_FAILED),
        )
    }

    pub(super) fn interrupt_step(&self, position: &mut u8) -> Change {
        let (script, display) = match self.site.php {
            Some(version) => (
                format!("set -eu\n{}", self.php_interrupt_line()),
                ReleaseTask::Interrupt.display(version),
            ),
            None => (
                self.as_app(self.interrupt_body()),
                format!("./{} schedule:interrupt", self.site.binary_name),
            ),
        };
        Change::Interrupt(self.step(
            position,
            keys::SCHEDULE_INTERRUPT,
            "Interrupt the scheduler",
            script,
            display,
            self.command_timeout + self.time_of(ReleaseTask::Interrupt),
        ))
    }

    pub(super) fn rollback(&self, previous: &str, failed: &str) -> String {
        let switch_back = format!(
            r#"{header}{lock}linked "$folder" || fail "The previous release $folder is gone, so there is nothing to go back to."
ln -sfn "$rel" current.sokmo-new
echo "sokmo:restoring"
mv -T -- current.sokmo-new current
echo "sokmo:switched"
echo "sokmo:switched_at=$(date +%s)"
if [ -f "$rel/.sokmo-release" ]; then touch "$rel/.sokmo-release"; fi
if [ -d releases/{failed} ]; then : > releases/{failed}/.sokmo-not-live || true; fi
echo "current points back at $rel"
"#,
            header = self.header(previous),
            lock = lock_releases(SWITCH_WAITS),
            failed = quote(failed),
        );
        let switch_back = self.app_line(&switch_back);
        if self.site.php.is_some() {
            // It served until this deploy, so a failure here must not stop the way back.
            return format!(
                "set -eu\n{switch_back}\n{} >&2 || echo 'artisan optimize failed in the previous release.' >&2\n{}{}",
                self.task(previous, ReleaseTask::Optimize),
                self.php_restart_lines(true),
                self.php_interrupt_line(),
            );
        }
        format!(
            "set -eu\n{switch_back}\n{restart}{interrupt}\n",
            restart = self.restart_lines(),
            interrupt = self.app_line(&self.interrupt_body()),
        )
    }
}
