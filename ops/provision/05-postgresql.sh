#!/usr/bin/env bash
# Sokmo provision step 5/8: PostgreSQL.
# Adds the PostgreSQL project's apt repository (PGDG), installs the major version
# in SOKMO_POSTGRES_VERSION (15 to 19; 18 when unset) and makes sure its
# cluster runs on port 5432, listening on localhost and optionally a private address. Lets unattended-upgrades
# install PGDG's minor releases, which carry security fixes; a major upgrade is
# never automatic. Safe to rerun.
#
# Run as root: ssh root@<ip> 'bash -s' < 05-postgresql.sh
# Exit codes: 0 ok · 1 unexpected failure · 2 server not supported · 3 check failed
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
on_error() { printf '[err] 05-postgresql: line %s: "%s" exited with %s\n' "$1" "$2" "$3" >&2; }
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

pg_version=${SOKMO_POSTGRES_VERSION:-18}
key_url=https://www.postgresql.org/media/keys/ACCC4CF8.asc
key_file=/usr/share/postgresql-common/pgdg/apt.postgresql.org.asc
# Fingerprint published on https://www.postgresql.org/download/linux/ubuntu/
key_fingerprint=B97B0AFCAA1A47F044F244A07FCC7D46ACCC4CF8

[[ $pg_version =~ ^1[5-9]$ ]] || fail 3 "SOKMO_POSTGRES_VERSION must be 15, 16, 17, 18 or 19, got '$pg_version'."
[[ $EUID -eq 0 ]] || fail 2 "This step must run as root."
check_ubuntu || exit 2
[[ ${VERSION_CODENAME:-} =~ ^[a-z]+$ ]] || fail 2 "Missing or invalid VERSION_CODENAME in /etc/os-release."
# psql runs as postgres, which cannot enter root's home directory.
cd /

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
new_source=
trap 'rm -rf "$work" ${new_source:+"$new_source"}' EXIT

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

# ops/install.sh has the same function and asks it before the first question (ops/sync-ubuntu-check.sh).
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
in_the_way=$(postgresql_in_the_way)
[[ -z $in_the_way ]] || fail 2 "$in_the_way"

# BEGIN PORT
# Sites get DATABASE_URL on 127.0.0.1:5432.
port_of_main() { pg_lsclusters --no-header | awk -v v="$pg_version" '$1 == v && $2 == "main" { print $3 }'; }
if command -v pg_lsclusters >/dev/null; then
    port=$(port_of_main)
    [[ -z $port || $port == 5432 ]] ||
        fail 2 "PostgreSQL $pg_version/main is set to port $port, and Sokmo needs it on 5432. Set port = 5432 in /etc/postgresql/$pg_version/main/postgresql.conf, restart PostgreSQL and run this step again."
fi
# END PORT

installed=$(dpkg-query -W -f='${Status}' "postgresql-$pg_version" 2>/dev/null || true)
if [[ $installed != 'install ok installed' ]]; then
    # The package makes its cluster in the language of the server. With LANG=C its databases are not in UTF-8, and with
    # a language that is not installed there is no cluster at all. So this script makes it, further down.
    # Before the repair: that configures a PostgreSQL which an earlier run only unpacked. Step 2 has the same.
    install -d -m 755 /etc/postgresql-common/createcluster.d
    printf '# Managed by Sokmo.\ncreate_main_cluster = false\n' >/etc/postgresql-common/createcluster.d/50-sokmo.conf
    chmod 644 /etc/postgresql-common/createcluster.d/50-sokmo.conf
    recover_dpkg
    apt_get -y install curl ca-certificates gpg

    info "Adding the PostgreSQL apt repository"
    install -d -m 700 "$work/gnupg"
    curl -fsSL --retry 3 -o "$work/pgdg.asc" "$key_url"
    check_key "$work/pgdg.asc" "$key_fingerprint" PostgreSQL
    install -d -m 755 /usr/share/postgresql-common/pgdg
    install -m 644 "$work/pgdg.asc" "$key_file"

    # The legacy one-line format of the same repository would make apt warn about duplicates.
    if [[ -f /etc/apt/sources.list.d/pgdg.list ]] && grep -q apt.postgresql.org /etc/apt/sources.list.d/pgdg.list; then
        rm -f /etc/apt/sources.list.d/pgdg.list
    fi
    # On the disk as a whole before the first package: the check above knows a run that was cut off by it.
    # Its own name: two runs at once must not write into one file. apt does not read this folder.
    new_source=$(mktemp /etc/apt/pgdg.sources.sokmo-XXXXXX)
    cat >"$new_source" <<EOF
