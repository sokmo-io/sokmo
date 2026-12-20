#!/usr/bin/env bash
# Sokmo provision step 3/7: the sokmo user.
# Creates the `sokmo` user and authorizes the panel's SSH public key for it.
# Sites do not run as this user: each gets its own `site_<id>` user when it is
# set up. Safe to rerun: the key is added once.
#
# Input:  SOKMO_PUBLIC_KEY  the panel's public key, one authorized_keys line
# Run as root: ssh root@<ip> "SOKMO_PUBLIC_KEY='ssh-ed25519 AAAA... sokmo' bash -s" < 03-sokmo-user.sh
# Exit codes: 0 ok · 1 unexpected failure · 2 bad input or server not supported · 3 check failed
set -Eeuo pipefail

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

os_field() {
    # shellcheck source=/dev/null
    (. /etc/os-release && printf '%s' "${!1:-}")
}

user=sokmo
home=/home/$user

[[ $EUID -eq 0 ]] || fail 2 "This step must run as root."
[[ $(os_field ID) == ubuntu && $(os_field VERSION_ID) == 24.04 ]] || fail 2 "Sokmo supports Ubuntu 24.04 only."

key=${SOKMO_PUBLIC_KEY:-}
key=${key%$'\r'}
[[ -n $key ]] || fail 2 "SOKMO_PUBLIC_KEY is empty. Pass the panel's public key."
[[ $key != *[$'\n\r']* ]] || fail 2 "SOKMO_PUBLIC_KEY must be a single line."
read -r key_type key_blob _ <<<"$key"
case $key_type in
    ssh-ed25519 | ecdsa-sha2-nistp256 | ecdsa-sha2-nistp384 | ecdsa-sha2-nistp521 | ssh-rsa | \
        sk-ssh-ed25519@openssh.com | sk-ecdsa-sha2-nistp256@openssh.com) ;;
    *) fail 2 "SOKMO_PUBLIC_KEY does not start with a known key type (got \"$key_type\")." ;;
esac
ssh-keygen -l -f /dev/stdin <<<"$key" >/dev/null 2>&1 || fail 2 "SOKMO_PUBLIC_KEY is not a valid public key."

if id "$user" >/dev/null 2>&1; then
    info "User $user exists"
else
    info "Creating user $user"
    useradd --create-home --home-dir "$home" --shell /bin/bash --user-group "$user"
fi

# `*` means "no password can match" without locking the account. A locked
# account (`!`) can be refused by sshd even with a valid key.
usermod --password '*' "$user"

# No systemd-journal membership: it would let every app running as this user
# read every service's logs, other sites' and the panel's included. The panel
# reads a site's logs over its own connection. Servers set up before this
# change leave the group here.
if [[ " $(id -nG "$user") " == *" systemd-journal "* ]]; then
    gpasswd --delete "$user" systemd-journal >/dev/null
    info "Removed $user from systemd-journal"
fi

# Apps run as sokmo and could plant a symlink here; root must not follow one
# (chmod and chown would change the file it points to).
for path in "$home" "$home/.ssh" "$home/.ssh/authorized_keys"; do
    [[ ! -L $path ]] || fail 3 "$path is a symlink. Remove it and run this step again."
done
install -d -m 750 -o "$user" -g "$user" "$home"
install -d -m 700 -o "$user" -g "$user" "$home/.ssh"
auth_keys=$home/.ssh/authorized_keys
[[ -f $auth_keys ]] || install -m 600 -o "$user" -g "$user" /dev/null "$auth_keys"

# Compare on type and key material only, so a changed comment does not add a duplicate.
if awk -v t="$key_type" -v b="$key_blob" '$1 == t && $2 == b { found = 1 } END { exit !found }' "$auth_keys"; then
    info "Panel key already authorized"
else
    # A file that does not end in a newline would glue the key onto its last line.
    if [[ -s $auth_keys && $(tail -c 1 "$auth_keys" | wc -l) -eq 0 ]]; then
        printf '\n' >>"$auth_keys"
    fi
    printf '%s\n' "$key" >>"$auth_keys"
    info "Panel key added"
fi
chown -h "$user:$user" "$auth_keys"
chmod 600 "$auth_keys"

ssh-keygen -l -f "$auth_keys" >/dev/null 2>&1 || fail 3 "$auth_keys holds no valid key."
fingerprint=$(ssh-keygen -l -f /dev/stdin <<<"$key" | awk '{ print $2 }')
ok "User $user ready, key login only ($fingerprint)"
