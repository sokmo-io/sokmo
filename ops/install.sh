#!/usr/bin/env bash
# Install (or upgrade) the Sokmo panel on a fresh Ubuntu 24.04 or 26.04 LTS server.
#
#   curl -fsSL https://sokmo.io/install.sh | sudo bash
#
# That script (public/install.sh of the website) runs this file from the newest release. Without --domain,
# this one asks for what it needs on the terminal. On a server that has the panel it asks nothing and
# updates it with the settings of the first install.
#
# Options:
#   --domain <host>   the panel's domain; its DNS must point at this server for HTTPS. With it, nothing
#                     is asked. Required without a terminal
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
# The terminal shows a few parts in plain words. What the steps print is in /var/log/sokmo-install.log.
# An update from the panel prints everything, as its log needs it.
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
# 1 after `--email ''`, which takes a saved address away.
no_email=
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
web_unit=sokmo-web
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
# The name of the first backup since the last good install, while an upgrade is not done.
first_backup=$state_dir/first-backup
# The new domain, from before APP_URL has it until the settings do.
domain_note=$state_dir/domain-change
# What ops/restore.sh is doing, until it is done.
restore_note=$state_dir/restoring
# What a person answered. A first install that was stopped offers it again.
answers=$settings.asked
log=/var/log/sokmo-install.log
# The database packages that step 02-packages has put on hold.
held_list=/var/lib/sokmo-held-packages
# The updater's scripts, and the progress it shows to the panel.
updater_dir=/usr/local/lib/sokmo-update
update_dir=/var/lib/sokmo-update
local_dir=/var/lib/sokmo-local-server
# The one command for a lost password or second factor. There is no general `sokmo` command.
rescue=/usr/local/sbin/sokmo-rescue

