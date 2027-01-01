#!/usr/bin/env bash
# Sokmo provision step 8/8: the Sokmo agent. Run as root, once per server (and
# again to repair it). Installs sokmo-agent from apt.sokmo.io, creates the
# sokmo account and its key file, and lets `sokmo-agent configure`
# write the sshd rule and sudoers: the package runs the same command after
# every upgrade, so servers keep the settings their agent version needs.
#
# Input:  SOKMO_MIN_AGENT_VERSION  optional; on the panel, check before writing settings or the key
#         SOKMO_REPLACE_KEY  optional; the fingerprint of the key of an earlier Sokmo that a person agreed to
#                            replace in the panel. Any other key that is not this panel's own ends the step
set -Eeuo pipefail
umask 022
cd /
fail() { printf '[err] %s\n' "$*" >&2; exit 3; }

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

[[ $EUID == 0 ]] || fail "Run as root."
check_ubuntu || exit 2

# The APT key travels with this script; it is trusted only if its fingerprint
# is the one Sokmo publishes, never because a download said so.
apt_fingerprint=8597670E85292A56A2DAFC9F4B466E8DF9B596A7
[[ ${SOKMO_APT_KEY:-} == *"BEGIN PGP PUBLIC KEY BLOCK"* ]] || fail "Missing APT key."
key=${SOKMO_AGENT_KEY:-}
[[ $key =~ ^ssh-ed25519\ [a-zA-Z0-9+/=]+\ [a-zA-Z0-9@.-]+$ ]] || fail "Invalid agent key."
ssh-keygen -l -f /dev/stdin <<<"$key" >/dev/null || fail "Invalid agent key."
command -v visudo >/dev/null || fail "Install sudo first."
exec 9>/run/sokmo-agent.lock
flock 9

user=sokmo
keys=/etc/ssh/sokmo/authorized_keys
authorized=$keys/$user
# BEGIN OLD KEY
[[ ! -L $authorized ]] || fail "Unsafe agent key file."
replace=''
if [[ -e $authorized ]]; then
    [[ -f $authorized && $(stat -c '%u:%a' "$authorized") == 0:644 ]] || fail "Unsafe agent key file."
    old=$(<"$authorized")
    if [[ $old != "restrict $key" ]]; then
        [[ $old =~ ^restrict\ (ssh-ed25519\ [a-zA-Z0-9+/=]+)(\ sokmo@([0-9a-f-]{36}))?$ ]] ||
            fail "Sokmo could not read who manages this server now. Look at $authorized."
        id=${BASH_REMATCH[3]:--}
        print=$(ssh-keygen -lf /dev/stdin -E sha256 <<<"${BASH_REMATCH[1]}" | awk '{print $2}')
        # Step 1 asks as well. This one also counts for a setup that was past it.
        [[ -n $print && $print == "${SOKMO_REPLACE_KEY:-}" ]] ||
            fail "This server was in Sokmo before: $print $id - - -. Its key was not changed."
        replace=1
    fi
fi
# END OLD KEY

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

prepare_apt() {
    local fingerprints
    # The agent comes from apt.sokmo.io, so unattended-upgrades keeps it current.
    printf '%s\n' "$SOKMO_APT_KEY" >"$work/key.asc"
    fingerprints=$(gpg --batch --show-keys --with-colons "$work/key.asc" 2>/dev/null | awk -F: '/^fpr/ {print $10}')
    [[ $fingerprints == "$apt_fingerprint" ]] || fail "The APT key is not Sokmo's (fingerprint $apt_fingerprint)."
    gpg --batch --yes --dearmor -o "$work/keyring.gpg" "$work/key.asc"
    install -o root -g root -m 0644 "$work/keyring.gpg" /usr/share/keyrings/sokmo-archive-keyring.gpg
    # The first install needs the source and pin before sokmo-agent exists; after
    # that `sokmo-agent configure` keeps them current (same contents).
    printf '%s\n' 'deb [signed-by=/usr/share/keyrings/sokmo-archive-keyring.gpg] https://apt.sokmo.io stable main' \
        >/etc/apt/sources.list.d/sokmo.list
    cat >/etc/apt/preferences.d/sokmo <<'PIN'
Package: sokmo-agent
Pin: origin apt.sokmo.io
Pin-Priority: 500

Package: sokmo-agent
Pin: version *
Pin-Priority: -1

Package: *
Pin: origin apt.sokmo.io
Pin-Priority: -1
PIN
    export DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=l
    apt-get update -q -o Dir::Etc::sourcelist=sources.list.d/sokmo.list -o Dir::Etc::sourceparts=- \
        -o APT::Get::List-Cleanup=0 >/dev/null || fail "Cannot read https://apt.sokmo.io."
}