# Managed by Sokmo.
Types: deb
URIs: https://apt.postgresql.org/pub/repos/apt
Suites: ${VERSION_CODENAME}-pgdg
Architectures: $(dpkg --print-architecture)
Components: main
Signed-By: $key_file
EOF
    chmod 644 "$new_source"
    sync "$new_source"
    mv -fT "$new_source" /etc/apt/sources.list.d/pgdg.sources
    sync /etc/apt/sources.list.d

    apt_update
    info "Installing PostgreSQL $pg_version"
    apt_get -y install "postgresql-$pg_version"
else
    info "PostgreSQL $pg_version is installed"
fi

# Minor releases (such as $pg_version.1 to $pg_version.2) keep the data format and carry
# security fixes, so unattended-upgrades installs them from PGDG like Ubuntu's own
# security updates; the cluster restarts for a moment. A new major version is a
# different package, so it is never installed by this.
cat >/etc/apt/apt.conf.d/53-sokmo-postgresql-upgrades <<'EOF'
// Managed by Sokmo. Edits are overwritten on the next provision.
// PostgreSQL minor releases from the PostgreSQL project's repository (PGDG).
Unattended-Upgrade::Origins-Pattern {
    "origin=apt.postgresql.org,codename=${distro_codename}-pgdg";
};
EOF
chmod 644 /etc/apt/apt.conf.d/53-sokmo-postgresql-upgrades

# BEGIN CLUSTER
made_now=
if ! pg_lsclusters --no-header | awk -v v="$pg_version" '$1 == v && $2 == "main" { found = 1 } END { exit !found }'; then
    info "Creating cluster $pg_version/main"
    # pg_createcluster itself stops when the language of the server is not installed. Every Ubuntu has C.UTF-8.
    LC_ALL=C.UTF-8 pg_createcluster --locale C.UTF-8 --encoding UTF8 "$pg_version" main
    made_now=1
fi
# END CLUSTER

# The package leaves a cluster down after a crash. The agent writes the same file on servers from before.
rule=/etc/systemd/system/postgresql@.service.d/50-sokmo-restart.conf
rule_wanted=$(
    cat <<'EOF'
# Managed by Sokmo. It starts again by itself after a crash, never after a stop by a person.
[Unit]
StartLimitIntervalSec=10min
StartLimitBurst=5

[Service]
Restart=on-failure
RestartSec=2
RestartSteps=4
RestartMaxDelaySec=30
# The package's unit ignores how PostgreSQL itself ended, so this line says it: only 0 is a stop in order.
# After one the count begins again.
ExecStopPost=+/bin/sh -c 'case "$$SERVICE_RESULT $$EXIT_CODE $$EXIT_STATUS" in "success exited 0") systemctl reset-failed %n || true;; "success  ") ;; success*) exit 1;; esac'
# pg_ctlcluster ends with 2 after a crash, and also after a stop by the user postgres.
SuccessExitStatus=2
# When the memory is full, PostgreSQL repairs the loss of one connection itself. A stop by systemd in the
# middle of that never ends (PostgreSQL 18, seen on both versions of Ubuntu).
OOMPolicy=continue
EOF
)
if [[ ! -f $rule || $(<"$rule") != "$rule_wanted" ]]; then
    install -d -m 755 "${rule%/*}"
    printf '%s\n' "$rule_wanted" >"$rule"
    chmod 644 "$rule"
    info "Wrote $rule"
fi
# Always: a run that was cut off can have written it without this.
systemctl daemon-reload

# systemd counts a start by this script as one more try. Exit 1: it does not know the cluster yet.
clear_tries() { systemctl reset-failed "postgresql@$pg_version-main.service" 2>/dev/null || true; }
clear_tries
systemctl enable --now postgresql.service >/dev/null
cluster=$(pg_lsclusters --no-header | awk -v v="$pg_version" '$1 == v && $2 == "main"')
read -r _ _ _ status _ <<<"$cluster"
if [[ $status != online* ]]; then
    pg_ctlcluster "$pg_version" main start
fi

# A new cluster gets the next port when another one has 5432.
port=$(port_of_main)
[[ $port == 5432 ]] ||
    fail 3 "PostgreSQL $pg_version/main has port ${port:-unknown}, and Sokmo needs it on 5432. See which clusters are here with: pg_lsclusters"

server_version=$(runuser -u postgres -- psql -p 5432 -XAtc 'SHOW server_version' 2>/dev/null || true)
[[ $server_version == "$pg_version".* ]] ||
    fail 3 "PostgreSQL on port 5432 is not answering as version $pg_version (got '${server_version:-no answer}')."
