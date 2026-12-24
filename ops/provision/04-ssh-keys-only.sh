#!/usr/bin/env bash
# Sokmo provision step 4/8: SSH keys only.
# Turns off SSH password login, for root and everyone else. Key login stays on,
# subject to the administrator's root login policy. Safe to rerun.
#
# It never locks you out: it stops before changing anything unless the account
# running it (root, or the user who ran sudo) has an authorized key, validates
# the new config with `sshd -t` and `sshd -T`, and puts the old config back if
# any check fails. Open sessions are not dropped.
#
# Run as root: ssh root@<ip> 'bash -s' < 04-ssh-keys-only.sh
# Exit codes: 0 ok · 1 unexpected failure · 2 precondition not met (nothing changed)
#             3 new config rejected (old config restored)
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
on_error() { printf '[err] 04-ssh-keys-only: line %s: "%s" exited with %s\n' "$1" "$2" "$3" >&2; }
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

# sshd uses the first value it reads for each option, and sshd_config includes
# sshd_config.d/*.conf in name order before its own lines. 00- sorts before
# cloud-init's 50-cloud-init.conf, which may turn password login on.
conf=/etc/ssh/sshd_config.d/00-sokmo.conf
sshd=/usr/sbin/sshd

[[ $EUID -eq 0 ]] || fail 2 "This step must run as root."
check_ubuntu || exit 2
[[ -x $sshd ]] || fail 2 "$sshd not found: is openssh-server installed?"
grep -Eq '^[[:space:]]*Include[[:space:]]+/etc/ssh/sshd_config\.d/\*\.conf' /etc/ssh/sshd_config ||
    fail 2 "/etc/ssh/sshd_config does not include sshd_config.d/*.conf; refusing to guess where to write."

# sshd -t needs its privilege separation directory, which socket-activated
# ssh on Ubuntu only creates once the service has started.
install -d -m 755 /run/sshd

# The account that runs this step logs in again later (the panel, or the person
# at the keyboard), so it must have a key. Under sudo, that is SUDO_USER.
login_user=${SUDO_USER:-root}
client_addr=127.0.0.1
if [[ -n ${SSH_CONNECTION:-} ]]; then read -r client_addr _ <<<"$SSH_CONNECTION"; fi
# The effective config for that account, with its Match blocks applied.
effective_config() { "$sshd" -T -C "user=$login_user,host=$client_addr,addr=$client_addr" 2>/dev/null; }

before=$(effective_config) || fail 2 "sshd -T cannot read the current config. Fix sshd_config first; nothing changed."