# An older agent would disable the owner's password and restart the panel's PostgreSQL.
# Ask for exactly the version checked, even if another apt update runs in between.
agent_version=
if [[ -n ${SOKMO_MIN_AGENT_VERSION:-} ]]; then
    prepare_apt
    if ! candidate=$(LC_ALL=C apt-cache policy sokmo-agent | awk '$1 == "Candidate:" {print $2}') ||
        [[ ! $candidate =~ ^[0-9] ]] || ! dpkg --compare-versions "$candidate" ge "$SOKMO_MIN_AGENT_VERSION"; then
        fail "This server needs sokmo-agent $SOKMO_MIN_AGENT_VERSION or later. Try again later."
    fi
    agent_version="=$candidate"
fi

state=/var/lib/sokmo
[[ ! -L $state ]] || fail "Unsafe registry directory."
if [[ -e $state ]]; then
    [[ $(stat -c '%u:%a' "$state") == 0:700 ]] || fail "Unexpected registry owner or mode."
fi
install -d -o root -g root -m 0700 "$state"
role=${SOKMO_SERVER_ROLE:-app_database}
case "$role" in
    app_database|app|database) ;;
    *) fail "Unknown server role." ;;
esac
web_server=${SOKMO_WEB_SERVER:-caddy}
case "$web_server" in
    caddy|nginx) ;;
    *) fail "Unknown web server." ;;
esac
# The package invokes configure in postinst, including on unattended upgrades.
saved="\"$role\""
if [[ -e $state/role.json ]]; then
    saved=$(<"$state/role.json")
elif [[ -e $authorized ]]; then
    # An agent without the file takes the server for both.
    saved='"app_database"'
fi
if [[ $saved != "\"$role\"" ]]; then
    # The words of the panel for the same refusal in its first step (src/actions/sokmo_before.rs).
    case "$saved" in
        '"app_database"') kind="an app and database server" ;;
        '"app"') kind="an app server" ;;
        '"database"') kind="a database server" ;;
        *) fail "Sokmo could not read what this server was set up as. Look at $state/role.json" ;;
    esac
    fail "This server was in Sokmo before, as $kind. Add it to Sokmo again with the same choices."
fi
# Without the file it is Caddy, as on every server from before there was a choice.
current=caddy
if [[ -e $state/web_server.json ]]; then current=$(tr -d '"' <"$state/web_server.json"); fi
if [[ $current != "$web_server" ]] && compgen -G "$state/sites/*.json" >/dev/null; then
    case "$current" in caddy) current=Caddy ;; nginx) current=Nginx ;; esac
    fail "This server has sites on $current. Add it to Sokmo again with $current."
fi
if [[ $web_server == caddy ]]; then
    rm -f "$state/web_server.json"
else
    printf '"%s"\n' "$web_server" >"$state/.web_server"
    mv -fT "$state/.web_server" "$state/web_server.json"
fi
printf '"%s"\n' "$role" >"$state/.role"
mv -fT "$state/.role" "$state/role.json"
printf '%s\n' "${SOKMO_IMPORTS:-}" >"$state/.imports"
chmod 0600 "$state/.imports"
mv -fT "$state/.imports" "$state/imports"
getent group sokmo-sites >/dev/null || groupadd --system sokmo-sites
IFS=: read -r _ _ gid members < <(getent group sokmo-sites)
[[ $gid != 0 ]] || fail "Unsafe sokmo-sites group."
passwd=$(getent passwd)
if awk -F: -v g="$gid" '$4 == g {found=1} END {exit !found}' <<<"$passwd"; then
    fail "sokmo-sites must only be a supplementary group."