# BEGIN ENCODING
encoding=$(runuser -u postgres -- psql -p 5432 -XAtc \
    "SELECT pg_encoding_to_char(encoding) FROM pg_database WHERE datname = 'template0'")
if [[ $encoding != UTF8 ]]; then
    [[ -z $made_now ]] || fail 3 "The new PostgreSQL $pg_version/main is in '$encoding', not in UTF-8."
    warn "PostgreSQL $pg_version/main was made in $encoding, not in UTF-8. The databases that are there stay as they are. From sokmo-agent 0.17.0 on, new ones for sites are in UTF-8."
fi
# END ENCODING
listen=$(runuser -u postgres -- psql -p 5432 -XAtc 'SHOW listen_addresses')
state=/var/lib/sokmo
role=${SOKMO_SERVER_ROLE:-app_database}
desired=localhost
private_ip=${SOKMO_PRIVATE_IPV4:-}
if [[ $role == database && -n $private_ip ]]; then
    [[ $private_ip =~ ^(10\.|172\.(1[6-9]|2[0-9]|3[01])\.|192\.168\.)[0-9.]+$ ]] ||
        fail 3 "Expected a private IPv4 address."
    ip -o -4 address show up scope global | awk '{split($4,a,"/");print a[1]}' | grep -Fx "$private_ip" >/dev/null ||
        fail 3 "The reported private IPv4 address is not assigned to this server."
    desired+=",$private_ip"
fi
# Only the agent writes this file. An earlier Sokmo can have opened addresses of this server for sites on other
# servers. They still use them, so they stay.
earlier=
if [[ -n ${listen// /} && -e $state/configured ]]; then
    own=$(ip -o address show up scope global | awk '{split($4,a,"/");print a[1]}')
    foreign=
    IFS=, read -ra entries <<<"${listen// /}"
    for one in "${entries[@]}"; do
        case $one in
            localhost | 127.0.0.1 | ::1) ;;
            *) grep -Fxq -- "$one" <<<"$own" || foreign=1 ;;
        esac
    done
    if [[ -z $foreign && $listen != "$desired" ]]; then
        earlier=$listen
        desired=$listen
        if [[ $role == database && -n $private_ip && ",${listen// /}," != *",$private_ip,"* ]]; then
            desired+=",$private_ip"
        fi
    fi
fi
case $listen in
    "$desired" | "${earlier:-$desired}") ;;
    localhost | 127.0.0.1 | ::1 | "localhost,127.0.0.1" | "127.0.0.1,::1" | "localhost,::1") ;;
    *) fail 3 "PostgreSQL listens on '$listen'. Sites reach it on 127.0.0.1, so set listen_addresses = 'localhost' in /etc/postgresql/$pg_version/main/postgresql.conf and run this step again." ;;
esac

# Passwords are stored as SCRAM, and every rule in pg_hba.conf either uses the
# local socket with peer, or loopback with SCRAM. A trust, md5 or password rule,
# or one for another address, would let more in than Sokmo expects.
encryption=$(runuser -u postgres -- psql -p 5432 -XAtc 'SHOW password_encryption')
[[ $encryption == scram-sha-256 ]] ||
    fail 3 "password_encryption is '$encryption', not scram-sha-256. Set it back in postgresql.conf and run this step again."
rules=$(runuser -u postgres -- psql -p 5432 -XAt -F ' ' -c \
    "SELECT line_number, type, coalesce(address, '-'), coalesce(netmask, '-'), coalesce(auth_method, '-'), coalesce(replace(array_to_string(database, ','), ' ', '?'), '-'), coalesce(error, '') FROM pg_hba_file_rules ORDER BY line_number")