# Why `fail` ended this run. A full disk can take the log too.
failed=
# A lost SSH session must not stop a rollback, so a failed write is ignored.
info() { printf '[info] %s\n' "$*" || true; }
ok() { printf '[ok] %s\n' "$*" || true; }
warn() { printf '[warn] %s\n' "$*" || true; }
fail() {
    local code=$1
    shift
    failed=$*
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

# BEGIN FOREIGN CHECK
# Says why Sokmo cannot put its PostgreSQL here, and nothing when it can or has done so. Sokmo writes its package source
# before the first package, so a run that was cut off is known by that.
postgresql_in_the_way() {
    local packages program status=0
    if grep -qs '^# Managed by Sokmo\.' /etc/apt/sources.list.d/pgdg.sources ||
        grep -Eqs '^[[:space:]]*sokmo[[:space:]]+postgres[[:space:]]+postgres' /etc/postgresql/*/*/pg_ident.conf; then
        return 0
    fi
    # The programs that only connect to a PostgreSQL are not in the way.
    packages=$(dpkg-query -W -f='${db:Status-Status} ${Package}\n' 'postgresql-*' 2>/dev/null) || status=$?
    # 1 is "no such package".
    if ((status > 1)); then
        echo "Sokmo could not read the list of installed packages, so it does not know whether PostgreSQL is here. See why with: sudo dpkg --audit. Then try again."
        return 0
    fi
    packages=$(grep -E ' postgresql-[0-9]+$' <<<"$packages" | grep -vE '^(not-installed|config-files) ' || true)
    if [[ -n $packages ]] || ls /etc/postgresql/*/*/postgresql.conf >/dev/null 2>&1; then
        echo "PostgreSQL is on this server already, and Sokmo did not install it. Sokmo does not take it over. Use another server."
        return 0
    fi
    # One in a container, for example. The new one would get another port, where nothing finds it.
    # `ss` can end with 0 when it could not ask, and then it says only why.
    program=$(ss -Hltnp 'sport = :5432' 2>&1) || status=2
    if ((status > 1)) || [[ -n $program && $program != *LISTEN* ]]; then
        echo "Sokmo could not see whether a program has port 5432, which PostgreSQL needs. See why with: sudo ss -ltnp. Then try again."
        return 0
    fi
    [[ -n $program ]] || return 0
    program=$(sed -nE 's/.*users:\(\("([^"]+)".*/\1/p' <<<"$program" | sort -u | head -n 1)
    echo "${program:-Another program} has port 5432, which Sokmo's PostgreSQL needs. Use another server, or stop it first."
}
# END FOREIGN CHECK

usage() {
    cat <<'USAGE'
Usage: install.sh [--domain <host>] [--email <addr>] [--web-server nginx|caddy] [--version <tag>]
                  [--repo <owner/name>]

  Without --domain it asks for what it needs, or updates the panel that is here.

  --domain      the panel's domain; its DNS must point at this server (required without a terminal)
  --email       your contact address for Let's Encrypt (optional); it sends no warning before a
                certificate expires
  --web-server  what serves the panel, nginx or caddy (default: nginx); it cannot be changed later
  --version     a release tag such as v0.1.0 (default: the newest panel release)
  --repo        the GitHub repository to download from (default: sokmo-io/sokmo)
USAGE
}

is_domain() { [[ $1 =~ ^([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}$ ]]; }

# No spaces, quotes or braces: the address goes into the web server's configuration as one token.
is_email() {
    # shellcheck disable=SC2016 # the backtick is a literal character here
    local email_re='^[^[:space:]@{}"`]+@[^[:space:]@{}"`]+\.[^[:space:]@{}"`]+$'
    [[ $1 =~ $email_re ]]
}

# An address from an example. Let's Encrypt refuses it, and then the panel would have no certificate.
is_nobodys() {
    local host=${1##*@}
    host=${host,,}
    [[ .${host%.} =~ \.(example\.(com|net|org)|example|test|invalid|localhost)$ ]]
}

parse_args() {
    read_args "$@"
    check_args
}

read_args() {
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
                    --domain)
                        [[ -n $2 ]] || fail 2 "--domain needs a value."
                        domain=$2
                        ;;
                    --email)
                        email=$2 no_email=
                        [[ -n $email ]] || no_email=1
                        ;;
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
}

check_args() {
    domain=${domain,,}
    [[ -n $domain ]] || fail 2 "--domain is required (for example --domain panel.example.com)."
    is_domain "$domain" || fail 2 "--domain is not a hostname: $domain"
    # An update never stops because of what was saved before.
    if [[ -n $email && -n $updating ]] && is_nobodys "$email"; then email=; fi
    [[ -z $email ]] || is_email "$email" || fail 2 "--email is not an email address: $email"
    [[ -z $email ]] || ! is_nobodys "$email" ||
        fail 2 "Let's Encrypt refuses $email, because it is an example address. Use your own, or leave --email out."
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

# Before anything is written, with questions and without. A panel that is here has its own PostgreSQL. Settings without
# a usable domain are none, as in find_domain.
check_postgresql() {
    local found
    [[ -z $verified && ! -L $app_dir/current ]] || return 0
    ! is_domain "$(saved domain "$settings")" || return 0
    found=$(postgresql_in_the_way)
    [[ -n $found ]] || return 0
    [[ -z $screen ]] || refuse "$found"
    fail 2 "$found Nothing was changed on this server."
}

# --- What a person sees ----------------------------------------------------------------------
# The steps print to the log. `screen` is the descriptor of the terminal, or empty in an update from the
# panel, which has no screen: then everything below does nothing.
screen=

# Chooses signs, colours and the length of a line for descriptor $1.
look() {
    screen=$1
    width=$(stty size <&"$1" 2>/dev/null) || width=80
    width=$((${width#* } - 6))
    ((width >= 24 && width <= 74)) || width=74
    redraw='' bold='' dim='' teal='' amber='' red='' underline='' reset=''
    good=✓ bad=✗ busy=● later=○ prompt=›
    # The console of a provider often has the font of Linux, without these signs.
    case ${TERM:-dumb} in dumb | linux) good=+ bad=x busy='*' later=- prompt='>' ;; esac
    if [[ -t $1 && ${TERM:-dumb} != dumb && -z ${NO_COLOR:-} ]]; then
        redraw=1 bold=$'\e[1m' dim=$'\e[2m' teal=$'\e[36m' amber=$'\e[33m' red=$'\e[31m' underline=$'\e[4m' reset=$'\e[0m'
    fi
}
say() { [[ -z $screen ]] || printf '  %s\n' "$*" >&"$screen" || true; }
gap() { [[ -z $screen ]] || echo >&"$screen" || true; }
# A sentence of any length, with a sign in front of it when $1 is not empty.
note() {
    local line lead=${1:+$1 }
    while IFS= read -r line; do
        say "$lead${line% }"
        lead=${1:+  }
    done < <(fold -s -w "$width" <<<"$2")
}
passed() { note "$teal$good$reset" "$1"; }
beware() { note "$amber!$reset" "$1"; }

# The logo, where a terminal has colours, these signs and the room. Else the name in words.
heading() {
    local columns row mark=$teal
    columns=$(stty size <&"$screen" 2>/dev/null) || columns=0
    if [[ -z $redraw || ${TERM:-} == linux || ${columns#* } -lt 70 ]]; then
        say "${bold}Sokmo ${version#v}$reset  ${dim}Install the panel on this server$reset"
        return 0
    fi
    [[ $TERM != *256color* ]] || mark=$'\e[38;5;43m'
    for ((row = 0; row < ${#logo[@]}; row += 2)); do
        say "$mark${logo[row]}$reset    $bold${logo[row + 1]}$reset"
    done
    gap
    say "${bold}Panel ${version#v}$reset  ${dim}Install on this server$reset"
}
logo=(
    '     ▄██████▄  ' '                  ▄▄'
    '   ▄██████████▄' ' ▄▄▄▄▄    ▄▄▄▄▄   ██   ▄▄  ▄▄▄▄▄▄▄    ▄▄▄▄▄'
    '   ▀▀▀▀▀▀▀▀▀▀▀▀' '██   ▀▀  ██   ██  ██ ▄█▀   ██ ██ ██  ██   ██'
    '▄▄▄▄▄▄▄▄▄▄▄▄   ' ' ▀▀▀▀█▄  ██   ██  ██▀█▄    ██ ██ ██  ██   ██'
    '▀██████████▀   ' '▀█▄▄▄█▀  ▀█▄▄▄█▀  ██  ▀█▄  ██ ██ ██  ▀█▄▄▄█▀'
    '  ▀██████▀     ' ''
)

# --- Questions -------------------------------------------------------------------------------
stopped_early() {
    gap
    say "Stopped. Nothing has changed on this server."
    gap
    exit "${1:-130}"
}

# For a server that the panel cannot run on.
refuse() {
    note "$red$bad$reset" "$1"
    stopped_early 2
}

# answer <if empty>: reads one line from the terminal into `reply`.
answer() {
    printf '  %s ' "$teal$prompt$reset" >&"$screen"
    IFS=$' \t\r' read -r reply <&"$screen" || stopped_early
    [[ -z $reply && -n ${1:-} ]] || return 0
    reply=$1
    [[ -z $redraw ]] || printf '\e[1A\r\e[K' >&"$screen"
    say "$teal$prompt$reset $reply"
}

# yes_or_no <question> <y or n>: the second one is what Enter means.
yes_or_no() {
    local choices='[Y/n]'
    [[ $2 == y ]] || choices='[y/N]'
    while :; do
        printf '  %s %s ' "$1" "$dim$choices$reset" >&"$screen"
        IFS=$' \t\r' read -r reply <&"$screen" || stopped_early
        case ${reply:-$2} in
            [Yy] | [Yy][Ee][Ss]) return 0 ;;
            [Nn] | [Nn][Oo]) return 1 ;;
        esac
    done
}

saved() { sed -n "s/^$1=//p" "$2" 2>/dev/null || true; }

memory_mib() { awk '/^MemTotal:/ { printf "%d", $2 / 1024 }' /proc/meminfo; }
boot_id() { cat /proc/sys/kernel/random/boot_id; }

# Below these, step 1 refuses the server. Under 4 GB of disk, step 2 leaves out the swap file.
look_at_server() {
    local memory disk
    memory=$(memory_mib)
    disk=$(df -Pm / | awk 'NR == 2 { print $4 }')
    passed "$os_name, x86-64"
    check_postgresql
    ((memory >= 900)) || refuse "The panel needs at least 1 GB of memory, and this server has $memory MB. Give it more, or use another server."
    ((disk >= 2048)) || refuse "The panel needs at least 2 GB of free disk, and this server has $disk MB. Free some space, or use another server."
    if ((disk >= 4096)); then
        passed "$(((memory + 512) / 1024)) GB memory, $((disk / 1024)) GB of disk free"
    else
        beware "$(((memory + 512) / 1024)) GB memory, but only $disk MB of disk free. The panel fits. There may be no room for a swap file, and little for backups before an update."
        yes_or_no "Go on with this disk?" n || stopped_early
    fi
}

# A web server that is somebody's own. Sokmo replaces the configuration of the same one, and cannot
# share the ports with another.
look_at_web_server() {
    local name running
    running=$({
        for name in nginx caddy; do ! systemctl is-active --quiet "$name.service" || echo "$name"; done
        ss -Hltnp '( sport = :80 or sport = :443 )' | sed -nE 's/.*users:\(\("([^"]+)".*/\1/p'
    } | sort -u | tr '\n' ' ')
    running=${running% }
    if [[ -z $running ]]; then
        was_free=1
        passed "No web server runs here yet"
    elif [[ $running == "$(cat "$web_server_file" 2>/dev/null)" ]]; then
        web_server=${web_server:-$running}
        passed "$(web_server_name "$running") is here from the run before"
    elif [[ $running == "$web_server" ]]; then
        beware "$(web_server_name "$running") runs here already. Sokmo replaces its configuration."
    elif [[ -z $web_server && ($running == nginx || $running == caddy) ]]; then
        beware "$(web_server_name "$running") runs here already. Sokmo would replace its configuration, and what it serves now would stop. An empty server is the safe choice."
        yes_or_no "Replace the configuration of $(web_server_name "$running")?" n || stopped_early
        web_server=$running
    else
        refuse "The panel needs ports 80 and 443 for its web server, and this runs here already: $running. Start with an empty server."
    fi
}

# The addresses of this server that the internet can reach. Behind NAT there are none.
own_addresses() {
    hostname -I | tr ' ' '\n' |
        grep -vE '^$|^(10|127)\.|^192\.168\.|^169\.254\.|^172\.(1[6-9]|2[0-9]|3[01])\.|^100\.(6[4-9]|[7-9][0-9]|1[01][0-9]|12[0-7])\.|^f[cdef]' || true
}

# The addresses of $1 in the DNS. Not from /etc/hosts, where a server often has its own name, and not
# from a cache, because a person looks again after a change. A lookup without an answer adds `unknown`.
# Without the resolver of systemd nothing says whether there is no record or no answer, so both are `unknown`.
addresses_of() {
    local type answer
    if command -v resolvectl >/dev/null && systemctl is-active --quiet systemd-resolved.service; then
        for type in A AAAA; do
            answer=$(LC_ALL=C timeout --foreground 10 resolvectl query --cache=no --synthesize=no --legend=no \
                --type="$type" "$1" 2>&1) || grep -Eq "not found|does not have any RR" <<<"$answer" || echo unknown
            sed -nE 's/.* IN (A|AAAA) ([0-9A-Fa-f.:]+).*/\2/p' <<<"$answer"
        done
    else
        answer=$(timeout --foreground 10 getent -s hosts:dns ahosts "$1") || echo unknown
        awk 'NF { print $1 }' <<<"$answer" | sort -u
    fi
}

# The networks of Cloudflare's proxy, as in crates/sokmo-engine/src/arrival.rs.
cloudflare=(173.245.48.0/20 103.21.244.0/22 103.22.200.0/22 103.31.4.0/22 141.101.64.0/18 108.162.192.0/18
    190.93.240.0/20 188.114.96.0/20 197.234.240.0/22 198.41.128.0/17 162.158.0.0/15 104.16.0.0/13 104.24.0.0/14
    172.64.0.0/13 131.0.72.0/22)
is_cloudflare() {
    local network a b c d e f g h size
    if [[ $1 == *:* ]]; then
        [[ ${1,,} =~ ^(2400:cb00|2606:4700|2803:f800|2405:b500|2405:8100|2a06:98c[0-7]|2c0f:f248): ]]
        return
    fi
    IFS=. read -r a b c d <<<"$1"
    for network in "${cloudflare[@]}"; do
        IFS=./ read -r e f g h size <<<"$network"
        (((((a ^ e) << 24 | (b ^ f) << 16 | (c ^ g) << 8 | (d ^ h)) >> (32 - size)) != 0)) || return 0
    done
    return 1
}

# The addresses among the lines $2 of the same family as $1.
like() { if [[ $1 == *:* ]]; then grep : <<<"$2"; else grep -F . <<<"$2"; fi || true; }

# "Full (strict)" needs a certificate on this server, and with "Flexible" the panel does not open. So the order counts.
cloudflare_order='At Cloudflare, do this in order: set the record to "DNS only", wait until the panel opens, choose "Full (strict)" under SSL/TLS, Overview, Configure, and only then turn the proxy on. With "Flexible" the panel goes in circles and does not open.'

# Says where $domain leads, and keeps it in `leads` for the end. Returns 1 when that is not this server, as far as this
# server can know, and 2 when the DNS did not answer.
# `other` is an address that this server does not have. `unsure` is one that it cannot judge, because it knows no public
# address of that family: behind NAT it can still be the right one.
check_dns() {
    local found own here='' proxy='' address record=A compare
    leads=away other='' unsure='' family=IPv4
    found=$(addresses_of "$domain")
    own=$(own_addresses)
    # The first is IPv4 when there is one.
    server_address=${own%%$'\n'*}
    if [[ $found == *unknown* ]]; then
        beware "This domain could not be checked in the DNS, so it is not clear yet where it leads."
        leads=unknown
        return 2
    elif [[ -z $found ]]; then
        [[ $server_address != *:* ]] || record=AAAA
        beware "There is no DNS record for it yet. Where you manage the domain, add an $record record with ${server_address:-the public address of this server}."
        return 1
    fi
    for address in $found; do
        if grep -Fxq "$address" <<<"$own"; then
            here=${here:-$address}
        elif is_cloudflare "$address"; then
            proxy=${proxy:-$address}
        elif [[ -z $(like "$address" "$own") ]]; then
            unsure=${unsure:-$address}
        else
            other=${other:-$address}
        fi
    done
    [[ $unsure != *:* ]] || family=IPv6
    compare="This server does not know a public $family address of its own. Compare it with the one at your provider."
    if [[ -n $other && -n $here ]]; then
        leads=both
        beware "Points to this server ($here), and also to $other, which this server does not have. Compare it with the addresses at your provider."
        return 1
    elif [[ -n $other ]]; then
        own=$(like "$other" "$own")
        beware "Points to $other, and this server is ${own%%$'\n'*}"
        return 1
    elif [[ -n $unsure && -n $here ]]; then
        leads=partly
        passed "Points to this server $dim($here)$reset"
        note ' ' "It also points to $unsure. $compare"
    elif [[ -n $unsure ]]; then
        leads=private
        passed "Points to $unsure"
        note ' ' "$compare"
    elif [[ -z $proxy ]]; then
        leads=here
        passed "Points to this server $dim($here)$reset"
    else
        leads=cloudflare
        passed "Goes through Cloudflare $dim($proxy)$reset"
        note ' ' "Make sure that it leads to this server there${server_address:+: $server_address}."
        note ' ' "$cloudflare_order"
    fi
}

ask_domain() {
    local default=$1
    while :; do
        say "${bold}Domain of the panel$reset${default:+  ${dim}Enter for $default$reset}"
        while :; do
            answer "$default"
            domain=${reply,,}
            ! is_domain "$domain" || break
            beware "Type a domain without https://, such as panel.example.com"
        done
        while ! check_dns; do
            gap
            say "${bold}Enter$reset  look again"
            say "${bold}s$reset      skip, and correct the DNS later"
            say "${bold}c$reset      type another domain"
            answer
            case $reply in
                '') ;;
                [Ss]) return 0 ;;
                [Cc]) gap; continue 2 ;;
            esac
        done
        return 0
    done
}

ask_email() {
    local default=$1 enter='to leave out'
    ! is_nobodys "$default" || default=
    [[ -z $default ]] || enter="for $default"
    say "${bold}Email for Let's Encrypt$reset  ${dim}optional, Enter $enter$reset"
    while :; do
        answer "$default"
        # certbot, which works beside Nginx, reads = and # as its own signs.
        if [[ -z $reply ]]; then break; fi
        if is_nobodys "$reply"; then
            beware "Let's Encrypt refuses an example address. Type your own, or only Enter"
        elif is_email "$reply" && [[ $reply != *[=#]* ]]; then
            break
        else
            beware "Type an address such as name@domain.com, or only Enter"
        fi
    done
    email=$reply
}

ask_web_server() {
    local default=${1:-nginx} other=caddy
    [[ $default == nginx ]] || other=nginx
    say "${bold}Web server$reset  ${dim}Enter for $(web_server_name "$default"), or type $other$reset"
    note '' "Both do the same for the panel: Nginx is the better known one, and Caddy gets its certificate without a second program. This is only for the panel, not for the servers that you add, and you cannot change it later."
    while :; do
        answer "$(web_server_name "$default")"
        web_server=${reply,,}
        [[ $web_server != nginx && $web_server != caddy ]] || return 0
        beware "Type nginx or caddy"
    done
}

# Asks for what the options leave out. Nothing here changes the server.
ask() {
    settings_were=$(cat "$settings" 2>/dev/null || true)
    look 4
    trap 'stopped_early' INT TERM HUP
    resolve_version
    gap
    heading
    gap
    look_at_server
    # A panel without saved settings keeps its web server, and .env knows its domain.
    if [[ -L $app_dir/current ]]; then
        domain=$(sed -n 's|^APP_URL=https://||p' "$app_dir/shared/.env" 2>/dev/null | tail -n 1)
        is_domain "$domain" || domain=
    else
        look_at_web_server
    fi
    gap
    ask_domain "$(saved domain "$answers" | grep . || printf '%s' "$domain")"
    gap
    if [[ -z $email && $no_email != 1 ]]; then
        ask_email "$(saved email "$answers")"
        gap
    fi
    if [[ -z $web_server && ! -L $app_dir/current ]]; then
        ask_web_server "$(saved web_server "$answers")"
        gap
    fi
    if [[ ! -L $app_dir/current ]]; then
        note '' "Sokmo keeps its own data in PostgreSQL and looks after it. Your sites can use MySQL, MariaDB or PostgreSQL."
        gap
    fi
    yes_or_no "Install Sokmo ${version#v} now?" y || stopped_early
    asked=1
    trap - INT TERM HUP
    screen=
    exec 4>&-
}

# Takes the domain from the first install, or asks for it.
find_domain() {
    local known
    known=$(saved domain "$settings")
    if is_domain "$known"; then
        domain=$known
        [[ $no_email == 1 ]] || email=${email:-$(saved email "$settings")}
        ! is_nobodys "$email" || email=
    elif (: <>/dev/tty) 2>/dev/null; then
        check_server
        exec 4<>/dev/tty
        ask
    fi
}

# --- Progress --------------------------------------------------------------------------------
parts=()
part=-1
part_started=0
ticker=
echo_state=

duration() { if (($1 < 60)); then printf '%d s' "$1"; else printf '%d min %d s' $(($1 / 60)) $(($1 % 60)); fi; }

# draw_part <number> <sign> <style of the name>: writes that line of the list again, with its time.
draw_part() {
    local up=$((${#parts[@]} - $1 + 2))
    printf '\e[%dA\r\e[K  %s %s%-32s%s %s%9s%s\e[%dB\r' "$up" "$2" "$3" "${parts[$1]}" "$reset" \
        "$dim" "$(duration $((SECONDS - part_started)))" "$reset" "$up" >&"$screen" || true
}

start_progress() {
    local new name size rows columns title="Installing Sokmo ${version#v}"
    # The folder is open to the group syslog, so the file is made under a name that nobody can guess. The
    # log of the run before stays beside it.
    rm -f "$log".new.*
    new=$(mktemp "$log.new.XXXXXX")
    [[ ! -e $log ]] || mv -fT "$log" "$log.1"
    exec 3>&1 >>"$new" 2>&1
    mv -fT "$new" "$log"
    look 3

    release_before=$(serving_version)
    if [[ -f $settings && $release_before == "$version" ]]; then
        title+=" again"
    elif [[ -f $settings && -n $release_before ]]; then
        title="Updating Sokmo ${release_before#v} to ${version#v}"
    fi
    parts=("Download and check the signature" "Ubuntu packages" "PostgreSQL 18" Firewall
        "$(web_server_name "$web_server")" "The panel and its database" "Start and check")
    # Lines that wrap or scroll away cannot be written again.
    if [[ -n $redraw ]]; then
        size=$(stty size <&3) || size='24 80'
        read -r rows columns <<<"$size"
        ((rows >= 14 && columns >= 60)) || redraw=
    fi

    gap
    say "$bold$title$reset"
    [[ -n $asked ]] || say "${dim}https://$domain, behind $(web_server_name "$web_server")$reset"
    gap
    if [[ -z $redraw ]]; then
        say "Everything it prints is in $log"
        gap
        return
    fi
    for name in "${parts[@]}"; do say "$dim$later $name$reset"; done
    gap
    say "${dim}Everything it prints is in $log$reset"
    # An Enter would move the list. Only after the questions: a run in the background may not do this.
    if [[ -n $asked ]] && echo_state=$(stty -g <&3); then stty -echo <&3; fi
}

stop_ticker() {
    [[ -n $ticker ]] || return 0
    kill "$ticker" 2>/dev/null || true
    wait "$ticker" 2>/dev/null || true
    ticker=
}

# end_part <ok or failed>
end_part() {
    local sign=$teal$good$reset style='' text
    ((part >= 0)) || return 0
    stop_ticker
    text=$(duration $((SECONDS - part_started)))
    if [[ $1 == failed ]]; then sign=$red$bad$reset style=$bold text="failed after $text"; fi
    if [[ -n $redraw ]]; then
        draw_part "$part" "$sign" "$style"
    else
        printf '%9s\n' "$text" >&"$screen" || true
    fi
}

# next_part <number>: the one before it is done. The numbers are those of `parts`.
next_part() {
    [[ -n $screen ]] || return 0
    end_part ok
    part=$1 part_started=$SECONDS
    if [[ -n $redraw ]]; then
        draw_part "$part" "$teal$busy$reset" "$bold"
        # Without the lock, and not longer than this run.
        while sleep 1 && kill -0 $$; do draw_part "$part" "$teal$busy$reset" "$bold"; done 9>&- &
        ticker=$!
    else
        printf '  %-32s ' "${parts[$part]}" >&"$screen" || true
    fi
    ((part != 5)) || log_from=$(stat -c %s "$log")
}

# What the installer itself warned about. The steps before it warn about things that they then solve.
show_warnings() {
    local line
    while IFS= read -r line; do beware "$line"; done < <(tail -c "+$((log_from + 1))" "$log" | sed -n 's/^\[warn\] //p')
}

# Prints why this run failed, in the words of the step that stopped it.
reason() {
    local line host=
    # Lines such as `install: line 7: "…" exited with 1` are for the log.
    line=$(grep -aE '^\[(err|fail)\] ' "$log" | grep -avE '^\[err\] [0-9a-z-]+: line [0-9]+: ' | tail -n 1 | cut -d ' ' -f 2-)
    line=${failed:-$line}
    case $line in
        *'apt mirror http'*) host=$(grep -oE 'https?://[^/ ]+' <<<"$line") ;;
        'apt-get update kept failing'*) host=$(grep -aoE 'Failed to fetch https?://[^/ ]+' "$log" | tail -n 1) ;;
    esac
    if [[ -n $host ]]; then
        line="Ubuntu could not reach ${host##*[/@]}."
    elif [[ -z $line ]]; then
        line=$(grep -a '^E: ' "$log" | tail -n 1)
        line=${line:+Ubuntu says: ${line#E: }}
    fi
    printf '%s' "${line:-A command in this part failed.}"
}

show_failure() {
    local status=$1 runs
    gap
    case $status in
        129 | 130 | 141 | 143) say "Stopped before it was done." ;;
        *) note '' "$(reason)" ;;
    esac
    show_warnings
    runs=$(serving_version)
    if [[ -n $release_before && -n $runs ]]; then
        say "The panel on this server is Sokmo ${runs#v}."
    else
        say "The panel is not installed yet."
    fi
    gap
    # 2 is a server or an option that will be refused again.
    ((status == 2)) || say "Run the same line again. What is done stays done."
    say "${dim}Details:$reset sudo less $log"
    gap
}

# The line below "is ready". The first account is made at this address, so it says what still waits, and for whom.
show_address() {
    local address
    screen='' check_dns || true
    address=${server_address:-the public address of this server}
    case $leads in
        here) passed "$domain leads to this server" ;;
        both) beware "$domain leads to this server, and also to $other, which this server does not have. Compare it with the addresses at your provider. If it is another server, correct that record." ;;
        partly) beware "$domain leads to this server, and also to $unsure. Sokmo could not check that one, because this server does not know a public $family address of its own. Compare it with the one at your provider." ;;
        cloudflare) beware "Sokmo could not check whether $domain leads here, because it goes through Cloudflare. Its record there must lead to $address."
            note ' ' "$cloudflare_order" ;;
        private) beware "Sokmo could not check whether $domain leads here. It leads to $unsure, and this server does not know a public $family address of its own. Compare it with the one at your provider." ;;
        unknown) beware "Sokmo could not check in the DNS whether $domain leads here. Its record must lead to $address." ;;
        *) beware "$domain does not lead here yet. Correct its DNS first${server_address:+: this server is $server_address}. If that takes longer than a day, run the same line again for a new link." ;;
    esac
}

# show_ready <link>: the link opens the first account, so it goes to a terminal and nowhere else.
show_ready() {
    local wait="The page opens when its certificate is there, usually within a minute." unit=caddy
    [[ $web_server == caddy ]] || unit=sokmo-certificates
    [[ -n $screen ]] || return 0
    end_part ok
    gap
    say "$teal$good$reset $bold$(printf '%-32s' "Sokmo ${version#v} is ready")$reset $dim$(printf '%9s' "$(duration $((SECONDS - started)))")$reset"
    [[ -z $1 ]] || show_address
    show_warnings
    gap
    if [[ -z $1 ]]; then
        say "Open $teal${underline}https://$domain$reset"
        gap
        return 0
    fi
    if [[ -t $screen ]]; then
        say "Open this private link to create your account:"
        gap
        say "$teal$underline$1$reset"
        gap
        say "${dim}It works once, for 24 hours. Only you have it.$reset"
        say "${dim}To see it again:$reset sudo cat /root/sokmo-setup-link"
    else
        say "To see the private link that creates your account:"
        say "sudo cat /root/sokmo-setup-link"
    fi
    case $leads in
        here) ;;
        away) wait="The page usually opens a minute after $domain leads here." ;;
        *) wait="If the page does not open, look first where $domain leads. After that, its certificate usually takes a minute." ;;
    esac
    note '' "$dim$wait$reset"
    say "${dim}If it takes longer:$reset sudo journalctl -u $unit"
    gap
}