# AuthorizedKeysFile may name several files, with %h, %u and %% tokens; relative paths start at home.
has_key() {
    local user=$1 home patterns pattern file
    home=$(getent passwd "$user" | cut -d: -f6)
    [[ -n $home ]] || return 1
    patterns=$(awk '$1 == "authorizedkeysfile" { $1 = ""; print }' <<<"$before")
    for pattern in ${patterns:-.ssh/authorized_keys}; do
        file=${pattern//%%/$'\x01'}
        file=${file//%h/$home}
        file=${file//%u/$user}
        file=${file//$'\x01'/%}
        [[ $file == /* ]] || file=$home/$file
        if [[ -s $file ]] && ssh-keygen -l -f "$file" >/dev/null 2>&1; then return 0; fi
    done
    return 1
}
keyed=()
for candidate in root sokmo "$login_user"; do
    if [[ " ${keyed[*]} " != *" $candidate "* ]] && has_key "$candidate"; then keyed+=("$candidate"); fi
done
if ! has_key "$login_user"; then
    if [[ $(awk '$1 == "authorizedkeyscommand" { print $2 }' <<<"$before") != none ]]; then
        warn "$login_user has no key in a file, but an AuthorizedKeysCommand may supply one. Continuing."
    else
        fail 2 "$login_user, the account running this step, has no authorized SSH key. Turning off passwords now could lock it out. Add a key to it first. Nothing changed."
    fi
fi
info "Key login available for: ${keyed[*]:-(AuthorizedKeysCommand only)}"

desired='# Managed by Sokmo: key login only. Edits are overwritten on the next provision.
PubkeyAuthentication yes
PasswordAuthentication no
KbdInteractiveAuthentication no
PermitEmptyPasswords no
LoginGraceTime 30
MaxStartups 30:30:100
PerSourceMaxStartups 10
X11Forwarding no
AllowAgentForwarding no
ClientAliveInterval 300
ClientAliveCountMax 2'
# sshd keeps the first value it reads and this file sorts first, so it decides
# root login. Some cloud images ship PermitRootLogin yes: keys only is the floor,
# and a stricter PermitRootLogin no anywhere else is kept. sokmo-agent does the same.
root_login=prohibit-password
if grep -rlsiE --exclude=00-sokmo.conf '^[[:space:]]*PermitRootLogin[[:space:]]+no([[:space:]]|$)' \
    /etc/ssh/sshd_config /etc/ssh/sshd_config.d >/dev/null; then
    root_login=no
fi
desired+=$'\n'"PermitRootLogin $root_login"

changed=
backup=
restore() {
    [[ -n $changed ]] || return 0
    if [[ -n $backup ]]; then
        cp -p "$backup" "$conf"
        rm -f "$backup"
    else
        rm -f "$conf"
    fi
    changed=
}
# Any failure from here on, expected or not, puts the previous file back.
trap restore EXIT

if [[ -f $conf && $(<"$conf") == "$desired" ]]; then
    info "$conf is up to date"
else
    if [[ -f $conf ]]; then
        backup=$(mktemp)
        cp -p "$conf" "$backup"
    fi
    changed=1
    printf '%s\n' "$desired" >"$conf.sokmo-new"
    chmod 644 "$conf.sokmo-new"
    mv -f "$conf.sokmo-new" "$conf"
    info "Wrote $conf"
fi

rejected() {
    if [[ -n $changed ]]; then
        restore
        fail 3 "$1 The old config is back."
    fi
    fail 3 "$1"
}

if ! check=$("$sshd" -t 2>&1); then
    rejected "sshd rejected the config: $check."
fi
effective=$(effective_config) || rejected "Could not read sshd's effective config."
require_setting() {
    grep -Eqx "$1" <<<"$effective" ||
        rejected "Expected \"$1\" in sshd's effective config for $login_user, but another file or a Match block overrides it."
}
require_setting 'pubkeyauthentication yes'
require_setting 'passwordauthentication no'
require_setting 'kbdinteractiveauthentication no'
root_config=$("$sshd" -T -C user=root,host=localhost,addr=127.0.0.1) || rejected "Could not check root SSH settings."
grep -Fxq 'pubkeyauthentication yes' <<<"$root_config" || rejected "Public key authentication is disabled for root."
if [[ $root_login == no ]]; then expected_root='permitrootlogin no'; else expected_root='permitrootlogin (without-password|prohibit-password)'; fi
grep -Exq "$expected_root" <<<"$root_config" || rejected "Expected \"$expected_root\" for root, but a Match block overrides it."

# AuthenticationMethods can demand a password or a code on top of the key
# (such as "publickey,keyboard-interactive"). With those off, nobody could log in.
methods=$(awk '$1 == "authenticationmethods" { $1 = ""; print }' <<<"$effective")
if [[ -n ${methods// /} && ${methods// /} != any ]]; then
    key_only=
    for list in $methods; do
        [[ ,$list, =~ ^(,publickey)+,$ ]] && key_only=1
    done
    [[ -n $key_only ]] ||
        rejected "AuthenticationMethods is \"${methods# }\", which needs more than a key. Turning off passwords would lock everyone out."
fi

# A reload re-executes sshd for new connections; open sessions keep running.
# When ssh.service is not running, ssh.socket starts it with the new config.
if [[ -n $changed ]] && systemctl is-active --quiet ssh.service; then
    systemctl reload ssh.service
    info "sshd reloaded"
fi
changed=
if [[ -n $backup ]]; then rm -f "$backup"; fi

ok "SSH accepts keys only (password login off)"
