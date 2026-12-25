#!/usr/bin/env bash
# Install (or upgrade) the Sokmo panel on a fresh Ubuntu 24.04 or 26.04 LTS server.
#
#   tag=v0.1.0  # Replace with the reviewed release tag.
#   curl -fsSL "https://raw.githubusercontent.com/sokmo-io/sokmo/$tag/ops/install.sh" |
#       sudo bash -s -- --version "$tag" --domain panel.example.com --email you@example.com
#
# Options:
#   --domain <host>   the panel's domain; its DNS must point at this server for HTTPS (required)
#   --email <addr>    your contact address for Let's Encrypt (optional); it sends no warning before a
#                     certificate expires
#   --web-server <n>  the web server in front of the panel, nginx or caddy (default: nginx). It is
#                     chosen at the first install, and every later run keeps it
#   --version <tag>   a release tag such as v0.1.0 (default: the newest panel release)
#   --repo <o/name>   the GitHub repository to download from (default: sokmo-io/sokmo)
#
# What it does: checks the release signature and SHA-256 sum, runs the
# provision steps (packages, PostgreSQL 18, firewall, web server) from that release,
# creates the `sokmo-panel` user and the panel's database, writes .env with a new
# APP_KEY, migrates, and starts the panel under systemd behind the web server. An upgrade
# saves the database in /var/backups/sokmo first. It also installs the updater (ops/update.sh),
# which lets the panel ask for a newer release.
#
# Rerunning is safe and upgrades in place: .env, the database and storage are
# kept, and the last five releases stay on disk. A run that stopped halfway
# continues where it can: a first install keeps the key and password it made, and
# an upgrade that never got healthy still knows which release to go back to.
#
# Exit codes: 0 ok · 1 unexpected failure · 2 bad input or server not supported
#             3 a check failed (download checksum, migration, health check)
#             128+n stopped by signal n
set -Eeuo pipefail
umask 022

repo=sokmo-io/sokmo
version=latest
domain=
email=
web_server=
# Only for the updater: a folder with a release that it already checked (see parse_args), and whether
# this run shows its progress to the panel.
verified=
updating=

# The panel runs as its own account. `sokmo` is the account the panel logs in as
# on the servers it manages, so a server that also runs the panel keeps the two
# apart. The panel's database and role are named sokmo.
user=sokmo-panel
app_dir=/home/sokmo-panel/panel
db=sokmo
binary=sokmo
port=8000
asset=sokmo-linux-x86_64.tar.gz
keep_releases=5
# Only root can read this directory. `previous` in it holds the name and units of the release that
# served before this upgrade, and exists only until the new release is healthy.
state_dir=/var/lib/sokmo-installer
rollback_dir=$state_dir/previous
# What the last good install used. The updater reads it as data.
settings=$state_dir/settings
# There while the web server may not have taken the panel's new site: the file, and the name that the old
# one has now, or `none`.
site_note=$state_dir/site-before
# The web server of the first install. An installation from before there was a choice has no such file.
web_server_file=$state_dir/web-server
backup_dir=/var/backups/sokmo
keep_backups=3
# The updater's scripts, and the progress it shows to the panel.
updater_dir=/usr/local/lib/sokmo-update
update_dir=/var/lib/sokmo-update

# A lost SSH session must not stop a rollback, so a failed write is ignored.
info() { printf '[info] %s\n' "$*" || true; }
ok() { printf '[ok] %s\n' "$*" || true; }
warn() { printf '[warn] %s\n' "$*" || true; }
fail() {
    local code=$1
    shift
    printf '[err] %s\n' "$*" >&2 || true
    exit "$code"
}
on_error() { printf '[err] install: line %s: "%s" exited with %s\n' "$1" "$2" "$3" >&2 || true; }
trap 'on_error "$LINENO" "$BASH_COMMAND" "$?"' ERR

# BEGIN UBUNTU CHECK
check_ubuntu() {
    unset ID VERSION_ID VERSION_CODENAME PRETTY_NAME
    if [ -r /etc/os-release ]; then
        # shellcheck source=/dev/null
        . /etc/os-release
    fi
    os_name=${PRETTY_NAME:-${ID:-an unknown OS}${VERSION_ID:+ $VERSION_ID}}
    case "${ID:-}:${VERSION_ID:-}" in
        ubuntu:24.04|ubuntu:26.04) return 0 ;;
    esac
    printf '[err] Sokmo supports Ubuntu 24.04 and 26.04 LTS. This server runs %s.\n' "$os_name" >&2
    return 2
}
# END UBUNTU CHECK

usage() {
    cat <<'USAGE'
Usage: install.sh --domain <host> [--email <addr>] [--web-server nginx|caddy] [--version <tag>]
                  [--repo <owner/name>]

  --domain      the panel's domain; its DNS must point at this server (required)
  --email       your contact address for Let's Encrypt (optional); it sends no warning before a
                certificate expires
  --web-server  what serves the panel, nginx or caddy (default: nginx); it cannot be changed later
  --version     a release tag such as v0.1.0 (default: the newest panel release)
  --repo        the GitHub repository to download from (default: sokmo-io/sokmo)
USAGE
}

