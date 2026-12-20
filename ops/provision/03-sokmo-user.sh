#!/usr/bin/env bash
# Sokmo provision step 3/8: the sokmo user.
# Creates `sokmo`, the account the panel logs in as once the server runs through
# the Sokmo agent (step 8). It has no password and no key of its own here: step 8
# authorizes the panel's agent key in a root-owned file, and its only root power
# is the sokmo-agent program. Sites run as managed site users. Safe to rerun.
#
# Run as root: ssh root@<ip> 'bash -s' < 03-sokmo-user.sh
# Exit codes: 0 ok · 1 unexpected failure · 2 bad input or server not supported · 3 check failed
set -Eeuo pipefail
umask 022

info() { printf '[info] %s\n' "$*"; }
ok() { printf '[ok] %s\n' "$*"; }
fail() {
    local code=$1
    shift
    printf '[err] %s\n' "$*" >&2
    exit "$code"
}
on_error() { printf '[err] 03-sokmo-user: line %s: "%s" exited with %s\n' "$1" "$2" "$3" >&2; }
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

user=sokmo
home=/home/$user
state=/var/lib/sokmo

[[ $EUID -eq 0 ]] || fail 2 "This step must run as root."
check_ubuntu || exit 2

[[ ! -L $state ]] || fail 3 "$state is a symlink. Remove it and run this step again."
install -d -o root -g root -m 0700 "$state"

if id "$user" >/dev/null 2>&1; then
    info "User $user exists"
else
    [[ ! -e $home && ! -L $home ]] || fail 3 "$home exists but there is no $user user. Remove it and run this step again."
    info "Creating user $user"
    useradd --create-home --home-dir "$home" --shell /bin/bash --user-group "$user"
fi
uid=$(id -u "$user")
[[ $uid != 0 ]] || fail 3 "$user has uid 0."
[[ $(getent passwd "$user" | cut -d: -f6) == "$home" ]] || fail 3 "$user's home is not $home."

# `*` means "no password can match" without locking the account. A locked
# account (`!`) can be refused by sshd even with a valid key.
usermod --password '*' --shell /bin/bash "$user"

# Only its own group: no systemd-journal (every service's logs), no sudo or adm.
# Servers set up before leave systemd-journal here.
if [[ " $(id -nG "$user") " == *" systemd-journal "* ]]; then
    gpasswd --delete "$user" systemd-journal >/dev/null
    info "Removed $user from systemd-journal"
fi
[[ $(id -nG "$user") == "$user" ]] || fail 3 "$user is in other groups ($(id -nG "$user")). Remove them and run this step again."

# Root must not follow a link planted here (chmod would change its target).
[[ ! -L $home ]] || fail 3 "$home is a symlink. Remove it and run this step again."
install -d -m 750 -o "$user" -g "$user" "$home"
# Earlier versions put the panel's key here; sshd reads this user's keys from a
# root-owned file now (step 8), so a key left here would only mislead.
if [[ -f $home/.ssh/authorized_keys && ! -L $home/.ssh/authorized_keys ]]; then
    rm -f "$home/.ssh/authorized_keys"
    info "Removed $home/.ssh/authorized_keys"
fi

# Step 8 adopts only the account recorded here.
printf '%s\n' "$uid" >"$state/.agent-uid"
chmod 0600 "$state/.agent-uid"
mv -fT "$state/.agent-uid" "$state/agent-uid"
ok "User $user ready (uid $uid), no password and no key yet"
