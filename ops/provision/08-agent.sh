#!/usr/bin/env bash
# Sokmo provision step 8/8. Run once as root. stdin carries the release binary, never shell source.
set -Eeuo pipefail
umask 022
cd /
fail() { printf '[err] %s\n' "$*" >&2; exit 3; }
[[ $EUID == 0 ]] || fail "Run as root."
# The APT key travels with this script; it is trusted only if its fingerprint
# is the one Sokmo publishes, never because a download said so.
apt_fingerprint=8597670E85292A56A2DAFC9F4B466E8DF9B596A7
[[ ${SOKMO_APT_KEY:-} == *"BEGIN PGP PUBLIC KEY BLOCK"* ]] || fail "Missing APT key."
key=${SOKMO_AGENT_KEY:-}
[[ $key =~ ^ssh-ed25519\ [a-zA-Z0-9+/=]+\ [a-zA-Z0-9@.-]+$ ]] || fail "Invalid agent key."
ssh-keygen -l -f /dev/stdin <<<"$key" >/dev/null || fail "Invalid agent key."
command -v visudo >/dev/null || fail "Install sudo first."
exec 9>/run/sokmo-helper.lock
flock 9

user=sokmo-agent
keys=/etc/ssh/sokmo/authorized_keys
authorized=$keys/$user
[[ ! -L $authorized ]] || fail "Unsafe agent key file."
if [[ -e $authorized ]]; then
    [[ -f $authorized && $(stat -c '%u:%a' "$authorized") == 0:644 && $(<"$authorized") == "restrict $key" ]] ||
        fail "Another server already manages this agent. Use its original server record."
fi

work=$(mktemp -d)
conf=/etc/ssh/sshd_config.d/90-sokmo-agent.conf
restore=
cleanup() {
    if [[ -n $restore ]]; then
        if [[ -f $work/previous ]]; then cp -p "$work/previous" "$conf"; else rm -f "$conf"; fi
    fi
    rm -rf "$work"
}
trap cleanup EXIT
# The helper comes from apt.sokmo.io, so unattended-upgrades keeps it current.
printf '%s\n' "$SOKMO_APT_KEY" >"$work/key.asc"
fingerprints=$(gpg --batch --show-keys --with-colons "$work/key.asc" 2>/dev/null | awk -F: '/^fpr/ {print $10}')
[[ $fingerprints == "$apt_fingerprint" ]] || fail "The APT key is not Sokmo's (fingerprint $apt_fingerprint)."
gpg --batch --yes --dearmor -o "$work/keyring.gpg" "$work/key.asc"
install -o root -g root -m 0644 "$work/keyring.gpg" /usr/share/keyrings/sokmo-archive-keyring.gpg
printf '%s\n' 'deb [signed-by=/usr/share/keyrings/sokmo-archive-keyring.gpg] https://apt.sokmo.io stable main' \
    >/etc/apt/sources.list.d/sokmo.list
# Only sokmo-helper may come from this repository, whatever else it ever lists.
cat >/etc/apt/preferences.d/sokmo <<'PIN'
Package: *
Pin: origin apt.sokmo.io
Pin-Priority: -1

Package: sokmo-helper
Pin: origin apt.sokmo.io
Pin-Priority: 500
PIN
cat >/etc/apt/apt.conf.d/52sokmo-unattended-upgrades <<'UPGRADES'
// Sokmo: keep sokmo-helper current. Only this origin is added here.
Unattended-Upgrade::Origins-Pattern { "origin=Sokmo,codename=stable"; };
UPGRADES
export DEBIAN_FRONTEND=noninteractive
apt-get update -q -o Dir::Etc::sourcelist=sources.list.d/sokmo.list -o Dir::Etc::sourceparts=- \
    -o APT::Get::List-Cleanup=0 >/dev/null || fail "Cannot read https://apt.sokmo.io."