parse_args() {
    while (($# > 0)); do
        case $1 in
            -h | --help)
                usage
                exit 0
                ;;
            # An older release's updater calls this script with --verified, --version, --domain and
            # --email, and with the lock on descriptor 9. Keep that working.
            --domain | --email | --web-server | --version | --repo | --verified)
                (($# >= 2)) || fail 2 "$1 needs a value."
                case $1 in
                    --domain) domain=$2 ;;
                    --email) email=$2 ;;
                    --web-server) web_server=${2:-none} ;;
                    --version) version=$2 ;;
                    --repo) repo=$2 ;;
                    --verified) verified=$2 updating=1 ;;
                    *) ;;
                esac
                shift 2
                ;;
            *)
                usage >&2
                fail 2 "Unknown option: $1"
                ;;
        esac
    done

    domain=${domain,,}
    [[ -n $domain ]] || fail 2 "--domain is required (for example --domain panel.example.com)."
    [[ $domain =~ ^([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}$ ]] ||
        fail 2 "--domain is not a hostname: $domain"
    # No spaces, quotes or braces: the address goes into the web server's configuration as one token.
    # shellcheck disable=SC2016 # the backtick is a literal character here
    local email_re='^[^[:space:]@{}"`]+@[^[:space:]@{}"`]+\.[^[:space:]@{}"`]+$'
    if [[ -n $email && ! $email =~ $email_re ]]; then
        fail 2 "--email is not an email address: $email"
    fi
    [[ -z $web_server || $web_server == caddy || $web_server == nginx ]] ||
        fail 2 "--web-server must be caddy or nginx: $web_server"
    [[ $repo =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] || fail 2 "--repo must look like owner/name: $repo"
    [[ $version == latest || $version =~ ^v?[0-9]+\.[0-9]+\.[0-9]+([-+][0-9A-Za-z.-]+)?$ ]] ||
        fail 2 "--version must be a release tag such as v0.1.0: $version"
    [[ -z $verified || (-f $verified/checksum && -d $verified/release && -d $verified/ops) ]] ||
        fail 2 "--verified is only for the updater."
}

check_server() {
    [[ $EUID -eq 0 ]] || fail 2 "Run the installer as root (with sudo)."
    check_ubuntu || exit 2
    [[ $(uname -m) == x86_64 ]] || fail 2 "Sokmo releases are built for x86_64; this server is $(uname -m)."
    local tool
    for tool in curl sha256sum tar openssl base64 gpgv flock ss; do
        command -v "$tool" >/dev/null || fail 2 "$tool is required but not installed."
    done
}

# Prints the tag of the newest panel release. GitHub's own "latest" is no use here: the server agent
# publishes its releases (agent-v…) in the same repository. Tags are compared as versions, not dates.
latest_tag() {
    local api="https://api.github.com/repos/$repo/releases" page=1 answer status fields tags='' newest
    while :; do
        answer=$(curl -sS --retry 2 --retry-max-time 60 --max-time 30 -H 'Accept: application/vnd.github+json' \
            -w '\n%{http_code}' "$api?per_page=100&page=$page") || fail 3 "Cannot reach $api."
        status=${answer##*$'\n'}
        if [[ $status == 429 || ($status == 403 && $answer == *"rate limit"*) ]]; then
            fail 3 "GitHub allows only a few requests an hour from one address, and this server's address has used them up. Try again in an hour, or name the release with --version."
        fi
        [[ $status == 200 ]] || fail 3 "GitHub answered with status $status for $api. Try again, or name the release with --version."
        # Quotes inside release notes are escaped, so these patterns match only the real fields.
        fields=$(grep -oE '"(tag_name|draft|prerelease)": *("[^"]*"|true|false)' <<<"$answer" || true)
        [[ -n $fields ]] || break
        tags+=$(awk -F '"' '
            $2 == "tag_name" { tag = $4; draft = 1 }
            $2 == "draft" { draft = /true/ }
            $2 == "prerelease" && /false/ && !draft && tag ~ /^v[0-9]+\.[0-9]+\.[0-9]+$/ { print tag }
        ' <<<"$fields")$'\n'
        ((page++))
    done
    newest=$(sort -V <<<"$tags" | tail -n 1)
    [[ -n $newest ]] || fail 3 "$repo has no panel release yet. To install a prerelease, name it with --version."
    printf '%s' "$newest"
}

# Binary keyring from ops/provision/sokmo-archive-keyring.asc, embedded for curl | bash.
# Sokmo APT Signing Key, 8597670E85292A56A2DAFC9F4B466E8DF9B596A7.
release_keyring() {
    base64 -d <<'KEY'
mDMEayebmhYJKwYBBAHaRw8BAQdAIuNrEOqyBaQv+DIqupKYZz/ktLDiPMjrCbRu
AUs5U3W0JFNva21vIEFQVCBTaWduaW5nIEtleSA8YXB0QHNva21vLmlvPoi1BBMW
CgBdFiEEhZdnDoUpKlai2vyfS0Zujfm1lqcFAmsnm5obFIAAAAAABAAObWFudTIs
Mi41KzEuMTIsMCwzAhsDBQkJZgGABQsJCAcCAiICBhUKCQgLAgQWAgMBAh4HAheA
AAoJEEtGbo35tZanTAMA/R53BkAdY9p8ie+7XvrymgNFS9CqRQh97jZLKl4SEcwN
AQDzSknxlOadtK/RCcM6Gsc12MLxYlfEVuFmlzq24sCeDw==
KEY
}

new_staging() {
    # Left by a run that was killed; the lock says it is gone.
    rm -rf /root/sokmo-release.*
    staging=$(mktemp -d /root/sokmo-release.XXXXXXXX)
}

# Downloads the release into $1 and verifies it before extraction.
download_release() {
    local dir=$1 base="https://github.com/$repo/releases/download/$version"
    # A connection that stalls for a minute counts as failed.
    local fetch=(curl -fsSL --retry 3 --connect-timeout 20 --speed-limit 1000 --speed-time 60)
    step download
    info "Downloading Sokmo $version from github.com/$repo"
    "${fetch[@]}" -o "$dir/$asset" "$base/$asset" || fail 3 "Download failed: $base/$asset"
    "${fetch[@]}" -o "$dir/SHA256SUMS" "$base/SHA256SUMS" || fail 3 "Download failed: $base/SHA256SUMS"
    "${fetch[@]}" -o "$dir/SHA256SUMS.sig" "$base/SHA256SUMS.sig" || fail 3 "Missing release signature."

    step verify
    release_keyring > "$dir/release.gpg" || fail 3 "Cannot read the pinned release key."
    gpgv --homedir "$dir" --keyring "$dir/release.gpg" "$dir/SHA256SUMS.sig" "$dir/SHA256SUMS" ||
        fail 3 "Invalid SHA256SUMS signature. Not installing."
    grep -Fxq "# Sokmo $version" "$dir/SHA256SUMS" || fail 3 "Signed checksums are for a different release."

    local expected actual
    expected=$(awk -v f="$asset" '$2 == f || $2 == "*" f { print $1; exit }' "$dir/SHA256SUMS")
    [[ $expected =~ ^[0-9a-f]{64}$ ]] || fail 3 "SHA256SUMS has no entry for $asset."
    actual=$(sha256sum "$dir/$asset" | awk '{ print $1 }')
    [[ $actual == "$expected" ]] || fail 3 "Checksum mismatch for $asset: expected $expected, got $actual. Not installing."
    ok "Checksum verified ($actual)"
    printf '%s\n' "$actual" >"$dir/checksum"

    mkdir "$dir/release"
    tar -xzf "$dir/$asset" -C "$dir/release" --no-same-owner
    [[ -f $dir/release/$binary ]] || fail 3 "The release has no $binary binary at the top of the archive."
    [[ -d $dir/release/public ]] || fail 3 "The release has no public/ directory."
    [[ -d $dir/release/resources/views ]] || fail 3 "The release has no resources/views/ directory."
    [[ -d $dir/release/ops/provision ]] || fail 3 "The release has no ops/provision/ directory."
    [[ -f $dir/release/ops/install.sh && -f $dir/release/ops/update.sh ]] ||
        fail 3 "The release has no ops/install.sh or ops/update.sh."
    # The panel's user gets the release folder. Root runs its scripts from this copy.
    cp -a "$dir/release/ops" "$dir/ops"
}

web_server_name() { if [[ $1 == nginx ]]; then echo Nginx; else echo Caddy; fi; }

# Decides which web server this run sets up, before it changes anything. The panel keeps the one of
# its first install: the certificates and files of the two are not the same.
choose_web_server() {
    local asked=$web_server installed='' other=nginx
    web_server=nginx
    if [[ -f $settings || -L $app_dir/current ]]; then
        installed=1
        # A panel from before there was a choice has no record.
        web_server=caddy
    fi
    if [[ -f $web_server_file ]]; then web_server=$(<"$web_server_file"); fi
    [[ $web_server == caddy || $web_server == nginx ]] || fail 3 "$web_server_file does not name a web server."
    if [[ -n $asked && $asked != "$web_server" ]]; then
        [[ -z $installed ]] ||
            fail 2 "This panel runs behind $(web_server_name "$web_server"), and that cannot be changed. Run the installer again without --web-server."
        web_server=$asked
    fi
    [[ -z $installed ]] || return 0
    if [[ $web_server == nginx ]]; then
        other=caddy
        # Its step puts the address into the settings of certbot.
        [[ $email != *[=#]* ]] || fail 2 "With Nginx, --email cannot have = or # in it: $email"
    fi
    ! systemctl is-active --quiet "$other.service" ||
        fail 2 "$(web_server_name "$other") already runs on this server. Use --web-server $other, or start with a fresh server."
    # Its step replaces the main configuration. Without a record this is somebody's own web server.
    if [[ -z $asked && ! -f $web_server_file ]] && systemctl is-active --quiet "$web_server.service"; then
        fail 2 "$(web_server_name "$web_server") already runs on this server, and its configuration would be replaced. Start with a fresh server, or use --web-server $web_server when nothing here needs it."
    fi
    if [[ -n $asked ]]; then
        info "Web server: $(web_server_name "$web_server")"
    else
        info "Web server: $(web_server_name "$web_server") (to choose: --web-server nginx or --web-server caddy)"
    fi
}

run_provision_steps() {
    local steps=$1/ops/provision step
    for step in 01-connect 02-packages 05-postgresql 06-firewall "07-$web_server"; do
        [[ -f $steps/$step.sh ]] || fail 3 "The release is missing ops/provision/$step.sh."
        if [[ $step == 07-* && $(cat "$web_server_file" 2>/dev/null) != "$web_server" ]]; then
            printf '%s\n' "$web_server" >"$web_server_file.new"
            sync "$web_server_file.new"
            mv -fT "$web_server_file.new" "$web_server_file"
        fi
        info "Provision step $step"
        # A daemon started by a step must not hold the installer's lock.
        SOKMO_ACME_EMAIL=$email SOKMO_TLS_ASK=http://127.0.0.1:$port/internal/certificates \
            SOKMO_WEB_SERVER=$web_server SOKMO_WITHOUT_AGENT=1 bash "$steps/$step.sh" 9>&-
    done
    info "SSH login is left as it is. To allow keys only, run ops/provision/04-ssh-keys-only.sh from the release."
}

# The panel can replace anything in its home with a symlink. This script runs as root and must not
# follow one: chown, chmod or a write through it would change the file it points to. This check gives
# a clear message. It cannot stop a swap that comes right after it, so everything in that home is
# written by the panel's own user (as_sokmo).
refuse_symlinks() {
    local path
    for path in "$@"; do
        [[ ! -L $path ]] || fail 3 "$path is a symlink, which the installer does not follow. Remove it and run the installer again."
    done
}

as_sokmo() { runuser -u "$user" -- "$@" 9>&-; }

# Gives $1 back to the panel's user, for example after root edited it. It enters the folder, checks
# where that is, and then changes the entry itself, so no symlink is followed.
give_to_user() {
    local folder=${1%/*}
    [[ -e $1 ]] || return 0
    (cd "$folder" && [[ $(env pwd -P) == "$folder" ]] && chown -h "$user:$user" "${1##*/}") ||
        fail 3 "Cannot give $1 to $user."
}

create_user() {
    if ! id "$user" >/dev/null 2>&1; then
        useradd --create-home --home-dir "/home/$user" --shell /bin/bash --user-group --password '*' "$user"
        info "Created user $user"
    fi
    # The panel reads server logs over SSH; it needs no systemd-journal membership,
    # which would let anything running as this user read every service's logs.
    if [[ " $(id -nG "$user") " == *" systemd-journal "* ]]; then
        gpasswd --delete "$user" systemd-journal >/dev/null
        info "Removed $user from systemd-journal"
    fi
    refuse_symlinks "/home/$user" "/home/$user/.ssh" "$app_dir" "$app_dir/releases" "$app_dir/shared" \
        "$app_dir/shared/storage" "$app_dir/shared/storage/app" "$app_dir/shared/storage/logs" "$app_dir/shared/.env" \
        "$app_dir/shared/.env.installing"
    install -d -m 750 -o "$user" -g "$user" "/home/$user"
    local folder
    # The panel runs the system ssh binary, which keeps known_hosts in .ssh.
    for folder in "/home/$user/.ssh" "$app_dir" "$app_dir"/{releases,shared,shared/storage,shared/storage/app,shared/storage/logs}; do
        give_to_user "$folder"
    done
    as_sokmo install -d -m 700 "/home/$user/.ssh"
    as_sokmo install -d -m 750 "$app_dir" "$app_dir"/{releases,shared,shared/storage,shared/storage/app,shared/storage/logs}
}

# Left by a run that was killed while it unpacked.
remove_unpacked_halves() {
    [[ ! -d $app_dir/releases ]] || as_sokmo find "$app_dir/releases" -mindepth 1 -maxdepth 1 -name '*.tmp.*' -exec rm -rf {} +
}

# Unpacks the verified archive into releases/<version>-<checksum>. The checksum in the name keeps
# a rebuilt archive of the same tag away from the build that is running.
install_release() {
    local staging=$1 checksum
    checksum=$(<"$staging/checksum")
    release=$version-${checksum:0:12}
    remove_unpacked_halves
    if [[ -d $app_dir/releases/$release ]]; then
        info "Release $release is already unpacked"
    else
        local new=$staging/release tmp=$app_dir/releases/$release.tmp.$$
        chmod 755 "$new/$binary"
        # Shared files live outside the release, like every Sokmo site.
        rm -rf "$new/storage" "$new/.env"
        as_sokmo mkdir "$tmp"
        tar -C "$new" -cf - . | as_sokmo tar -C "$tmp" -xpf -
        as_sokmo sync -f "$tmp"
        # The rename means that a release directory is always complete.
        as_sokmo mv -T "$tmp" "$app_dir/releases/$release"
        info "Unpacked release $release"
    fi
    as_sokmo ln -sfn "$app_dir/shared/storage" "$app_dir/releases/$release/storage"
}

database_exists() {
    local found
    found=$(runuser -u postgres -- psql -XAtc "SELECT count(*) FROM pg_database WHERE datname = '$db'") ||
        fail 3 "Cannot ask PostgreSQL whether the $db database exists. Is it running? See: pg_lsclusters"
    [[ $found == 1 ]]
}

# Only a migrated database has tables, and migrations run only after .env is in place.
database_has_tables() {
    local found
    found=$(runuser -u postgres -- psql -XAtc "SELECT count(*) FROM pg_tables WHERE schemaname NOT IN ('pg_catalog', 'information_schema')" "$db") ||
        fail 3 "Cannot read the $db database. Is PostgreSQL running? See: pg_lsclusters"
    [[ $found != 0 ]]
}

psql_admin() { runuser -u postgres -- psql -X -q -v ON_ERROR_STOP=1 "$@"; }

# Creates the database and role, or resets the role's password to $1.
create_database() {
    local password=$1
    # The password travels on standard input, not psql's command line, where `ps` would show it.
    # It is hex, so it needs no quoting inside \set.
    psql_admin -v role="$db" <<SQL >/dev/null
\set pw '$password'
SELECT format('CREATE ROLE %I LOGIN', :'role') WHERE NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = :'role') \gexec
SELECT format('ALTER ROLE %I WITH LOGIN PASSWORD %L', :'role', :'pw') \gexec
SELECT format('CREATE DATABASE %I OWNER %I', :'role', :'role') WHERE NOT EXISTS (SELECT 1 FROM pg_database WHERE datname = :'role') \gexec
SQL
}

# Writes shared/.env once. Until the database exists the same file is called .env.installing, so a
# first install that stopped is recognised by that name and continues with its own key and password.
write_env() {
    local env_file=$app_dir/shared/.env pending=$app_dir/shared/.env.installing
    if [[ -f $env_file ]]; then
        info "Keeping the existing $env_file"
        local current_url
        current_url=$(as_sokmo sed -n 's/^APP_URL=//p' "$env_file" | tail -n 1)
        [[ $current_url == "https://$domain" ]] ||
            warn "APP_URL in .env is '$current_url', not https://$domain. Edit $env_file if the domain changed."
    else
        local key='' password='' tmp
        if [[ -f $pending ]]; then
            key=$(as_sokmo sed -n 's/^APP_KEY=//p' "$pending")
            password=$(as_sokmo sed -n "s|^DATABASE_URL=postgres://$db:\\([0-9a-f]*\\)@.*|\\1|p" "$pending")
            [[ $key =~ ^base64:[A-Za-z0-9+/]+=*$ && $password =~ ^[0-9a-f]{48}$ ]] || key='' password=''
        fi
        # A new APP_KEY could not decrypt the SSH keys and secrets already stored there.
        if database_exists; then
            [[ -n $key ]] ||
                fail 2 "The $db database exists but $env_file is missing. Restore .env (its APP_KEY decrypts the stored secrets), or drop the database to start over."
            ! database_has_tables ||
                fail 2 "The $db database holds data but $env_file is missing. $pending is from an install that never finished, so its APP_KEY does not belong to this data. Restore .env, or drop the database to start over."
        fi
        if [[ -n $key ]]; then
            info "Continuing the install that stopped earlier, with its APP_KEY and database password"
        else
            info "Generating APP_KEY and the database credentials"
            as_sokmo rm -f "$app_dir/releases/$release/.env"
            key=$(cd "$app_dir/releases/$release" && as_sokmo "./$binary" key:generate --show | grep -E '^base64:' | tail -n 1) ||
                fail 3 "key:generate --show did not print a key."
            password=$(openssl rand -hex 24)
        fi
        as_sokmo rm -f "$pending".*
        # mktemp creates the file with mode 600.
        tmp=$(as_sokmo mktemp "$pending.XXXXXX")
        as_sokmo tee "$tmp" >/dev/null <<EOF
APP_NAME=Sokmo
APP_ENV=production
APP_DEBUG=false
APP_KEY=$key
APP_URL=https://$domain

LOG_CHANNEL=stderr
LOG_LEVEL=info

DB_CONNECTION=postgres
DATABASE_URL=postgres://$db:$password@127.0.0.1:5432/$db

CACHE_STORE=database
QUEUE_CONNECTION=database
SESSION_DRIVER=database
EOF
        as_sokmo sync -f "$tmp"
        as_sokmo mv -fT "$tmp" "$pending"
        # The database comes after the file is on disk, so there is never a database without the
        # credentials that go with it.
        as_sokmo sync -f "$pending"
        create_database "$password" ||
            fail 3 "Could not create the $db database and role. Run the installer again to continue with the same credentials."
        as_sokmo mv -fT "$pending" "$env_file"
        ok "Wrote $env_file (mode 600)"
    fi
    [[ ! -L $env_file ]] || fail 3 "$env_file is a symlink, which the installer does not follow."
    give_to_user "$env_file"
    as_sokmo chmod 600 "$env_file"
    as_sokmo ln -sfn "$env_file" "$app_dir/releases/$release/.env"
}

# Saves the database before a migration changes it. A first install has nothing to save.
backup_database() {
    local size free need file tmp old from first=
    if ! database_has_tables; then return 0; fi
    from=$(serving_version)
    install -d -m 700 "$backup_dir"
    rm -f "$backup_dir"/*.tmp
    size=$(runuser -u postgres -- psql -XAtc "SELECT pg_database_size('$db')") ||
        fail 3 "Cannot read the size of the $db database."
    free=$(df -B1 --output=avail "$backup_dir" | tail -n 1)
    # The compressed copy is smaller than the database. The rest keeps the server working meanwhile.
    need=$((size + 200000000))
    ((free >= need)) ||
        fail 3 "Not enough disk space to save the database in $backup_dir: $((need / 1000000)) MB needed, $((free / 1000000)) MB free. Nothing was migrated. Free some space and try again."
    file=$db-$(date -u +%Y%m%dT%H%M%SZ)-${from:-unfinished}.dump
    tmp=$backup_dir/$file.tmp
    info "Saving the database to $backup_dir/$file"
    # Root opens the file, so the postgres user needs no access to the folder.
    if ! (umask 077 && runuser -u postgres -- pg_dump --format=custom --lock-wait-timeout=60000 "$db" >"$tmp") ||
        ! pg_restore --list "$tmp" >/dev/null || ! sync "$tmp"; then
        fail 3 "Could not save the database, so nothing was migrated."
    fi
    mv -T "$tmp" "$backup_dir/$file"
    ok "Saved the database ($(($(stat -c %s "$backup_dir/$file") / 1000)) kB)"
    # The first one since the last good install also stays: a try that failed can have left half of its
    # migrations, and every later copy has them too. The names sort by time.
    [[ ! -f $settings ]] || first=$(find "$backup_dir" -name "$db-*.dump" -newer "$settings" | sort | head -n 1)
    while IFS= read -r old; do
        [[ $old == "$first" ]] || rm -f "$old"
    done < <(printf '%s\n' "$backup_dir/$db"-*.dump | sort -r | tail -n +$((keep_backups + 1)))
}

migrate() {
    info "Running migrations"
    # The panel ends a question after 30 seconds. An index of a large table takes longer. The limit stays
    # below that of the unit of an update (RuntimeMaxSec=3000), which also downloads and makes a backup.
    (cd "$app_dir/releases/$release" && as_sokmo env SOKMO_DB_STATEMENT_SECONDS=2400 "./$binary" migrate --force) ||
        fail 3 "Migrations failed. The previous release (if any) is still serving."
}

# Prints the release `current` points at, or nothing.
current_release() {
    if [[ -L $app_dir/current ]]; then basename "$(readlink "$app_dir/current")"; fi
}

# Prints the version `current` points at, such as v0.1.0. The panel's user can point it anywhere, so
# anything that does not look like a release prints nothing.
serving_version() {
    local name
    name=$(current_release)
    [[ ! $name =~ ^(v[0-9]+\.[0-9]+\.[0-9]+([-+][0-9A-Za-z.-]+)?)-[0-9a-f]{12}$ ]] || printf '%s' "${BASH_REMATCH[1]}"
}

# Points `current` at releases/$1 with one atomic rename.
switch_current() {
    local target=$1
    [[ ! -e $app_dir/current || -L $app_dir/current ]] ||
        fail 3 "$app_dir/current is not a symlink. Move it away and run the installer again."
    as_sokmo ln -sfn "releases/$target" "$app_dir/current.tmp"
    as_sokmo mv -T -f "$app_dir/current.tmp" "$app_dir/current"
    ok "current -> releases/$target"
}

# Records the release that serves now and its units, before anything replaces them. A record left by
# a run that was cut off stays: the release after it was never seen healthy.
remember_previous() {
    if [[ ! -d $rollback_dir ]]; then
        local serving tmp=$rollback_dir.new file
        serving=$(current_release)
        [[ -n $serving && -f /etc/systemd/system/sokmo-web.service ]] || return 0
        rm -rf "$tmp"
        mkdir "$tmp"
        printf '%s\n' "$serving" >"$tmp/release"
        for file in /etc/systemd/system/sokmo-{web,worker,maintenance,background}.service /etc/cron.d/sokmo-panel; do
            [[ ! -f $file ]] || cp -p "$file" "$tmp/"
        done
        sync -f "$tmp"
        mv -T "$tmp" "$rollback_dir"
        sync "$state_dir"
    fi
    previous=$(<"$rollback_dir/release")
}

# Drops the record. The rename comes first, so a record never exists half deleted.
forget_previous() {
    [[ -d $rollback_dir ]] || return 0
    rm -rf "$rollback_dir.new"
    mv -T "$rollback_dir" "$rollback_dir.new"
    sync "$state_dir"
    rm -rf "$rollback_dir.new"
}

# Puts the recorded release and its units back and starts them. Database migrations stay.
roll_back() {
    local serving file
    serving=$(<"$rollback_dir/release")
    [[ -n $serving && -x $app_dir/releases/$serving/$binary ]] ||
        fail 3 "Cannot go back to the previous release: releases/$serving is incomplete."
    warn "Going back to the previous release, $serving"
    switch_current "$serving"
    for file in "$rollback_dir"/*.service; do
        [[ -f $file ]] || continue
        cp -p "$file" "/etc/systemd/system/${file##*/}.tmp"
        mv -fT "/etc/systemd/system/${file##*/}.tmp" "/etc/systemd/system/${file##*/}"
    done
    if [[ -f $rollback_dir/sokmo-panel ]]; then
        # cron skips files whose names contain a dot, so the temporary name has none.
        cp -p "$rollback_dir/sokmo-panel" /etc/cron.d/sokmo-panel-new
        mv -fT /etc/cron.d/sokmo-panel-new /etc/cron.d/sokmo-panel
    fi
    systemctl daemon-reload
    # A maintenance unit newer than that release stays: it runs the jobs the migration moved to its queue.
    restart_services
    forget_previous
    if wait_until_up "$serving"; then
        warn "The panel runs $serving again. Database migrations were not reversed."
    else
        warn "The panel is back on $serving, but it is not healthy: $problem. See: journalctl -u sokmo-web -n 100"
    fi
}

# Ends a run that may have failed. The record exists only while a release is not proven healthy, so
# finding it here means this run, or one before it that was killed, did not finish.
clean_up() {
    set +e
    put_site_back
    if [[ -d $rollback_dir ]]; then
        # Not `( … ) ||`: bash would ignore set -e inside it.
        (
            set -e
            roll_back
        )
        # shellcheck disable=SC2181
        (($? == 0)) || warn "Going back did not finish. Run the installer again, or check: systemctl status sokmo-web"
    fi
    rm -rf /root/sokmo-release.* "$rollback_dir.new" "$backup_dir"/*.tmp
    remove_unpacked_halves
}

on_exit() {
    local status=$?
    trap '' HUP INT TERM PIPE
    clean_up
    exit "$status"
}

# Prints one value of status.json, which only write_status writes.
status_field() { sed -n "s/.*\"$1\":\"\{0,1\}\([^\",}]*\).*/\1/p" "$update_dir/status.json" 2>/dev/null || true; }

# write_status <state> <step> [<from> <to> <started_at>]: shows the panel how its update is going.
# The last three stay as they are when they are left out. A reader never sees half a file.
write_status() {
    local file=$update_dir/status.json from to started
    from=${3-$(status_field from)} to=${4-$(status_field to)} started=${5-$(status_field started_at)}
    install -m 640 -o root -g "$user" /dev/null "$file.new"
    printf '{"from":"%s","to":"%s","state":"%s","step":"%s","serving":"%s","boot_id":"%s","started_at":%s,"updated_at":%s}\n' \
        "$from" "$to" "$1" "$2" "$(serving_version)" "$(</proc/sys/kernel/random/boot_id)" "$started" "$(date +%s)" >"$file.new"
    sync "$file.new"
    mv -fT "$file.new" "$file"
    # A rename is on disk only once its folder is. After a power cut, the step must not be an older one.
    sync "$update_dir"
}

# Only an update that the panel asked for has a status. An install over SSH does not touch it.
step() { [[ -z $updating ]] || write_status running "$1"; }

write_unit() {
    local name=$1 description=$2 exec=$3 stop_timeout=$4
    cat >"/etc/systemd/system/$name.service.tmp" <<EOF
# Managed by the Sokmo installer. Edits are overwritten on the next install.
[Unit]
Description=$description
After=network-online.target postgresql.service
Wants=network-online.target
StartLimitIntervalSec=0

[Service]
# exec: systemctl start fails at once if the binary cannot be run.
Type=exec
User=$user
Group=$user
WorkingDirectory=$app_dir/current
Environment=APP_ENV=production APP_DEBUG=false SERVER_SHUTDOWN_TIMEOUT=20
EnvironmentFile=$app_dir/shared/.env
ExecStart=$exec
Restart=always
RestartSec=5
KillSignal=SIGTERM
KillMode=mixed
TimeoutStopSec=$stop_timeout
SyslogIdentifier=$name

NoNewPrivileges=yes
UMask=0027
ProtectSystem=strict
# Storage, and ~/.ssh for the known_hosts file of the servers the panel manages.
ReadWritePaths=$app_dir/shared/storage /home/$user/.ssh
PrivateTmp=yes
PrivateDevices=yes
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectKernelLogs=yes
ProtectControlGroups=yes
ProtectClock=yes
ProtectHostname=yes
RestrictSUIDSGID=yes
RestrictRealtime=yes
RestrictNamespaces=yes
LockPersonality=yes
RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK
CapabilityBoundingSet=
SystemCallArchitectures=native
SystemCallFilter=@system-service
SystemCallErrorNumber=EPERM

[Install]
WantedBy=multi-user.target
EOF
    mv -f "/etc/systemd/system/$name.service.tmp" "/etc/systemd/system/$name.service"
}

install_services() {
    write_unit sokmo-web "Sokmo panel web server" \
        "/usr/bin/env SERVER_HOST=127.0.0.1 SERVER_PORT=$port $app_dir/current/$binary" 30
    # Allow twice the longest job plus five minutes, including old jobs on high and background.
    write_unit sokmo-worker "Sokmo panel actions" "$app_dir/current/$binary queue:work --queue=high --concurrency=2 --sleep=1" 21900
    write_unit sokmo-maintenance "Sokmo server maintenance" "$app_dir/current/$binary queue:work --queue=maintenance --concurrency=4 --sleep=1" 21900
    write_unit sokmo-background "Sokmo panel polling" "$app_dir/current/$binary queue:work --queue=default,background --concurrency=8 --sleep=1" 6900

    # cron skips files whose names contain a dot, so the temporary name has none.
    cat >/etc/cron.d/sokmo-panel-new <<EOF
# Managed by the Sokmo installer: the panel's scheduler, every minute.
SHELL=/bin/sh
PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
MAILTO=""

* * * * * $user [ ! -d $app_dir/current ] || { cd $app_dir/current && ./$binary schedule:run; } 2>&1 | systemd-cat -t sokmo-scheduler
EOF
    chmod 644 /etc/cron.d/sokmo-panel-new
    mv -f /etc/cron.d/sokmo-panel-new /etc/cron.d/sokmo-panel

    systemctl daemon-reload
    systemctl enable sokmo-web.service sokmo-worker.service sokmo-maintenance.service sokmo-background.service >/dev/null
    restart_services
}

restart_services() {
    local unit units=()
    # An upgrade that fails early goes back to a release that may not have every unit yet.
    for unit in sokmo-{worker,maintenance,background}.service; do
        [[ ! -f /etc/systemd/system/$unit ]] || units+=("$unit")
    done
    systemctl restart sokmo-web.service
    systemctl --no-block restart "${units[@]}"
    ok "Started sokmo-web. Workers restart after their current jobs finish."
}

# Lets the panel ask for a newer release (ops/update.sh says how). The scripts come from $staging: the
# panel's user owns the unpacked release, and root must not run a file that this user can change.
install_updater() {
    local run="/bin/bash $updater_dir/current/update.sh" new=$updater_dir/$release
    install -d -m 755 "$updater_dir"
    if [[ ! -d $new ]]; then
        rm -rf "$updater_dir"/*.new
        mkdir "$new.new"
        install -m 755 "$staging"/ops/{install,update}.sh "$new.new/"
        sync -f "$new.new"
        mv -T "$new.new" "$new"
    fi
    # One rename changes both scripts. A running copy keeps the files it has open.
    ln -sfn "$release" "$updater_dir/current.new"
    mv -T -f "$updater_dir/current.new" "$updater_dir/current"
    find "$updater_dir" -mindepth 1 -maxdepth 1 -type d ! -name "$release" -exec rm -rf {} +
    install -d -m 750 -o root -g "$user" "$update_dir"

    write_file /etc/systemd/system/sokmo-update.socket <<EOF
[Unit]
Description=Update requests from the Sokmo panel

[Socket]
ListenStream=/run/sokmo-update.sock
SocketUser=root
SocketGroup=$user
SocketMode=0660
Accept=yes
MaxConnections=1

[Install]
WantedBy=sockets.target
EOF
    # It only answers. The connection closes when this unit ends, so the update has its own unit.
    write_file /etc/systemd/system/sokmo-update@.service <<EOF
[Unit]
Description=Sokmo panel update request
CollectMode=inactive-or-failed

[Service]
ExecStart=$run request
StandardInput=socket
StandardOutput=socket
StandardError=journal
RuntimeMaxSec=60
NoNewPrivileges=yes
ProtectSystem=strict
ReadWritePaths=$state_dir
EOF
    # An update has to end before the panel stops waiting for it (60 minutes without news).
    write_file /etc/systemd/system/sokmo-update-run@.service <<EOF
[Unit]
Description=Sokmo panel update to %i
CollectMode=inactive-or-failed
StartLimitIntervalSec=0

[Service]
# Started once it has the lock and a status, so the request gets a true answer.
Type=notify
NotifyAccess=all
Environment=HOME=/root
ExecStart=$run run %i
ExecStopPost=$run finish %i
TimeoutStartSec=10
RuntimeMaxSec=3000
TimeoutStopSec=300
EOF
    # After sokmo-web, not before it: going back restarts that unit and waits for it.
    write_file /etc/systemd/system/sokmo-update-boot.service <<EOF
[Unit]
Description=Finish a Sokmo update that a restart cut off
After=sokmo-web.service sokmo-worker.service sokmo-maintenance.service sokmo-background.service postgresql.service
# When the web server refused the panel's new site, this puts the old one back and starts it again.
After=caddy.service nginx.service

[Service]
Type=oneshot
ExecStart=$run finish
TimeoutStartSec=600

[Install]
WantedBy=multi-user.target
EOF
    # An automatic library update must not restart an update that is running.
    if [[ -d /etc/needrestart/conf.d ]]; then
        write_file /etc/needrestart/conf.d/51-sokmo-update.conf <<'EOF'
$nrconf{override_rc}{qr(^sokmo-update)} = 0;
EOF
    fi
    systemctl daemon-reload
    systemctl enable sokmo-update.socket sokmo-update-boot.service >/dev/null
    systemctl restart sokmo-update.socket
    ok "The panel can install newer releases"
}

# Writes a root-owned configuration file from standard input, in one step.
write_file() {
    { echo "# Managed by the Sokmo installer. Edits are overwritten on the next install."; cat; } >"$1.tmp"
    mv -fT "$1.tmp" "$1"
}

save_settings() {
    local tmp
    rm -f "$settings".*
    # mktemp creates the file with mode 600.
    tmp=$(mktemp "$settings.XXXXXX")
    printf 'domain=%s\nemail=%s\nversion=%s\n' "$domain" "$email" "$version" >"$tmp"
    sync "$tmp"
    mv -fT "$tmp" "$settings"
    sync "${settings%/*}"
}

caddy_site() {
    cat <<EOF
# Managed by the Sokmo installer: the panel itself.
$domain {
	encode zstd gzip
	reverse_proxy 127.0.0.1:$port {
		transport http {
			keepalive 60s
		}
	}
	header {
		?Strict-Transport-Security "max-age=31536000"
		?Referrer-Policy "strict-origin-when-cross-origin"
		-Server
	}
}

# Names that no other file here has: the own domains of status pages. Caddy asks the panel before it
# gets a certificate (on_demand_tls in the main Caddyfile), and the panel shows nothing but the page.
https:// {
	tls {
		on_demand
	}
	encode zstd gzip
	reverse_proxy 127.0.0.1:$port {
		transport http {
			keepalive 60s
		}
	}
	header -Server
}
http:// {
	# The panel looks here to tell a proxy in front of a domain from a wrong DNS record.
	handle /.well-known/sokmo-status-page {
		reverse_proxy 127.0.0.1:$port
	}
	# What visitors without a site get, when somebody chose it in the panel. The agent writes it.
	import /etc/caddy/visitors/*.caddy
	handle {
		redir https://{host}{uri} 308
	}
	header -Server
}
EOF
}

# What is the same for every site is in nginx.conf (ops/provision/07-nginx.sh): TLS, HTTP/2,
# compression, the forwarded headers, and answers and uploads that flow through without a limit or a
# buffer, which server-sent events and WebSockets need.
nginx_site() {
    # A name with a dot. An address has no certificate, so it is refused at the handshake.
    # shellcheck disable=SC2016
    local any='~^[a-z0-9-]+(\.[a-z0-9-]+)+$'
    cat <<EOF
# Managed by the Sokmo installer: the panel itself.
upstream sokmo-panel {
    server 127.0.0.1:$port max_fails=0;
    keepalive 64;
    # Below the panel's own idle timeout, so Nginx never reuses a connection that it is closing.
    keepalive_timeout 10s;
}

server {
    listen 443 ssl;
    listen [::]:443 ssl;
    server_name $domain;

    # The variables are empty when the panel sets its own value.
    add_header Strict-Transport-Security \$sokmo_hsts always;
    add_header Referrer-Policy \$sokmo_referrer always;

    location / {
        js_header_filter sokmo.quiet;
        proxy_pass http://sokmo-panel;
    }
    location = /.sokmo-error {
        internal;
        js_header_filter sokmo.quiet;
        default_type text/html;
        return 200 "";
    }
}

server {
    listen 80;
    listen [::]:80;
    server_name $domain;

    location ^~ /.well-known/acme-challenge/ {
        js_header_filter sokmo.quiet;
        default_type text/plain;
        root /var/lib/sokmo-certificates/www;
    }
    location / {
        js_header_filter sokmo.quiet;
        return 301 https://\$host\$request_uri;
    }
    location = /.sokmo-error {
        internal;
        js_header_filter sokmo.quiet;
        default_type text/html;
        return 200 "";
    }
}

# Names that no other file here has: the own domains of status pages. sokmo-certificates asks the panel
# which ones may have a certificate. Every other name is refused at the handshake, because it has none.
server {
    listen 443 ssl;
    listen [::]:443 ssl;
    server_name $any;

    location / {
        js_header_filter sokmo.quiet;
        proxy_pass http://sokmo-panel;
    }
    location = /.sokmo-error {
        internal;
        js_header_filter sokmo.quiet;
        default_type text/html;
        return 200 "";
    }
}
server {
    listen 80;
    listen [::]:80;
    server_name $any;

    location ^~ /.well-known/acme-challenge/ {
        js_header_filter sokmo.quiet;
        default_type text/plain;
        root /var/lib/sokmo-certificates/www;
    }
    # The panel looks here to tell a proxy in front of a domain from a wrong DNS record.
    location = /.well-known/sokmo-status-page {
        js_header_filter sokmo.quiet;
        proxy_pass http://sokmo-panel;
    }
    location / {
        js_header_filter sokmo.quiet;
        return 308 https://\$host\$request_uri;
    }
    location = /.sokmo-error {
        internal;
        js_header_filter sokmo.quiet;
        default_type text/html;
        return 200 "";
    }
}
EOF
}

# Prints what is wrong with the web server's configuration, or nothing.
web_server_problem() {
    local check
    if [[ $web_server == nginx ]]; then
        check=$(nginx -t 2>&1) || printf '%s' "$(grep -m1 emerg <<<"$check" || printf '%s' "${check##*$'\n'}")"
    else
        check=$(caddy validate --config /etc/caddy/Caddyfile --adapter caddyfile 2>&1) || printf '%s' "${check##*$'\n'}"
    fi
}

# Puts the panel's site back as it was before a run that ended before the web server took the new one.
# Only the note in $state_dir says so: a file with another name beside the site can be somebody's own.
# The old file needs no room on the disk: it is a second name, which the web server does not read.
put_site_back() {
    local file old service
    rm -f /etc/caddy/sites/sokmo-panel.caddy.new /etc/nginx/sites/sokmo-panel.conf.new "$site_note.new"
    [[ -f $site_note ]] || return 0
    { read -r file && read -r old; } <"$site_note" || true
    if [[ $old == none ]]; then
        rm -f "$file"
    elif [[ $old -ef $file ]]; then
        # Cut off before the new file came: two names of one file, which mv refuses.
        rm -f "$old"
    elif [[ -f $old ]]; then
        mv -fT "$old" "$file"
    fi
    if [[ $file == *.conf ]]; then service=nginx; else service=caddy; fi
    # The run can have ended after the reload. After a power cut, the web server can have refused the new
    # file at its start, and then it does not run.
    systemctl reset-failed "$service.service" 2>/dev/null || true
    systemctl reload-or-restart "$service.service" || warn "$service does not run. See: journalctl -u $service -n 50"
    rm -f "$site_note"
}

configure_web_server() {
    local name file old=none problem_with
    name=$(web_server_name "$web_server")
    if [[ $web_server == nginx ]]; then
        file=/etc/nginx/sites/sokmo-panel.conf
    else
        file=/etc/caddy/sites/sokmo-panel.caddy
    fi
    { "${web_server}_site" >"$file.new" && chmod 644 "$file.new" && sync "$file.new"; } ||
        fail 3 "Could not write the panel's site for $name. Check the free disk space. The previous one stays."
    if [[ -f $file ]]; then old=$(mktemp -u "$file.old.XXXXXX"); fi
    { printf '%s\n' "$file" "$old" >"$site_note.new" && sync "$site_note.new"; } ||
        fail 3 "Could not write to $state_dir. Check the free disk space. The panel's site stays as it was."
    mv -fT "$site_note.new" "$site_note"
    sync "$state_dir"
    [[ $old == none ]] || ln "$file" "$old"
    mv -fT "$file.new" "$file"
    problem_with=$(web_server_problem)
    if [[ -n $problem_with ]]; then
        problem_with="$name rejected the panel's site: $problem_with"
    elif ! systemctl reload "$web_server.service"; then
        # It goes on with what it had. The file must match that for the next start.
        problem_with="$name could not load the panel's site. See: journalctl -u $web_server -n 50"
    fi
    if [[ -n $problem_with ]]; then
        put_site_back
        fail 3 "The previous $name configuration is back. $problem_with"
    fi
    # In this order: without the old file, the note asks for nothing.
    [[ $old == none ]] || rm "$old"
    rm "$site_note"
    sync "${file%/*}"
    ok "$name serves https://$domain"
}

# Whether sokmo-web runs release $1, is the program listening on the port, and answers /up with 200.
# Otherwise `problem` says what is wrong.
is_up() {
    local expected=$1 pid listeners code
    problem="sokmo-web is not running"
    systemctl is-active --quiet sokmo-web.service || return 1
    pid=$(systemctl show --property=MainPID --value sokmo-web.service) || return 1
    [[ $pid =~ ^[1-9][0-9]*$ ]] || return 1

    problem="sokmo-web does not run release $expected"
    [[ /proc/$pid/exe -ef $app_dir/releases/$expected/$binary ]] || return 1

    problem="another program, or none, listens on 127.0.0.1:$port"
    listeners=$(ss -Hltnp "src 127.0.0.1:$port" | grep -o 'pid=[0-9]*' | sort -u || true)
    [[ $listeners == "pid=$pid" ]] || return 1

    # No -L: a redirect is not a healthy answer.
    code=$(curl -s -o /dev/null -w '%{http_code}' --noproxy '*' --max-time 2 "http://127.0.0.1:$port/up" || true)
    problem="/up answered with status ${code:-000}, not 200"
    [[ $code == 200 ]]
}

# Returns 1 when release $1 is not healthy within 30 seconds.
wait_until_up() {
    local _
    for _ in $(seq 1 30); do
        if is_up "$1"; then
            ok "The panel answers /up"
            return 0
        fi
        sleep 1
    done
    return 1
}

prune_releases() {
    local old
    # Newest first by modification time; the release just installed and the one before it stay.
    while IFS= read -r old; do
        [[ -n $old && $old != "$release" && $old != "$previous" ]] || continue
        if as_sokmo rm -rf "${app_dir:?}/releases/$old"; then
            info "Removed old release $old"
        else
            warn "Could not remove the old release $old"
        fi
    done < <(find "$app_dir/releases" -mindepth 1 -maxdepth 1 -type d -printf '%T@ %f\n' |
        sort -rn | cut -d' ' -f2- | tail -n +$((keep_releases + 1)))
}

staging=
release=
previous=
problem=

main() {
    parse_args "$@"
    check_server
    # postgres and sokmo cannot read root's home; commands run as them start here.
    cd /
    # A run whose SSH session was lost can still be going.
    install -d -m 700 "$state_dir"
    # The updater already holds the lock. Opening the file again would let go of it for a moment.
    [[ -n $verified ]] || exec 9>"$state_dir/lock"
    flock -n 9 || fail 3 "Another run of the installer is still going. Wait for it to finish, then try again."
    trap 'exit 129' HUP
    trap 'exit 130' INT
    trap 'exit 141' PIPE
    trap 'exit 143' TERM
    trap on_exit EXIT
    # The provision steps may load the web server's files.
    put_site_back
    choose_web_server
    if [[ $version == latest ]]; then
        version=$(latest_tag)
        [[ $version =~ ^[0-9A-Za-z][0-9A-Za-z.+-]*$ ]] || fail 3 "Unexpected release tag from GitHub: $version"
    fi
    info "Installing Sokmo $version for https://$domain"

    if [[ -n $verified ]]; then
        staging=$verified
    else
        new_staging
        download_release "$staging"
    fi

    step prepare
    run_provision_steps "$staging"
    create_user
    install_release "$staging"
    write_env
    step backup
    backup_database
    step migrate
    migrate
    remember_previous
    step restart
    switch_current "$release"
    install_services
    step health
    wait_until_up "$release" ||
        fail 3 "The panel was not healthy within 30 seconds: $problem. See: journalctl -u sokmo-web -n 100"
    forget_previous
    # First, so that after a power cut the boot unit of this release puts the panel's site back.
    install_updater
    configure_web_server
    save_settings
    prune_releases

    local token
    token=$(cd "$app_dir/releases/$release" && as_sokmo "./$binary" sokmo:setup-token) ||
        fail 3 "Could not check owner setup. Run sokmo:setup-token from the panel release."
    if [[ -n $token ]]; then
        local link=$staging/setup-link
        install -m 600 /dev/null "$link"
        printf 'https://%s/login#setup=%s\n' "$domain" "$token" >"$link"
        mv -Tf "$link" /root/sokmo-setup-link
        info "Create the owner account within 24 hours using the private link in /root/sokmo-setup-link."
        info "Run the installer again if the link expires."
    fi
    ok "Sokmo $version is installed: https://$domain"
    if [[ $web_server == nginx ]]; then
        info "Point the domain's DNS at this server if it does not yet; the certificate comes within a minute after that."
    else
        info "Point the domain's DNS at this server if it does not yet; Caddy gets the certificate on the first visit."
    fi
    info "Logs: journalctl -u sokmo-web -u sokmo-worker -u sokmo-maintenance -u sokmo-background -f"
    [[ -z $updating ]] || write_status succeeded health
}

# ops/update.sh reads this file for its functions.
if [[ ${BASH_SOURCE[0]:-$0} != "$0" ]]; then return 0; fi
# Everything runs from main, so a download cut off halfway through `curl | bash` runs nothing.
main "$@"
