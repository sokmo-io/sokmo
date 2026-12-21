#!/usr/bin/env bash
# Install (or upgrade) the Sokmo panel on a fresh Ubuntu 24.04 or 26.04 LTS server.
#
#   tag=v0.1.0  # Replace with the reviewed release tag.
#   curl -fsSL "https://raw.githubusercontent.com/sokmo-io/sokmo/$tag/ops/install.sh" |
#       sudo bash -s -- --version "$tag" --domain panel.example.com --email you@example.com
#
# Options:
#   --domain <host>   the panel's domain; its DNS must point at this server for HTTPS (required)
#   --email <addr>    the address Let's Encrypt writes to about certificates (optional)
#   --version <tag>   a release tag such as v0.1.0 (default: the latest release)
#   --repo <o/name>   the GitHub repository to download from (default: sokmo-io/sokmo)
#
# What it does: checks the release signature and SHA-256 sum, runs the
# provision steps (packages, PostgreSQL 18, firewall, Caddy) from that release,
# creates the `sokmo-panel` user and the panel's database, writes .env with a new
# APP_KEY, migrates, and starts the panel under systemd behind Caddy.
#
# Rerunning is safe and upgrades in place: .env, the database and storage are
# kept, and the last five releases stay on disk.
#
# Exit codes: 0 ok · 1 unexpected failure · 2 bad input or server not supported
#             3 a check failed (download checksum, migration, health check)
set -Eeuo pipefail
umask 022

repo=sokmo-io/sokmo
version=latest
domain=
email=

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

info() { printf '[info] %s\n' "$*"; }
ok() { printf '[ok] %s\n' "$*"; }
warn() { printf '[warn] %s\n' "$*"; }
fail() {
    local code=$1
    shift
    printf '[err] %s\n' "$*" >&2
    exit "$code"
}
on_error() { printf '[err] install: line %s: "%s" exited with %s\n' "$1" "$2" "$3" >&2; }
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
Usage: install.sh --domain <host> [--email <addr>] [--version <tag>] [--repo <owner/name>]

  --domain   the panel's domain; its DNS must point at this server (required)
  --email    the address Let's Encrypt writes to about certificates
  --version  a release tag such as v0.1.0 (default: the latest release)
  --repo     the GitHub repository to download from (default: sokmo-io/sokmo)
USAGE
}

parse_args() {
    while (($# > 0)); do
        case $1 in
            -h | --help)
                usage
                exit 0
                ;;
            --domain | --email | --version | --repo)
                (($# >= 2)) || fail 2 "$1 needs a value."
                case $1 in
                    --domain) domain=$2 ;;
                    --email) email=$2 ;;
                    --version) version=$2 ;;
                    --repo) repo=$2 ;;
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
    # No spaces, quotes or braces: the address goes into the Caddyfile as one token.
    # shellcheck disable=SC2016 # the backtick is a literal character here
    local email_re='^[^[:space:]@{}"`]+@[^[:space:]@{}"`]+\.[^[:space:]@{}"`]+$'
    if [[ -n $email && ! $email =~ $email_re ]]; then
        fail 2 "--email is not an email address: $email"
    fi
    [[ $repo =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] || fail 2 "--repo must look like owner/name: $repo"
    [[ $version == latest || $version =~ ^v?[0-9]+\.[0-9]+\.[0-9]+([-+][0-9A-Za-z.-]+)?$ ]] ||
        fail 2 "--version must be a release tag such as v0.1.0: $version"
}

check_server() {
    [[ $EUID -eq 0 ]] || fail 2 "Run the installer as root (with sudo)."
    check_ubuntu || exit 2
    [[ $(uname -m) == x86_64 ]] || fail 2 "Sokmo releases are built for x86_64; this server is $(uname -m)."
    local tool
    for tool in curl sha256sum tar openssl base64 gpgv; do
        command -v "$tool" >/dev/null || fail 2 "$tool is required but not installed."
    done
}

