#!/usr/bin/env bash
# Sokmo health check: pending reboot and updates. Read-only; runs as any user,
# but services_need_restart needs root (it reads every process's memory maps).
# Prints one key=value line per fact, for the panel to parse.
#
#   schema=1
#   reboot_required=0|1              1 when /var/run/reboot-required exists (Ubuntu writes it
#                                    after an update that needs a reboot, such as a new kernel)
#   reboot_required_packages=…       comma-separated packages that asked for it; empty when none
#   reboot_required_since=…          Unix time the flag file was written; 0 when none
#   kernel_running=…                 uname -r
#   updates_pending=…                upgradable packages; -1 when unknown
#   security_updates_pending=…       of those, from the security pocket; -1 when unknown
#   services_need_restart=…          services still running replaced libraries (needrestart);
#                                    -1 when unknown (not root, or needrestart missing)
#   uptime_seconds=…
#   os_version=…                     the Ubuntu release, such as 26.04; empty when unknown
#   region=…                         where the provider says it stands, such as fsn1-dc14; empty when unknown
#
# Unattended upgrades never reboot by themselves (provision step 2); the panel
# shows this report and the owner chooses when to reboot.
#
# Run: ssh root@<ip> 'bash -s' < health/reboot-required.sh
# Exit codes: 0 ok (every key printed) · 1 unexpected failure · 2 not supported here
set -Eeuo pipefail

fail() {
    local code=$1
    shift
    printf '[err] %s\n' "$*" >&2
    exit "$code"
}
on_error() { printf '[err] health/reboot-required: line %s: "%s" exited with %s\n' "$1" "$2" "$3" >&2; }
trap 'on_error "$LINENO" "$BASH_COMMAND" "$?"' ERR

[[ -r /proc/uptime ]] || fail 2 "/proc/uptime is not readable (this is not Linux)."

flag=/var/run/reboot-required
reboot_required=0 packages='' since=0
if [[ -f $flag ]]; then
    reboot_required=1
    since=$(stat -c %Y "$flag")
    if [[ -r $flag.pkgs ]]; then
        # Package names only (letters, digits, + - . :), each once, in order.
        packages=$(awk '/^[a-z0-9][a-z0-9+.:-]*$/ && !seen[$0]++ { printf "%s%s", sep, $0; sep = "," }' "$flag.pkgs")
    fi
fi

# The panel shows this count only for agents before 0.13.0: it does not see security fixes for PHP and
# PostgreSQL, which are not from Ubuntu.
# update-notifier's apt-check prints "<updates>;<security updates>" on stderr,
# from the package lists apt last downloaded (no network, no lock).
updates=-1 security=-1
apt_check=/usr/lib/update-notifier/apt-check
if [[ -x $apt_check ]] && counts=$(timeout 60 "$apt_check" 2>&1 >/dev/null) &&
    [[ $counts =~ ^([0-9]+)\;([0-9]+)$ ]]; then
    updates=${BASH_REMATCH[1]}
    security=${BASH_REMATCH[2]}
fi

# needrestart in batch mode lists, and never restarts (-r l), the services
# that still map replaced libraries. It can only see other users' processes as root.
services=-1
if [[ $EUID -eq 0 ]] && command -v needrestart >/dev/null &&
    batch=$(timeout 60 needrestart -b -r l 2>/dev/null); then
    services=$(grep -c '^NEEDRESTART-SVC:' <<<"$batch" || true)
fi

read -r uptime _ </proc/uptime
os_version=$(sed -n 's/^VERSION_ID="\{0,1\}\([0-9.]*\)"\{0,1\}$/\1/p' /etc/os-release 2>/dev/null || true)

# cloud-init wrote this down at the first boot, so nothing is asked over the network. The zone comes
# first: some providers name a whole continent as the region.
region=
for key in availability_zone region; do
    region=$(sed -n "/^ \"v1\": {/,/^ }/s/^  \"$key\": \"\([A-Za-z0-9-]*\)\",\{0,1\}\$/\1/p" /run/cloud-init/instance-data.json 2>/dev/null || true)
    [[ -z $region || $region == nova ]] || break
done

printf 'schema=1\n'
printf 'reboot_required=%s\n' "$reboot_required"
printf 'reboot_required_packages=%s\n' "$packages"
printf 'reboot_required_since=%s\n' "$since"
printf 'kernel_running=%s\n' "$(uname -r)"
printf 'updates_pending=%s\n' "$updates"
printf 'security_updates_pending=%s\n' "$security"
printf 'services_need_restart=%s\n' "$services"
printf 'uptime_seconds=%s\n' "${uptime%.*}"
printf 'os_version=%s\n' "$os_version"
printf 'region=%s\n' "$region"