fi
IFS=, read -ra users <<<"$members"
for member in "${users[@]}"; do
    [[ $member =~ ^[a-z][a-z0-9_-]{2,31}$ ]] || fail "Unexpected sokmo-sites member."
    uid=$(id -u "$member")
    groups=$(id -nG "$member")
    [[ $uid != 0 && ( $groups == "$member sokmo-sites" || $groups == "sokmo-sites $member" ) ]] ||
        fail "Privileged sokmo-sites member."
    python3 -I - "$member" "$uid" <<'PYTHON' || fail "Unregistered or privileged sokmo-sites member."
import json, pathlib, sys
for file in pathlib.Path("/var/lib/sokmo/sites").glob("*.json"):
    row = json.loads(file.read_text())
    if row.get("user", "site_" + file.stem) == sys.argv[1] and row["uid"] == int(sys.argv[2]):
        break
else:
    sys.exit(1)
PYTHON
done

# Step 3 created the account and recorded its uid; nothing else is adopted.
home=/home/sokmo
id "$user" >/dev/null 2>&1 || fail "There is no $user user. Run provisioning step 3 first."
[[ -f $state/agent-uid && $(<"$state/agent-uid") == "$(id -u "$user")" && $(id -u "$user") != 0 &&
    $(id -nG "$user") == "$user" && $(getent passwd "$user" | cut -d: -f6-7) == "$home:/bin/bash" &&
    ! -L $home && -d $home && $(stat -c %u "$home") == "$(id -u "$user")" ]] || fail "Unmanaged or privileged agent account."
chmod 0750 "$home"

install -d -o root -g root -m 0755 /etc/ssh/sokmo /etc/ssh/sokmo/authorized_keys
# BEGIN NEW KEY
if [[ ! -e $authorized || -n $replace ]]; then
    # What an earlier setup said about its own first key.
    if [[ -n $replace ]]; then rm -f "$state/retiring"; fi
    printf 'restrict %s\n' "$key" >"$work/key"
    install -o root -g root -m 0644 "$work/key" "$keys/.agent.new"
    # Without this a power cut after the rename can leave an empty file, and nobody could sign in.
    sync "$keys/.agent.new" || fail "Could not save the new key on the disk. The key of this server was not changed."
    # One rename: the old key works until here, and the new one from here on.
    mv -fT "$keys/.agent.new" "$authorized"
fi
# Also when an earlier try ended before it.
sync "$keys" || fail "Could not save the folder of the new key on the disk. Try again."
# END NEW KEY
[[ -n ${SOKMO_MIN_AGENT_VERSION:-} ]] || prepare_apt
if [[ ${SOKMO_IMPORTS:-} ]]; then
    # An older agent refuses the files of sites that a panel set up as root.
    version=$(LC_ALL=C apt-cache policy sokmo-agent | awk '$1 == "Candidate:" {print $2}')
    dpkg --compare-versions "$version" ge 0.17.0 ||
        fail "This server has sites, so it needs sokmo-agent 0.17.0 or later. Its sites did not change. Try again later."
fi
apt-get install -y -q nftables "sokmo-agent${agent_version:-}" >/dev/null || fail "Cannot install nftables and sokmo-agent."
if [[ $role != app_database ]]; then
    version=$(dpkg-query -W -f='${Version}' sokmo-agent)
    dpkg --compare-versions "$version" ge 0.7.5 || fail "This role needs sokmo-agent 0.7.5 or later."
fi
if [[ $web_server != caddy ]]; then
    version=$(dpkg-query -W -f='${Version}' sokmo-agent)
    dpkg --compare-versions "$version" ge 0.15.0 || fail "Another web server than Caddy needs sokmo-agent 0.15.0 or later."
fi
helper=/usr/sbin/sokmo-agent
[[ -x $helper && $(stat -c '%u:%a' "$helper") == 0:755 ]] || fail "Unexpected $helper."

# The agent writes the sshd rule (put back if sshd rejects it) and sudoers
# (checked with visudo). It runs
# from the package's postinst too; running it here also covers a server whose
# package was already current, where apt runs no postinst.
"$helper" configure </dev/null || fail "sokmo-agent could not apply the required security settings."
printf '[ok] Agent installed. SSH uses keys only. Check Server maintenance for tuning warnings.\n'