# The database and the address of every opening that the earlier agent still keeps, as "shop 10.1.2.9".
opened=
if [[ -e $state/configured && -e $state/databases.json ]]; then
    opened=$(python3 -I -c '
import json, sys
for grant in json.load(open(sys.argv[1])):
    site = grant["site"]
    if grant["access"] == "Active" and site.get("kind", "postgresql") == "postgresql":
        print(site["name"], grant["source"])
        # People read a restored copy through one pattern (remote_db.rs).
        print("/^" + site["name"] + "(_before_|_restored_)[0-9]{8}_[0-9]{6}$", grant["source"])
' "$state/databases.json") || fail 3 "Cannot read $state/databases.json, which says who may reach the databases of this server."
fi
loose=
while read -r line type address mask method database error; do
    [[ -n $line ]] || continue
    if [[ -n $error ]]; then
        loose+=" line $line has an error ($error);"
    elif [[ $type == local ]]; then
        [[ $method == peer || $method == scram-sha-256 || $method == reject ]] || loose+=" line $line uses $method;"
    elif [[ $method == reject ]]; then
        :
    elif [[ $method == scram-sha-256 && $mask =~ ^(255\.255\.255\.255|ffff(:ffff){7})$ ]] &&
        grep -Fxq -- "$database $address" <<<"$opened"; then
        : # The agent opened it for a site on this one other server.
    elif [[ $address != 127.0.0.1 && $address != ::1 ]]; then
        loose+=" line $line allows $address;"
    elif [[ $method != scram-sha-256 ]]; then
        loose+=" line $line uses $method;"
    fi
done <<<"$rules"
[[ -z $loose ]] ||
    fail 3 "/etc/postgresql/$pg_version/main/pg_hba.conf lets more in than Sokmo expects:$loose use peer for the local socket and scram-sha-256 for 127.0.0.1 and ::1 only."
# Bootstrap the administrative mapping before enabling mapped peer login.
# On a rerun the agent's existing site entries must survive.
runuser -u postgres -- bash -se -- "$pg_version" <<'PEER'
set -eu
cd "/etc/postgresql/$1/main"
for file in pg_hba.conf pg_ident.conf; do
    [[ -f $file && ! -L $file ]]
done
tmp=$(mktemp -d .peer.XXXXXXXX)
trap 'rm -rf "$tmp"' EXIT
cp pg_ident.conf "$tmp/ident"
if ! grep -Eq '^[[:space:]]*sokmo[[:space:]]+postgres[[:space:]]+postgres[[:space:]]*(#.*)?$' "$tmp/ident"; then
    printf '\nsokmo postgres postgres\n' >>"$tmp/ident"
fi
sed -E 's/^([[:space:]]*local[[:space:]]+[^[:space:]]+[[:space:]]+[^[:space:]]+[[:space:]]+peer)([[:space:]]*(#.*)?)$/\1 map=sokmo\2/' pg_hba.conf >"$tmp/hba"
changed=false
restore() {
    for file in pg_hba.conf pg_ident.conf; do
        if [[ -f $tmp/$file ]]; then mv -fT "$tmp/$file" "$file"; fi
    done
}
trap 'restore; rm -rf "$tmp"' EXIT
install_rule() {
    if ! cmp -s "$1" "$2"; then
        cp -p "$2" "$tmp/$2"
        chmod 600 "$1"
        mv -fT "$1" "$2"
        changed=true
    fi
}
install_rule "$tmp/ident" pg_ident.conf
install_rule "$tmp/hba" pg_hba.conf
valid=$(psql -p 5432 -XAtc "
    SELECT NOT EXISTS (SELECT FROM pg_hba_file_rules WHERE error IS NOT NULL OR
        (type = 'local' AND auth_method = 'peer' AND options IS DISTINCT FROM ARRAY['map=sokmo']))
    AND NOT EXISTS (SELECT FROM pg_ident_file_mappings WHERE error IS NOT NULL)
    AND EXISTS (SELECT FROM pg_ident_file_mappings WHERE map_name = 'sokmo' AND sys_name = 'postgres' AND pg_username = 'postgres')")
[[ $valid == t ]] || { echo "Invalid Sokmo peer authentication configuration" >&2; exit 3; }
if $changed; then pg_ctlcluster "$1" main reload; fi
trap 'rm -rf "$tmp"' EXIT
PEER
info "PostgreSQL accepts mapped local peer login and loopback SCRAM passwords only"

# Keep authentication local. Only change the bind addresses after checking pg_hba.
if [[ $role == database && $listen != "$desired" ]]; then
    runuser -u postgres -- psql -p 5432 -X -v ON_ERROR_STOP=1 -v addresses="$desired" <<'SQL'
ALTER SYSTEM SET listen_addresses = :'addresses';
SQL
    clear_tries
    pg_ctlcluster "$pg_version" main restart
    listen=$(runuser -u postgres -- psql -p 5432 -XAtc 'SHOW listen_addresses')
    [[ $listen == "$desired" ]] || fail 3 "PostgreSQL did not apply the requested listen addresses."
fi
if [[ $role == database && -n $private_ip ]]; then
    pg_isready -q -h "$private_ip" -p 5432 || fail 3 "PostgreSQL did not bind to $private_ip."
fi
info "PostgreSQL $server_version listening on $listen:5432"
ok "PostgreSQL $pg_version ready"
