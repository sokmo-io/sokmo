#!/usr/bin/env bash
# Sokmo provision step 7/8: Caddy.
# Installs Caddy from its official apt repository (checking the signing key's
# fingerprint) and points the main Caddyfile at /etc/caddy/sites/*.caddy,
# where Sokmo writes one file per site. Checks that Caddy's log files are
# rotated once (by Caddy) and not also by logrotate. Safe to rerun.
#
# Input:  SOKMO_ACME_EMAIL  optional; the contact address for Let's Encrypt
#         SOKMO_ACME_NO_EMAIL optional; when set, a saved address goes away
#         SOKMO_TLS_ASK     optional; on the panel's server, the URL that says for which other
#                           names Caddy may get a certificate. Kept when it is not given
# Run as root: ssh root@<ip> "SOKMO_ACME_EMAIL=<your address> bash -s" < 07-caddy.sh
# Exit codes: 0 ok · 1 unexpected failure · 2 bad input or server not supported
#             3 check failed (a Caddyfile that was replaced is restored)
set -Eeuo pipefail
umask 022

info() { printf '[info] %s\n' "$*"; }
ok() { printf '[ok] %s\n' "$*"; }
warn() { printf '[warn] %s\n' "$*"; }
fail() {
    local code=$1
    shift
    printf '[err] %s\n' "$*" >&2
    exit "$code"
}
on_error() { printf '[err] 07-caddy: line %s: "%s" exited with %s\n' "$1" "$2" "$3" >&2; }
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

caddyfile=/etc/caddy/Caddyfile
sites_dir=/etc/caddy/sites
marker='# Managed by Sokmo.'
key_url=https://dl.cloudsmith.io/public/caddy/stable/gpg.key
# The Caddy project's signing key, as `gpg --show-keys` prints it for the key above.
key_fingerprint=65760C51EDEA2017CEA2CA15155B6D79CA56EA34
keyring=/usr/share/keyrings/caddy-stable-archive-keyring.gpg
source_list=/etc/apt/sources.list.d/caddy-stable.list

[[ $EUID -eq 0 ]] || fail 2 "This step must run as root."
check_ubuntu || exit 2

email=${SOKMO_ACME_EMAIL:-}
if [[ -z $email && -f $caddyfile ]] && grep -qF "$marker" "$caddyfile"; then
    email=$(awk '$1 == "email" { print $2; exit }' "$caddyfile")