# Prints the tag of the newest panel release. GitHub's own "latest" is no use here: the server agent
# publishes its releases (agent-v…) in the same repository. Tags are compared as versions, not dates.
latest_tag() {
    local api="https://api.github.com/repos/$repo/releases" page=1 answer status fields tags='' newest
    while :; do
        answer=$(curl -sS --retry 2 --retry-max-time 60 --max-time 30 -H 'Accept: application/vnd.github+json' \
            -w '\n%{http_code}' "$api?per_page=100&page=$page") || fail 3 "Cannot reach $api. Check the network and DNS of this server, then try again."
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

resolve_version() {
    [[ $version == latest ]] || return 0
    version=$(latest_tag) || exit
    [[ $version =~ ^[0-9A-Za-z][0-9A-Za-z.+-]*$ ]] || fail 3 "Unexpected release tag from GitHub: $version"
}

# Binary keyring from ops/sokmo-release-key.asc, embedded for curl | bash.
# Sokmo Release Signing Key, 2223066F7B8879D6876312624025241055F7D0F7.
release_keyring() {
    base64 -d <<'KEY'
mDMEazAfDRYJKwYBBAHaRw8BAQdAvpdc1p4/bkzWtqfUPr4ubU1OSLX87mzU3W9h
kgYhMU60GVNva21vIFJlbGVhc2UgU2lnbmluZyBLZXmItQQTFgoAXRYhBCIjBm97
iHnWh2MSYkAlJBBV99D3BQJrMB8NGxSAAAAAAAQADm1hbnUyLDIuNSsxLjEyLDAs
MwIbAwUJCWYBgAULCQgHAgIiAgYVCgkICwIEFgIDAQIeBwIXgAAKCRBAJSQQVffQ
9/n4AP9PBELgIb3nU4SYLvohvEGCd314/nAXmVCYM1erNQcpJQD/R0YN19m8JxiL
iMIWHRlZqhvnHYGuUeBlfQwvDJH+gQ0=
KEY
}

new_staging() {
    # Left by a run that was killed; the lock says it is gone.
    rm -rf /root/sokmo-release.*
    staging=$(mktemp -d /root/sokmo-release.XXXXXXXX)
}

# Downloads file $2 of the release into $1.
download_file() {
    local url="https://github.com/$repo/releases/download/$version/$2" status code=0
    # A connection that stalls for a minute counts as failed.
    status=$(curl -fsSL --retry 3 --connect-timeout 20 --speed-limit 1000 --speed-time 60 \
        -w '%{http_code}' -o "$1/$2" "$url") || code=$?
    [[ $code != 0 ]] || return 0
    [[ $code != 23 ]] || fail 3 "Download failed: cannot write $1/$2. Check the free space of its disk, then try again."
    case $status in
        404) fail 3 "Download failed: GitHub has no $url. Check that this release exists, or try again later." ;;
        4?? | 5??) fail 3 "Download failed: GitHub answered with status $status for $url. Try again in a few minutes." ;;
        *) fail 3 "Download failed: $url. Check the network and DNS of this server, then try again." ;;
    esac
}