apt-get install -y -q sokmo-helper >/dev/null || fail "Cannot install sokmo-helper from apt.sokmo.io."
helper=/usr/sbin/sokmo-helper
[[ -x $helper && $(stat -c '%u:%a' "$helper") == 0:755 ]] || fail "Unexpected $helper."

state=/var/lib/sokmo
[[ ! -L $state ]] || fail "Unsafe registry directory."
if [[ -e $state ]]; then
    [[ $(stat -c '%u:%a' "$state") == 0:700 ]] || fail "Unexpected registry owner or mode."
fi
install -d -o root -g root -m 0700 "$state"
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
    [[ $member =~ ^site_([0-9]+)$ ]] || fail "Unexpected sokmo-sites member."
    [[ -f $state/sites/${BASH_REMATCH[1]}.json && $(id -u "$member") != 0 && $(id -nG "$member") == "$member sokmo-sites" ]] ||
        fail "Unregistered or privileged sokmo-sites member."
done

home=/var/lib/sokmo-agent
if ! id "$user" >/dev/null 2>&1; then
    [[ ! -e $home && ! -L $home ]] || fail "Unmanaged agent home."
    useradd -m -U -d "$home" -s /bin/bash -p '*' "$user"
    id -u "$user" >"$state/agent-uid"
fi
[[ -f $state/agent-uid && $(<"$state/agent-uid") == "$(id -u "$user")" && $(id -u "$user") != 0 &&
    $(id -nG "$user") == "$user" && $(getent passwd "$user" | cut -d: -f6-7) == "$home:/bin/bash" &&
    ! -L $home && -d $home && $(stat -c %u "$home") == "$(id -u "$user")" ]] || fail "Unmanaged or privileged agent account."
chmod 0750 "$home"

install -d -o root -g root -m 0755 /etc/ssh/sokmo /etc/ssh/sokmo/authorized_keys
if [[ ! -e $authorized ]]; then
    printf 'restrict %s\n' "$key" >"$work/key"
    install -o root -g root -m 0644 "$work/key" "$keys/.agent.new"
    mv -fT "$keys/.agent.new" "$authorized"
fi
if [[ -f $conf ]]; then cp -p "$conf" "$work/previous"; fi
cat >"$work/agent.conf" <<'CONF'
Match User sokmo-agent
    AuthorizedKeysFile /etc/ssh/sokmo/authorized_keys/%u
# Site users log in only with the developer keys Sokmo grants, from root-owned
# files, never from a file the site itself could write.
Match Group sokmo-sites
    AuthorizedKeysFile /etc/ssh/sokmo/authorized_keys/%u
Match all
CONF
restore=yes
install -m 0644 "$work/agent.conf" "$conf.new"
mv -fT "$conf.new" "$conf"
/usr/sbin/sshd -t
effective=$(/usr/sbin/sshd -T -C user=sokmo-agent,host=localhost,addr=127.0.0.1)
grep -qx 'authorizedkeysfile /etc/ssh/sokmo/authorized_keys/%u' <<<"$effective" || fail "Another SSH rule overrides the agent key."
cat >"$work/sudoers" <<'RULES'
Defaults:sokmo-agent env_reset, !setenv
sokmo-agent ALL=(root) NOPASSWD: NOSETENV: /usr/sbin/sokmo-helper
sokmo-agent ALL=(%sokmo-sites) NOPASSWD: NOSETENV: /usr/bin/dash
RULES
install -m 0440 -o root -g root "$work/sudoers" /etc/sudoers.d/.sokmo.new
visudo -cf /etc/sudoers.d/.sokmo.new
mv -fT /etc/sudoers.d/.sokmo.new /etc/sudoers.d/sokmo
# Servers switched before the APT package ran a copy from /usr/local/sbin.
rm -f /usr/local/sbin/sokmo-helper
if systemctl is-active --quiet ssh.service; then systemctl reload ssh.service; fi
restore=
printf '[ok] Agent installed. Root SSH login is unchanged.\n'