fi
# An address from an example is refused by Let's Encrypt, and then no site would
# get a certificate.
is_nobodys() {
    local host=${1##*@}
    host=${host,,}
    [[ .${host%.} =~ \.(example\.(com|net|org)|example|test|invalid|localhost)$ ]]
}
if [[ -n ${SOKMO_ACME_NO_EMAIL:-} ]]; then
    email=
elif is_nobodys "$email"; then
    info "Going on without $email: Let's Encrypt refuses an example address"
    email=
fi
# No spaces, quotes or braces: the address goes into the Caddyfile as one token.
# shellcheck disable=SC2016 # the backtick is a literal character here
email_re='^[^[:space:]@{}"`]+@[^[:space:]@{}"`]+\.[^[:space:]@{}"`]+$'
if [[ -n $email && ! $email =~ $email_re ]]; then
    fail 2 "SOKMO_ACME_EMAIL is not an email address: $email"
fi
# A slip such as name@domain.con: Caddy would ask with it again and again, at both authorities that it knows.
# Only a clear answer counts, so a resolver that is away takes nothing out.
if [[ -n $email ]]; then
    answer=$(LC_ALL=C timeout 10 resolvectl --legend=no -t SOA query "${email##*.}." 2>&1) || true
    if [[ $answer == *'not found' ]]; then
        info "Going on without $email: no address ends with .${email##*.}"
        email=
    fi
fi

ask=${SOKMO_TLS_ASK:-}
if [[ -z $ask && -f $caddyfile ]] && grep -qF "$marker" "$caddyfile"; then
    ask=$(awk '$1 == "ask" { print $2; exit }' "$caddyfile")
fi
# Only this machine may decide about certificates.
ask_re='^http://127\.0\.0\.1:[0-9]{1,5}/[A-Za-z0-9/_-]*$'
if [[ -n $ask && ! $ask =~ $ask_re ]]; then
    fail 2 "SOKMO_TLS_ASK is not a URL on this machine: $ask"
fi

if other=$(ss -Htlnp '( sport = :80 or sport = :443 )' | grep -v '"caddy"') && [[ -n $other ]]; then
    fail 3 "Another program already listens on port 80 or 443: $(grep -oE '"[^"]+"' <<<"$other" | sort -u | xargs)"
fi

export DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=l UCF_FORCE_CONFFOLD=1
apt_get() {
    apt-get -q -o DPkg::Lock::Timeout=600 \
        -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold "$@"
}
# A run killed while dpkg unpacked leaves a package that `dpkg --configure` cannot finish and apt
# may refuse to repair. Unpacking it again clears that; apt then fixes what depends on it.
unpack_again() {
    local packages dir
    mapfile -t packages < <(dpkg-query -W -f='${db:Status-Eflag} ${binary:Package}\n' | sed -n 's/^reinstreq //p')
    ((${#packages[@]} > 0)) || return 0
    info "Reinstalling what was cut off: ${packages[*]}"
    apt_update
    dir=$(mktemp -d)
    (cd "$dir" && apt_get download "${packages[@]}")
    dpkg --force-confdef --force-confold --force-depends --unpack "$dir"/*.deb
    rm -rf "$dir"
}

# A run that was cut off (the engine stops a step after 20 minutes, or the SSH
# connection dropped) can leave packages half-configured; finish that first.
# dpkg does not wait for its lock by itself, so retry while another apt holds it.
recover_dpkg() {
    local i out
    for ((i = 0; i < 30; i++)); do
        # Not just "lock": Ubuntu has packages such as libblockdev3.
        if out=$(dpkg --force-confdef --force-confold --configure -a 2>&1) || [[ $out != *' lock was locked by '* ]]; then
            if [[ -n $out ]]; then printf '%s\n' "$out"; fi
            unpack_again
            apt_get -y -f install || fail 1 "apt could not repair the packages an earlier run left. See: dpkg --audit"
            return 0
        fi
        ((i > 0)) || info "Waiting for another package manager to release the dpkg lock"
        sleep 10
    done
    fail 1 "Another program kept Ubuntu's package manager busy for 5 minutes. Wait until it is done, then try again. See: ps aux | grep -E 'apt|dpkg|unattended'"
}
apt_update() {
    local attempt
    for attempt in 1 2 3; do
        if apt_get update; then return 0; fi
        warn "apt-get update failed (attempt $attempt of 3)."
        ((attempt == 3)) || sleep 15
    done
    fail 1 "apt-get update kept failing. Check the server's network and /etc/apt/sources.list.d/."
}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# apt trusts every key in a Signed-By file, so the file must hold exactly one
# primary key, and it must be the published one.
check_key() {
    local file=$1 expected=$2 name=$3 listing primaries fingerprint
    listing=$(GNUPGHOME=$work/gnupg gpg --batch --show-keys --with-colons "$file" 2>/dev/null) ||
        fail 3 "The $name repository key could not be read. Not trusting it."
    primaries=$(grep -c '^pub:' <<<"$listing" || true)
    fingerprint=$(awk -F: '$1 == "pub" { p = 1; next } p && $1 == "fpr" { print $10; exit }' <<<"$listing")
    [[ $primaries == 1 && $fingerprint == "$expected" ]] ||
        fail 3 "The $name repository key has $primaries primary key(s), fingerprint '$fingerprint'; expected one, $expected. Not trusting it."
}

if ! command -v caddy >/dev/null; then
    # The repository from https://caddyserver.com/docs/install (stable releases),
    # with its key checked and the source line written here rather than downloaded.
    info "Adding the Caddy apt repository"
    recover_dpkg
    apt_get -y install ca-certificates curl gpg
    install -d -m 700 "$work/gnupg"
    curl -fsSL --retry 3 -o "$work/caddy.key" "$key_url"
    check_key "$work/caddy.key" "$key_fingerprint" Caddy
    GNUPGHOME=$work/gnupg gpg --batch --yes --dearmor -o "$work/caddy.gpg" "$work/caddy.key"
    install -m 644 "$work/caddy.gpg" "$keyring"
    printf '# Managed by Sokmo.\ndeb [signed-by=%s] https://dl.cloudsmith.io/public/caddy/stable/deb/debian any-version main\n' \
        "$keyring" >"$source_list"
    chmod 644 "$source_list"

    apt_update
    info "Installing Caddy"
    apt_get -y install caddy
else
    info "Caddy is installed"
fi
info "$(caddy version)"

install -d -m 755 "$sites_dir"

# Caddy's admin API can rewrite every site's routing, and its default address,
# localhost:2019, is open to every process on the server, sites included. Serve
# it on a Unix socket in a directory only the caddy user can enter, so only
# Caddy itself (systemctl reload runs as caddy) and root can reach it.
admin_socket=/run/caddy/admin.sock
dropin_dir=/etc/systemd/system/caddy.service.d
dropin=$dropin_dir/10-sokmo-admin.conf
dropin_wanted=$(printf '%s\n[Service]\nRuntimeDirectory=caddy\nRuntimeDirectoryMode=0700\n' "$marker")
restart_caddy=
if [[ ! -f $dropin || $(<"$dropin") != "$dropin_wanted" ]]; then
    install -d -m 755 "$dropin_dir"
    printf '%s\n' "$dropin_wanted" >"$dropin"
    chmod 644 "$dropin"
    systemctl daemon-reload
    info "Wrote $dropin"
    restart_caddy=1
fi
# The package leaves Caddy down after a crash. The agent writes the same file on servers from before.
rule=$dropin_dir/50-sokmo-restart.conf
rule_wanted=$(
    cat <<'EOF'
# Managed by Sokmo. It starts again by itself after a crash, never after a stop by a person.
[Unit]
StartLimitIntervalSec=0

[Service]
Restart=on-failure
RestartSec=2
RestartSteps=5
RestartMaxDelaySec=60
# systemd keeps the longer pause for as long as it runs. Once it has started, the next crash waits 2 seconds.
ExecStartPost=-+/usr/bin/systemctl reset-failed %n
EOF
)
if [[ ! -f $rule || $(<"$rule") != "$rule_wanted" ]]; then
    printf '%s\n' "$rule_wanted" >"$rule"
    chmod 644 "$rule"
    info "Wrote $rule"
fi
# Always: a run that was cut off can have written it without this.
systemctl daemon-reload

desired=$(
    printf '%s Edits are overwritten on the next provision.\n' "$marker"
    printf '{\n\tadmin unix/%s\n' "$admin_socket"
    if [[ -n $email ]]; then
        printf '\temail %s\n' "$email"
    fi
    if [[ -n $ask ]]; then
        printf '\ton_demand_tls {\n\t\task %s\n\t}\n' "$ask"
    fi
    printf '\tgrace_period 10s\n\tservers {\n\t\ttimeouts {\n\t\t\tread_header 10s\n\t\t\tidle 2m\n\t\t}\n\t}\n}\n\n'
    printf '# One file per site, written by Sokmo when a site is created.\n'
    printf 'import %s/*.caddy\n' "$sites_dir"
)

previous=
changed=
restore_caddyfile() {
    if [[ -n $changed ]]; then
        if [[ -n $previous ]]; then mv -f "$previous" "$caddyfile"; else rm -f "$caddyfile"; fi
    fi
    rm -rf "$work"
}
trap restore_caddyfile EXIT
if [[ -f $caddyfile && $(<"$caddyfile") == "$desired" ]]; then
    info "Caddyfile is up to date"
else
    if [[ -f $caddyfile ]]; then
        # Keep the first file that Sokmo did not write, such as the package's welcome page.
        if ! grep -qF "$marker" "$caddyfile" && [[ ! -e $caddyfile.before-sokmo ]]; then
            cp -p "$caddyfile" "$caddyfile.before-sokmo"
            info "Saved the previous Caddyfile as $caddyfile.before-sokmo"
        fi
        previous=$caddyfile.sokmo-prev
        cp -p "$caddyfile" "$previous"
    fi
    printf '%s\n' "$desired" >"$caddyfile.sokmo-new"
    chmod 644 "$caddyfile.sokmo-new"
    mv -f "$caddyfile.sokmo-new" "$caddyfile"
    changed=1
    info "Wrote $caddyfile"
fi

if ! check=$(caddy validate --config "$caddyfile" --adapter caddyfile 2>&1); then
    fail 3 "Caddy rejects the config. Check $sites_dir and the global options. ${check##*$'\n'}"
fi

systemctl enable caddy.service >/dev/null
# A reload cannot move the admin API from TCP to the socket (it would look for
# the new socket), so the first run on a server restarts Caddy once instead.
if grep -q . < <(ss -Htln 'sport = :2019' 2>/dev/null); then
    restart_caddy=1
fi
if ! systemctl is-active --quiet caddy.service; then
    # Exit 1: systemd does not know it yet. And between two tries, a start would wait for the next one.
    systemctl reset-failed caddy.service 2>/dev/null || true
    systemctl restart caddy.service
elif [[ -n $restart_caddy ]]; then
    info "Restarting Caddy to move its admin API to $admin_socket"
    systemctl restart caddy.service
elif [[ -n $changed ]]; then
    systemctl reload caddy.service
fi
systemctl is-active --quiet caddy.service || fail 3 "Caddy is not running. See: journalctl -u caddy -n 50"
for _ in 1 2 3 4 5 6 7 8 9 10; do
    [[ -S $admin_socket ]] && break
    sleep 0.5
done
[[ -S $admin_socket ]] || fail 3 "Caddy's admin socket $admin_socket did not appear. See: journalctl -u caddy -n 50"
if grep -q . < <(ss -Htln 'sport = :2019' 2>/dev/null); then
    fail 3 "Something still listens on port 2019, so Caddy's admin API may be open to local processes."
fi
changed=
if [[ -n $previous ]]; then rm -f "$previous"; fi
info "Caddy's admin API is on $admin_socket, reachable by root and the caddy user only"

# Caddy's logs. By default they go to stderr, so to the journal, which step 2
# caps at 500 MB. A site that logs to a file (`output file /var/log/caddy/...`)
# gets Caddy's own rolling: 100 MiB per file, 10 files, 90 days, compressed.
# logrotate must not rotate the same files: it would rename the file under
# Caddy, and a *.log glob also matches Caddy's rolled backups.
log_dir=/var/log/caddy
if id caddy >/dev/null 2>&1; then
    [[ ! -L $log_dir ]] || fail 3 "$log_dir is a symlink. Remove it and run this step again."
    install -d -m 755 -o caddy -g caddy "$log_dir"
fi
if rotating=$(grep -lsF "$log_dir" /etc/logrotate.conf /etc/logrotate.d/* 2>/dev/null) && [[ -n $rotating ]]; then
    warn "logrotate also rotates $log_dir (${rotating//$'\n'/, }), and Caddy rolls its own log files."
    warn "  Remove that logrotate rule, or use roll_disabled in the Caddy log blocks, so only one of them does it."
fi
if unbounded=$(grep -lsw roll_disabled "$caddyfile" "$sites_dir"/*.caddy 2>/dev/null) && [[ -n $unbounded ]]; then
    if [[ -z ${rotating:-} ]]; then
        warn "roll_disabled is set in ${unbounded//$'\n'/, } and no logrotate rule covers $log_dir, so those log files grow without limit."
    fi
fi
if [[ -d $log_dir ]]; then
    info "Caddy log files: $(du -sh "$log_dir" 2>/dev/null | cut -f1) in $log_dir (most logs go to the journal)"
fi

site_count=$(find "$sites_dir" -maxdepth 1 -name '*.caddy' | wc -l)
ok "Caddy ready ($site_count site file(s) in $sites_dir)"