# Downloads the release into $1 and verifies it before extraction.
download_release() {
    local dir=$1
    step download
    info "Downloading Sokmo $version from github.com/$repo"
    download_file "$dir" "$asset"
    download_file "$dir" SHA256SUMS
    download_file "$dir" SHA256SUMS.sig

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
    [[ -f $dir/release/ops/install.sh && -f $dir/release/ops/update.sh && -f $dir/release/ops/restore.sh ]] ||
        fail 3 "The release has no ops/install.sh, ops/update.sh or ops/restore.sh."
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
    if [[ (-z $asked || -n $was_free) && ! -f $web_server_file ]] && systemctl is-active --quiet "$web_server.service"; then
        fail 2 "$(web_server_name "$web_server") already runs on this server, and its configuration would be replaced. Start with a fresh server, or use --web-server $web_server when nothing here needs it."
    fi
}

run_provision_steps() {
    local steps=$1/ops/provision step without=
    # Without an address, the step keeps the one that the web server has.
    if [[ $no_email == 1 && -z $updating ]]; then without=1; fi
    for step in 01-connect 02-packages 05-postgresql 06-firewall "07-$web_server"; do
        [[ -f $steps/$step.sh ]] || fail 3 "The release is missing ops/provision/$step.sh."
        if [[ $step == 07-* && $(cat "$web_server_file" 2>/dev/null) != "$web_server" ]]; then
            printf '%s\n' "$web_server" >"$web_server_file.new"
            sync "$web_server_file.new"
            mv -fT "$web_server_file.new" "$web_server_file"
        fi
        case $step in
            01-*) next_part 1 ;;
            05-*) next_part 2 ;;
            06-*) next_part 3 ;;
            07-*) next_part 4 ;;
        esac
        info "Provision step $step"
        # A daemon started by a step must not hold the installer's lock.
        SOKMO_ACME_EMAIL=$email SOKMO_ACME_NO_EMAIL=$without SOKMO_TLS_ASK=http://127.0.0.1:$port/internal/certificates \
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
    # It is hex, so it needs no quoting inside \set. The database is in UTF-8 on every server, as those of
    # sites are (IN_UTF8 in sokmo-engine).
    psql_admin -v role="$db" <<SQL >/dev/null