# Prints the tag of the latest release, read from GitHub's redirect so the API's rate limit does not apply.
latest_tag() {
    local url
    url=$(curl -fsSLI --retry 3 -o /dev/null -w '%{url_effective}' "https://github.com/$repo/releases/latest") ||
        fail 3 "Cannot reach https://github.com/$repo/releases/latest."
    [[ $url == */releases/tag/* ]] || fail 3 "$repo has no published release yet."
    printf '%s' "${url##*/}"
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

# Downloads the release into $1 and verifies it before extraction.
download_release() {
    local dir=$1 base="https://github.com/$repo/releases/download/$version"
    info "Downloading Sokmo $version from github.com/$repo"
    curl -fsSL --retry 3 -o "$dir/$asset" "$base/$asset" || fail 3 "Download failed: $base/$asset"
    curl -fsSL --retry 3 -o "$dir/SHA256SUMS" "$base/SHA256SUMS" || fail 3 "Download failed: $base/SHA256SUMS"

    curl -fsSL --retry 3 -o "$dir/SHA256SUMS.sig" "$base/SHA256SUMS.sig" || fail 3 "Missing release signature."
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
}

run_provision_steps() {
    local steps=$1/ops/provision step
    for step in 01-connect 02-packages 05-postgresql 06-firewall 07-caddy; do
        [[ -f $steps/$step.sh ]] || fail 3 "The release is missing ops/provision/$step.sh."
        info "Provision step $step"
        SOKMO_ACME_EMAIL=$email bash "$steps/$step.sh"
    done
    info "SSH login is left as it is. To allow keys only, run ops/provision/04-ssh-keys-only.sh from the release."
}

# The panel and every app run as sokmo, so sokmo can replace anything in its
# home with a symlink. This script runs as root and must not follow one: chown,
# chmod or a write through it would change the file it points to.
refuse_symlinks() {
    local path
    for path in "$@"; do
        [[ ! -L $path ]] || fail 3 "$path is a symlink, which the installer does not follow. Remove it and run the installer again."
    done
}

create_user() {
    if ! id "$user" >/dev/null 2>&1; then
        useradd --create-home --home-dir "/home/$user" --shell /bin/bash --user-group "$user"
        usermod --password '*' "$user"
        info "Created user $user"
    fi
    # The panel reads server logs over SSH; it needs no systemd-journal membership,
    # which would let anything running as this user read every service's logs.
    if [[ " $(id -nG "$user") " == *" systemd-journal "* ]]; then
        gpasswd --delete "$user" systemd-journal >/dev/null
        info "Removed $user from systemd-journal"
    fi
    refuse_symlinks "/home/$user" "/home/$user/.ssh" "$app_dir" "$app_dir/releases" "$app_dir/shared" \
        "$app_dir/shared/storage" "$app_dir/shared/storage/app" "$app_dir/shared/storage/logs" "$app_dir/shared/.env"
    install -d -m 750 -o "$user" -g "$user" "/home/$user"
    # The panel runs the system ssh binary, which keeps known_hosts here.
    install -d -m 700 -o "$user" -g "$user" "/home/$user/.ssh"
    install -d -m 750 -o "$user" -g "$user" "$app_dir" "$app_dir/releases" "$app_dir/shared"
    install -d -m 750 -o "$user" -g "$user" "$app_dir/shared/storage" \
        "$app_dir/shared/storage/app" "$app_dir/shared/storage/logs"
}

# Unpacks the verified archive into releases/<version>, unless that exact archive is already there.
install_release() {
    local staging=$1 release=$app_dir/releases/$version
    if [[ -f $release/.sokmo-checksum && $(<"$release/.sokmo-checksum") == "$(<"$staging/checksum")" ]]; then
        info "Release $version is already unpacked"
    else
        local tmp=$staging/release
        chmod 755 "$tmp/$binary"
        cp "$staging/checksum" "$tmp/.sokmo-checksum"
        # Shared files live outside the release, like every Sokmo site.
        rm -rf "$tmp/storage" "$tmp/.env"
        chown -R "$user:$user" "$tmp"
        rm -rf "$release"
        mv -T "$tmp" "$release"
        info "Unpacked release $version"
    fi
    ln -sfn "$app_dir/shared/storage" "$release/storage"
    chown -h "$user:$user" "$release/storage"
}

as_sokmo() { runuser -u "$user" -- "$@"; }

database_exists() {
    local found
    found=$(runuser -u postgres -- psql -XAtc "SELECT count(*) FROM pg_database WHERE datname = '$db'") ||
        fail 3 "Cannot ask PostgreSQL whether the $db database exists. Is it running? See: pg_lsclusters"
    [[ $found == 1 ]]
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

write_env() {
    local release=$app_dir/releases/$version env_file=$app_dir/shared/.env
    if [[ -f $env_file ]]; then
        info "Keeping the existing $env_file"
        local current_url
        current_url=$(sed -n 's/^APP_URL=//p' "$env_file" | tail -n 1)
        [[ $current_url == "https://$domain" ]] ||
            warn "APP_URL in .env is '$current_url', not https://$domain. Edit $env_file if the domain changed."
    else
        # A new APP_KEY could not decrypt the SSH keys and secrets already stored there.
        if database_exists; then
            fail 2 "The $db database exists but $env_file is missing. Restore .env (its APP_KEY decrypts the stored secrets), or drop the database to start over."
        fi
        info "Generating APP_KEY and the database credentials"
        local key password tmp
        rm -f "$release/.env"
        key=$(cd "$release" && as_sokmo "./$binary" key:generate --show | grep -E '^base64:' | tail -n 1) ||
            fail 3 "key:generate --show did not print a key."
        password=$(openssl rand -hex 24)
        # mktemp creates the file with mode 600 and never opens an existing one.
        tmp=$(mktemp "$app_dir/shared/.env.XXXXXX")
        cat >"$tmp" <<EOF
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
        # The database comes after the file is ready, so a failure in between never leaves a
        # database without the .env that goes with it.
        create_database "$password" || {
            rm -f "$tmp"
            fail 3 "Could not create the $db database and role."
        }
        chown "$user:$user" "$tmp"
        mv -f "$tmp" "$env_file"
        ok "Wrote $env_file (mode 600)"
    fi
    [[ ! -L $env_file ]] || fail 3 "$env_file is a symlink, which the installer does not follow."
    chown "$user:$user" "$env_file"
    chmod 600 "$env_file"
    ln -sfn "$env_file" "$release/.env"
    chown -h "$user:$user" "$release/.env"
}

migrate() {
    info "Running migrations"
    (cd "$app_dir/releases/$version" && as_sokmo "./$binary" migrate --force) ||
        fail 3 "Migrations failed. The previous release (if any) is still serving."
}

# Prints the release `current` points at, or nothing.
current_release() {
    if [[ -L $app_dir/current ]]; then basename "$(readlink "$app_dir/current")"; fi
}

# Points `current` at releases/$1 with one atomic rename.
switch_current() {
    local target=$1
    [[ ! -e $app_dir/current || -L $app_dir/current ]] ||
        fail 3 "$app_dir/current is not a symlink. Move it away and run the installer again."
    rm -f "$app_dir/current.tmp"
    ln -sfn "releases/$target" "$app_dir/current.tmp"
    chown -h "$user:$user" "$app_dir/current.tmp"
    mv -T -f "$app_dir/current.tmp" "$app_dir/current"
    ok "current -> releases/$target"
}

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
    # Keep user actions independent of polling, including old metrics jobs on default.
    write_unit sokmo-worker "Sokmo panel actions" "$app_dir/current/$binary queue:work --queue=high --sleep=1" 600
    # Several at once, so a server that is slow to update does not hold up health checks and alerts.
    write_unit sokmo-background "Sokmo panel polling" "$app_dir/current/$binary queue:work --queue=default,background --concurrency=8 --sleep=1" 600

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
    systemctl enable sokmo-web.service sokmo-worker.service sokmo-background.service >/dev/null
    restart_services
}

restart_services() {
    systemctl restart sokmo-web.service sokmo-worker.service sokmo-background.service
    ok "Services sokmo-web, sokmo-worker and sokmo-background started"
}

configure_caddy() {
    local file=/etc/caddy/sites/sokmo-panel.caddy previous=
    if [[ -f $file ]]; then previous=$(<"$file"); fi
    cat >"$file" <<EOF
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
EOF
    chmod 644 "$file"
    local check
    if ! check=$(caddy validate --config /etc/caddy/Caddyfile --adapter caddyfile 2>&1); then
        if [[ -n $previous ]]; then printf '%s\n' "$previous" >"$file"; else rm -f "$file"; fi
        fail 3 "Caddy rejected the panel's site block, so the previous one is back: ${check##*$'\n'}"
    fi
    systemctl reload caddy.service
    ok "Caddy serves https://$domain"
}

# Returns 1 when the panel does not answer /up with 200 within 30 seconds.
wait_until_up() {
    local _
    for _ in $(seq 1 30); do
        if curl -fsS -o /dev/null --max-time 2 "http://127.0.0.1:$port/up"; then
            ok "The panel answers /up"
            return 0
        fi
        sleep 1
    done
    return 1
}

prune_releases() {
    local old
    # Newest first by modification time; the release just installed is never removed.
    while IFS= read -r old; do
        [[ -n $old && $old != "$version" ]] || continue
        rm -rf "${app_dir:?}/releases/$old"
        info "Removed old release $old"
    done < <(find "$app_dir/releases" -mindepth 1 -maxdepth 1 -type d ! -name '*.tmp.*' -printf '%T@ %f\n' |
        sort -rn | cut -d' ' -f2- | tail -n +$((keep_releases + 1)))
}

staging=

main() {
    parse_args "$@"
    check_server
    # postgres and sokmo cannot read root's home; commands run as them start here.
    cd /
    if [[ $version == latest ]]; then
        version=$(latest_tag)
        [[ $version =~ ^[0-9A-Za-z][0-9A-Za-z.+-]*$ ]] || fail 3 "Unexpected release tag from GitHub: $version"
    fi
    info "Installing Sokmo $version for https://$domain"

    staging=$(mktemp -d /root/sokmo-release.XXXXXXXX)
    trap 'rm -rf "$staging"' EXIT
    download_release "$staging"

    run_provision_steps "$staging/release"
    create_user
    install_release "$staging"
    write_env
    local previous
    previous=$(current_release)
    migrate
    switch_current "$version"
    install_services
    configure_caddy
    if ! wait_until_up; then
        local why="The panel did not answer http://127.0.0.1:$port/up within 30 seconds. See: journalctl -u sokmo-web -n 100"
        if [[ -n $previous && $previous != "$version" && -x $app_dir/releases/$previous/$binary ]]; then
            warn "Going back to the previous release, $previous"
            switch_current "$previous"
            restart_services
            fail 3 "$why. The panel runs $previous again; migrations from $version were not reversed."
        fi
        fail 3 "$why"
    fi
    prune_releases

    local token
    token=$(cd "$app_dir/releases/$version" && as_sokmo "./$binary" sokmo:setup-token) ||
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
    info "Point the domain's DNS at this server if it does not yet; Caddy gets the certificate on the first visit."
    info "Logs: journalctl -u sokmo-web -u sokmo-worker -u sokmo-background -f"
}

# Everything runs from main, so a download cut off halfway through `curl | bash` runs nothing.
main "$@"