\set pw '$password'
SELECT format('CREATE ROLE %I LOGIN', :'role') WHERE NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = :'role') \gexec
SELECT format('ALTER ROLE %I WITH LOGIN PASSWORD %L', :'role', :'pw') \gexec
SELECT format('CREATE DATABASE %I OWNER %I', :'role', :'role') || CASE WHEN EXISTS (SELECT FROM pg_database WHERE datname = 'template1' AND pg_encoding_to_char(encoding) = 'UTF8') THEN '' ELSE ' TEMPLATE template0 ENCODING ''UTF8'' LOCALE_PROVIDER libc LOCALE ''C.UTF-8''' END WHERE NOT EXISTS (SELECT 1 FROM pg_database WHERE datname = :'role') \gexec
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
        [[ $current_url == "https://$domain" ]] || brings_domain ||
            warn "APP_URL in .env is '$current_url', not https://$domain. Run the installer again with --domain and the one that is right."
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

# Whether the domain of this run counts, and not the one that the panel had: somebody named it, or there are
# no usable settings, as after a first install that stopped.
brings_domain() { [[ -n $named || -n $asked || ! -f $settings ]]; }

# The panel answers only at APP_URL. Called when no earlier release can come back, because that one needs the
# old one.
follow_domain() {
    local env_file=$app_dir/shared/.env tmp
    brings_domain || return 0
    [[ $(as_sokmo sed -n 's/^APP_URL=//p' "$env_file" | tail -n 1) != "https://$domain" ]] || return 0
    printf '%s\n' "$domain" >"$domain_note"
    sync "$domain_note" "$state_dir"
    as_sokmo rm -f "$env_file.installing".*
    tmp=$(as_sokmo mktemp "$env_file.installing.XXXXXX")
    { echo "APP_URL=https://$domain" && as_sokmo sed '/^APP_URL=/d' "$env_file"; } | as_sokmo tee "$tmp" >/dev/null
    as_sokmo sync -f "$tmp"
    as_sokmo mv -fT "$tmp" "$env_file"
    restart_services
    wait_until_up "$release" ||
        fail 3 "The panel did not start again with the domain $domain: $problem. See: journalctl -u sokmo-web -n 100"
    ok "The panel answers at https://$domain"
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
    # migrations, and every later copy has them too. A panel can have no settings, so the name is on record.
    if [[ -f $first_backup ]]; then first=$backup_dir/$(<"$first_backup"); fi
    if [[ ! -f $first || $settings -nt $first ]]; then
        # The names sort by time.
        first=
        [[ ! -f $settings ]] || first=$(find "$backup_dir" -name "$db-*.dump" -newer "$settings" | sort | head -n 1)
        first=${first:-$backup_dir/$file}
        { printf '%s\n' "${first##*/}" >"$first_backup.new" && sync "$first_backup.new"; } ||
            fail 3 "Could not write to $state_dir, so nothing was migrated. Check the free disk space."
        mv -fT "$first_backup.new" "$first_backup"
        sync "$state_dir"
    fi
    while IFS= read -r old; do
        [[ $old == "$first" ]] || rm -f "$old"
    done < <(printf '%s\n' "$backup_dir/$db"-*.dump | sort -r | tail -n +$((keep_backups + 1)))
}

migrate() {
    info "Running migrations"
    # The panel ends a question after 30 seconds. An index of a large table takes longer. The limit stays
    # below that of the unit of an update (RuntimeMaxSec=3000), which also downloads and makes a backup.
    (cd "$app_dir/releases/$release" && as_sokmo env SOKMO_DB_STATEMENT_SECONDS=2400 "./$binary" migrate --force) ||
        fail 3 "The database migrations failed. Look for the error in the log before you try again."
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
        # cron skips a file with a dot in its name, so it never runs this one beside the real one.
        cp -p "$rollback_dir/sokmo-panel" /etc/cron.d/sokmo-panel.tmp
        mv -fT /etc/cron.d/sokmo-panel.tmp /etc/cron.d/sokmo-panel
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

# As in ops/provision/02-packages.sh. A hold that stays would keep security updates from the database.
release_databases() {
    local held packages
    [[ -s $held_list ]] || return 0
    held=$(dpkg-query -W -f='${db:Status-Want} ${binary:Package}\n') || return 1
    held=$(sed -n 's/^hold //p' <<<"$held") || return 1
    # Only what is still on hold: apt refuses all of them when one is no longer there. grep ends with 1
    # when that is nothing, and with more when it could not look. Then the list has to stay.
    held=$(grep -Fxf "$held_list" <<<"$held") || (($? == 1)) || return 1
    if [[ -n $held ]]; then
        mapfile -t packages <<<"$held"
        apt-mark unhold "${packages[@]}" >/dev/null || return 1
    fi
    rm -f "$held_list"
}

# Tries again every 10 minutes until apt is free. A restart of the server ends that, and `finish` begins again.
# A try that hangs ends before `finish` stops waiting for the lock.
release_databases_later() {
    warn "Another program uses apt, so the database packages are still on hold. See: apt-mark showhold"
    # Not in the updater of an older release.
    grep -qs '^release() {' "$updater_dir/current/update.sh" || return 0
    systemd-run --quiet --collect --unit=sokmo-release-packages --property=Restart=on-failure --property=RestartSec=600 \
        --property=RuntimeMaxSec=8 /bin/bash "$updater_dir/current/update.sh" release 2>/dev/null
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
    rm -rf /root/sokmo-release.* "$rollback_dir.new" "$first_backup.new" "$restore_note.new" "$settings.restore" "$backup_dir"/*.tmp
    # Installers from before wrote sokmo-panel-new, which cron runs too.
    rm -f /etc/cron.d/sokmo-panel.tmp /etc/cron.d/sokmo-panel-new "$held_list.new"
    remove_unpacked_halves
    release_databases || release_databases_later
}

# After signal $1 - 128. An `exit` while on_exit runs would end it, so a second signal must not come to one.
stopped() {
    trap '' HUP INT TERM PIPE
    [[ " ${FUNCNAME[*]} " == *' on_exit '* ]] || exit "$1"
}

on_exit() {
    local status=$?
    # A step without a network ends with 75. For ops/update.sh that is an update that never began.
    [[ -z $updating || $status != 75 ]] || status=1
    trap '' HUP INT TERM PIPE
    set +e
    [[ -z $echo_state ]] || stty "$echo_state" <&3
    if [[ -n $screen && $status != 0 ]]; then
        end_part failed
        log_from=$(stat -c %s "$log")
    fi
    clean_up
    if [[ -n $screen && $status != 0 ]]; then show_failure "$status"; fi
    exit "$status"
}

# Both services write compact JSON with fixed fields.
status_field() { sed -n "s/.*\"$1\":\"\{0,1\}\([^\",}]*\).*/\1/p" "$update_dir/status.json" 2>/dev/null || true; }

# write_status <state> <step> [<from> <to> <started_at>]: shows the panel how its update is going.
# The last three stay as they are when they are left out. A reader never sees half a file: when the disk
# is full, the report from before stays.
write_status() {
    local file=$update_dir/status.json from to started
    from=${3-$(status_field from)} to=${4-$(status_field to)} started=${5-$(status_field started_at)}
    if ! install -m 640 -o root -g "$user" /dev/null "$file.new" ||
        ! printf '{"from":"%s","to":"%s","state":"%s","step":"%s","serving":"%s","boot_id":"%s","started_at":%s,"updated_at":%s}\n' \
            "$from" "$to" "$1" "$2" "$(serving_version)" "$(boot_id)" "$started" "$(date +%s)" >"$file.new" ||
        ! sync "$file.new"; then
        rm -f "$file.new"
        warn "Could not write the progress of the update to $file. Check the free disk space."
        return 1
    fi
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
# Keep local services available while the panel drains, without starting them.
After=ssh.socket ssh.service caddy.service nginx.service mysql.service mariadb.service
After=php8.3-fpm.service php8.4-fpm.service php8.5-fpm.service php8.6-fpm.service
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

    # cron skips a file with a dot in its name, so it never runs this one beside the real one.
    cat >/etc/cron.d/sokmo-panel.tmp <<EOF
# Managed by the Sokmo installer: the panel's scheduler, every minute.
SHELL=/bin/sh
PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
MAILTO=""

* * * * * $user [ ! -d $app_dir/current ] || { cd $app_dir/current && ./$binary schedule:run; } 2>&1 | systemd-cat -t sokmo-scheduler
EOF
    chmod 644 /etc/cron.d/sokmo-panel.tmp
    mv -f /etc/cron.d/sokmo-panel.tmp /etc/cron.d/sokmo-panel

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

# At boot and daemon-reload, order the sites themselves. After= on their slice
# would let them stop alongside the panel. A template drop-in covers every worker.
install_site_order() {
    local dir=/etc/systemd/system-generators
    mkdir -p "$dir"
    cat >"$dir/.sokmo-panel.tmp" <<'EOF'
#!/bin/bash
set -eu
dirs=()
for file in /etc/systemd/system/*-{web,worker@,scheduler,hold,redis}.service; do
    [[ -f $file && ! -L $file ]] || continue
    [[ $(<"$file")$'\n' == *$'\nSlice=sokmo-sites.slice\n'* ]] || continue
    dirs+=("$1/${file##*/}.d")
done
((${#dirs[@]})) || exit 0
mkdir -p "${dirs[@]}"
for dir in "${dirs[@]}"; do
    printf '%s\n' '[Unit]' 'Before=sokmo-web.service sokmo-worker.service sokmo-maintenance.service sokmo-background.service' >"$dir/50-sokmo-panel.conf"
done
EOF
    chmod 755 "$dir/.sokmo-panel.tmp"
    mv -f "$dir/.sokmo-panel.tmp" "$dir/sokmo-panel"
}

install_request() {
    local name=$1 description=$2 run=$3
    write_file "/etc/systemd/system/$name.socket" <<EOF
[Unit]
Description=$description requests from the Sokmo panel

[Socket]
ListenStream=/run/$name.sock
SocketUser=root
SocketGroup=$user
SocketMode=0660
Accept=yes
MaxConnections=1

[Install]
WantedBy=sockets.target
EOF
    # It only answers. The connection closes when this unit ends, so the work has its own unit.
    write_file "/etc/systemd/system/$name@.service" <<EOF
[Unit]
Description=Sokmo panel $description request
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
}

install_local_server() {
    local run="/bin/bash $updater_dir/current/local-server.sh"
    install -d -m 750 -o root -g "$user" "$local_dir"
    install_request sokmo-local-server "Local server" "$run"
    # The two provision steps install packages and create a login. Only this unit needs those rights.
    write_file /etc/systemd/system/sokmo-local-server-run.service <<EOF
[Unit]
Description=Install the Sokmo agent on the panel's server
After=sokmo-local-server-boot.service network-online.target ssh.socket ssh.service
CollectMode=inactive-or-failed
StartLimitIntervalSec=0

[Service]
Type=notify
NotifyAccess=all
Environment=HOME=/root
ExecStart=$run run
ExecStopPost=$run finish
TimeoutStartSec=10
RuntimeMaxSec=3000
TimeoutStopSec=300
EOF
    write_file /etc/systemd/system/sokmo-local-server-boot.service <<EOF
[Unit]
Description=Finish a local Sokmo setup that a restart cut off
Before=sokmo-web.service

[Service]
Type=oneshot
ExecStart=$run finish
TimeoutStartSec=600
NoNewPrivileges=yes
ProtectSystem=strict
ReadWritePaths=$local_dir

[Install]
WantedBy=multi-user.target
EOF
}

# Lets the panel ask for a newer release (ops/update.sh says how). The scripts come from $staging: the
# panel's user owns the unpacked release, and root must not run a file that this user can change.
install_updater() {
    local run="/bin/bash $updater_dir/current/update.sh" new=$updater_dir/$release
    install -d -m 755 "$updater_dir"
    if [[ ! -d $new ]]; then
        rm -rf "$updater_dir"/*.new
        mkdir "$new.new"
        install -m 755 "$staging"/ops/{install,update,restore}.sh "$new.new/"
        if [[ -f $staging/ops/local-server.sh ]]; then
            install -m 755 "$staging/ops/local-server.sh" "$new.new/"
            mkdir "$new.new/provision"
            install -m 644 "$staging"/ops/provision/{03-sokmo-user.sh,08-agent.sh,sokmo-archive-keyring.asc} "$new.new/provision/"
        fi
        sync -f "$new.new"
        mv -T "$new.new" "$new"
    fi
    # One rename changes all scripts. A running copy keeps the files it has open.
    ln -sfn "$release" "$updater_dir/current.new"
    mv -T -f "$updater_dir/current.new" "$updater_dir/current"
    find "$updater_dir" -mindepth 1 -maxdepth 1 -type d ! -name "$release" -exec rm -rf {} +
    install -d -m 750 -o root -g "$user" "$update_dir"

    install_request sokmo-update Update "$run"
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
    # Older releases have no local setup.
    if [[ -f $new/local-server.sh ]]; then install_local_server; fi
    # An automatic library update must not restart an update that is running.
    if [[ -d /etc/needrestart/conf.d ]]; then
        write_file /etc/needrestart/conf.d/51-sokmo-update.conf <<'EOF'
$nrconf{override_rc}{qr(^sokmo-update)} = 0;
$nrconf{override_rc}{qr(^sokmo-local-server)} = 0;
EOF
    fi
    systemctl daemon-reload
    systemctl enable sokmo-update.socket sokmo-update-boot.service >/dev/null
    systemctl restart sokmo-update.socket
    if [[ -f $new/local-server.sh ]]; then
        systemctl enable sokmo-local-server.socket sokmo-local-server-boot.service >/dev/null
        systemctl restart sokmo-local-server.socket
        bash "$new/local-server.sh" initialize "$web_server"
    elif [[ -f /etc/systemd/system/sokmo-local-server.socket ]]; then
        # This release cannot do it. The scripts of its units are gone.
        systemctl disable --now sokmo-local-server.socket sokmo-local-server-boot.service >/dev/null
        if [[ $(update_dir=$local_dir status_field state) == ready ]]; then
            rm -f "$local_dir/status.json"
            sync "$local_dir"
        fi
    fi
    ok "The panel can install newer releases"
}

# Writes $rescue. It runs the release of now as the panel's user, also while the panel's web server is stopped.
install_rescue() {
    {
        printf '#!/bin/bash\n# Managed by the Sokmo installer. Edits are overwritten on the next install.\n'
        printf 'user=%q app=%q binary=%q\n' "$user" "$app_dir/current" "$binary"
        cat <<'EOF'
set -euo pipefail

usage() {
    cat <<'USAGE'
Usage: sudo sokmo-rescue <email> [--second-factor]

  Prints a link that opens this account again with a new password. It works once, for 15 minutes.
  Without an email it lists the owners of the panel.

  --second-factor   the passkey or authenticator app is lost too: the link removes them
USAGE
}

email=
options=()
for word in "$@"; do
    case $word in
        -h|--help) usage; exit 0 ;;
        --second-factor) options=(--second-factor) ;;
        -*) printf 'sokmo-rescue has no option %q.\n\n' "$word" >&2; usage >&2; exit 2 ;;
        *) [[ -z $email && -n $word ]] || { usage >&2; exit 2; }; email=$word ;;
    esac
done
if [[ -z $email && ${#options[@]} -gt 0 ]]; then usage >&2; exit 2; fi
[[ $EUID == 0 ]] || { echo "Run this command as root: sudo sokmo-rescue" >&2; exit 1; }
if ! cd "$app" 2>/dev/null || [[ ! -x $binary ]]; then
    echo "The panel is not installed completely. Run the installer again." >&2
    exit 1
fi
exec runuser -u "$user" -- "./$binary" sokmo:rescue ${options[@]+"${options[@]}"} ${email:+"$email"}
EOF
    } >"$rescue.tmp"
    chmod 755 "$rescue.tmp"
    mv -fT "$rescue.tmp" "$rescue"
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

# What the web server shows while the panel does not answer. It has no braces, dollar signs, backticks or
# straight single quotes: Caddy or Nginx would read them as their own.
away_page() {
    local muted='color:light-dark(#57606a,#9aa4b2)'
    printf '%s' '<!doctype html><html lang="en"><head><meta charset="utf-8">' \
        '<meta name="viewport" content="width=device-width"><meta name="robots" content="noindex">' \
        '<meta name="color-scheme" content="light dark"><meta http-equiv="refresh" content="5">' \
        '<title>Sokmo is not answering yet</title></head>' \
        '<body style="margin:0;min-height:100vh;display:grid;place-items:center;' \
        'background:light-dark(#f6f8fa,#07090c);font:15px/1.6 system-ui,sans-serif">' \
        '<main style="max-width:26rem;padding:24px"><h1 style="margin:0 0 8px;font-size:20px;line-height:1.3">' \
        'Sokmo is not answering yet</h1><p style="margin:0 0 12px;'"$muted"'">It may be starting again after an ' \
        'update. This page tries again every 5 seconds. Your sites run without the panel.</p>' \
        '<p style="margin:0;'"$muted"'">Still here after two minutes? Run this on its server:<br>' \
        '<code style="font-size:13px">sudo systemctl status sokmo-web</code></p></main></body></html>'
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
	handle_errors 502 503 504 {
		header Content-Type "text/html; charset=utf-8"
		header Cache-Control no-store
		header Strict-Transport-Security "max-age=31536000"
		header Referrer-Policy "strict-origin-when-cross-origin"
		header -Server
		respond \`$(away_page)\` {err.status_code}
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

    # Here too, because a proxy in front can send the certificate authority to HTTPS.
    location ^~ /.well-known/acme-challenge/ {
        js_header_filter sokmo.quiet;
        default_type text/plain;
        root /var/lib/sokmo-certificates/www;
    }
    location / {
        js_header_filter sokmo.quiet;
        proxy_pass http://sokmo-panel;
        # A list here replaces the one in nginx.conf.
        error_page 400 403 404 405 408 411 412 413 414 415 416 421 429 494 495 496 497 500 501 503 505 507
            /.sokmo-error;
        error_page 502 504 /.sokmo-away;
    }
    location = /.sokmo-away {
        internal;
        js_header_filter sokmo.quiet;
        default_type "text/html; charset=utf-8";
        add_header Cache-Control no-store always;
        add_header Strict-Transport-Security \$sokmo_hsts always;
        add_header Referrer-Policy \$sokmo_referrer always;
        return 200 '$(away_page)';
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

    location ^~ /.well-known/acme-challenge/ {
        js_header_filter sokmo.quiet;
        default_type text/plain;
        root /var/lib/sokmo-certificates/www;
    }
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

# Whether $web_unit runs release $1, is the program listening on the port, and answers /up with 200.
# Otherwise `problem` says what is wrong.
is_up() {
    local expected=$1 pid listeners code
    problem="$web_unit is not running"
    systemctl is-active --quiet "$web_unit.service" || return 1
    pid=$(systemctl show --property=MainPID --value "$web_unit.service") || return 1
    [[ $pid =~ ^[1-9][0-9]*$ ]] || return 1

    problem="$web_unit does not run release $expected"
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
# Whether --domain came from a person, and whether one answered the questions.
named=
asked=
# When the work began, and where the installer's own lines begin.
started=0
log_from=0
server_address=
reply=
# What was here before the questions: the saved settings, and whether ports 80 and 443 were free.
settings_were=
was_free=
# The release that was here before the work began.
release_before=

main() {
    read_args "$@"
    # The updater hands over the one from the settings.
    [[ -z $domain || -n $verified ]] || named=1
    [[ -n $domain || -n $verified ]] || find_domain
    check_args
    check_server
    check_postgresql
    # postgres and sokmo cannot read root's home; commands run as them start here.
    cd /
    # A run whose SSH session was lost can still be going.
    install -d -m 700 "$state_dir"
    # The updater already holds the lock. Opening the file again would let go of it for a moment.
    [[ -n $verified ]] || exec 9>"$state_dir/lock"
    flock -n 9 || fail 3 "Another run of the installer is still going. Wait for it to finish, then try again."
    # Its services stay off until the database and the release belong together again.
    [[ ! -f $restore_note || $(saved stage "$restore_note") == filling ]] ||
        fail 3 "A restore of the panel was cut off. Run this first: sudo bash $updater_dir/current/restore.sh finish"
    [[ -z $asked || $settings_were == "$(cat "$settings" 2>/dev/null)" ]] ||
        fail 3 "Another run installed the panel while the questions were open. This run changed nothing. Run the same line again to update the panel."
    if [[ -z $named && -f $domain_note ]] && is_domain "$(<"$domain_note")"; then
        domain=$(<"$domain_note") named=1
        info "The last run changed the domain to $domain and was cut off. This run finishes that."
    fi
    trap 'stopped 129' HUP
    trap 'stopped 130' INT
    trap 'stopped 141' PIPE
    trap 'stopped 143' TERM
    trap on_exit EXIT
    # The provision steps may load the web server's files.
    put_site_back
    choose_web_server
    resolve_version
    if [[ -n $asked ]]; then
        (umask 077 && printf 'domain=%s\nemail=%s\nweb_server=%s\n' "$domain" "$email" "$web_server" >"$answers")
    fi
    started=$SECONDS
    [[ -n $verified ]] || start_progress
    next_part 0
    info "Installing Sokmo $version for https://$domain"

    if [[ -n $verified ]]; then
        staging=$verified
    else
        new_staging
        download_release "$staging"
    fi

    step prepare
    run_provision_steps "$staging"
    next_part 5
    create_user
    install_release "$staging"
    write_env
    step backup
    backup_database
    step migrate
    migrate
    next_part 6
    remember_previous
    step restart
    switch_current "$release"
    install_services
    step health
    wait_until_up "$release" ||
        fail 3 "The panel did not pass its health check within 30 seconds: $problem. Look for the reason with: sudo journalctl -u sokmo-web -n 100"
    forget_previous
    install_site_order
    # First, so that after a power cut the boot unit of this release puts the panel's site back.
    install_updater
    install_rescue
    configure_web_server
    follow_domain
    save_settings
    rm -f "$first_backup" "$domain_note"
    prune_releases

    local token link=
    token=$(cd "$app_dir/releases/$release" && as_sokmo "./$binary" sokmo:setup-token) ||
        fail 3 "Could not check owner setup. Run sokmo:setup-token from the panel release."
    if [[ -n $token ]]; then
        link="https://$domain/login#setup=$token"
        install -m 600 /dev/null "$staging/setup-link"
        printf '%s\n' "$link" >"$staging/setup-link"
        mv -Tf "$staging/setup-link" /root/sokmo-setup-link
        info "Create the owner account within 24 hours using the private link in /root/sokmo-setup-link."
        info "Run the installer again if the link expires."
    fi
    ok "Sokmo $version is installed: https://$domain"
    if [[ $web_server == nginx ]]; then
        info "Point the domain's DNS at this server if it does not yet; the certificate usually comes within a minute after that. If not: journalctl -u sokmo-certificates"
    else
        info "Point the domain's DNS at this server if it does not yet; Caddy gets the certificate on the first visit."
    fi
    info "Logs: journalctl -u sokmo-web -u sokmo-worker -u sokmo-maintenance -u sokmo-background -f"
    [[ -z $updating ]] || write_status succeeded health
    show_ready "$link"
}

# ops/update.sh and ops/restore.sh read this file for their functions.
if [[ ${BASH_SOURCE[0]:-$0} != "$0" ]]; then return 0; fi
# Everything runs from main, in braces, so a download cut off halfway through `curl | bash` runs nothing.
{ main "$@"; }
