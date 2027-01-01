#!/usr/bin/env bash
# The root half of "Update now" in the panel. install.sh puts this file and a copy of itself in
# /usr/local/lib/sokmo-update, and systemd starts it as root:
#
#   request           answers one connection to /run/sokmo-update.sock. It reads a line such as
#                     v0.2.0, starts the update and says `accepted`, or says `refused <reason>`:
#                     busy, version (not a version, or not newer) or setup (no saved settings).
#   run <version>     downloads and checks that release, then lets the release's own installer work.
#   finish [version]  after a run, however it ended, and at boot: goes back to the release that
#                     worked if the new one was not proven healthy, and ends the status. It also ends a
#                     restore (restore.sh) that was cut off, and the hold on the database packages.
#   release           ends that hold later, when apt was busy.
#
# The panel is not trusted here. It sends a version number and nothing else. The repository and the
# signing key are the ones in the installed copy of install.sh.
set -Eeuo pipefail
# The real path, so that both files are from one release while a new one is being installed.
# shellcheck source=/dev/null
source "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/install.sh"
# install.sh sets these.
: "${user:?}" "${state_dir:?}" "${update_dir:?}" "${rollback_dir:?}" "${settings:?}" "${restore_note:?}" "${updating=}" "${staging=}"

# The exit code of a run that did not start, so that `finish` leaves the status of another run alone. The
# installer never ends an update with it.
not_started=75

# Whether an install or update runs now. The lock is free again at once.
busy() { ! (flock -n 9) 9>"$state_dir/lock"; }

# Sets domain, email and installed from the last good install. The file is data, never code.
read_settings() {
    [[ -f $settings ]] || return 1
    domain=$(sed -n 's/^domain=//p' "$settings")
    email=$(sed -n 's/^email=//p' "$settings")
    installed=$(sed -n 's/^version=//p' "$settings")
    [[ $installed =~ ^v[0-9]+\.[0-9]+\.[0-9]+([-+][0-9A-Za-z.-]+)?$ ]] || return 1
    # An address from an example, which an older installer took. The installer leaves it out.
    ! is_nobodys "$email" || email=
    (parse_args --domain "$domain" --email "$email" --version "$installed")
}

# local-server.sh uses the same installer settings and lock.
if [[ ${BASH_SOURCE[0]} != "$0" ]]; then return 0; fi

# Whether release $2 comes after $1. v0.2.0 comes after v0.2.0-rc.1.
is_newer() {
    local base=${1%%[-+]*}
    if [[ $base == "$2" ]]; then
        [[ $1 == "$base"-* ]]
    else
        [[ $(printf '%s\n' "$base" "$2" | sort -V | tail -n 1) == "$2" ]]
    fi
}

# Prints why $1 cannot be installed, or nothing. The panel's user can change what `current` points
# at, so the version in the settings counts too: together they never allow a downgrade.
refusal() {
    local LC_ALL=C serving domain email installed
    if ((${#1} > 31)) || [[ ! $1 =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
        echo version
        return
    fi
    serving=$(serving_version)
    if [[ -z $serving ]] || ! read_settings; then
        echo setup
    elif ! is_newer "$serving" "$1" || ! is_newer "$installed" "$1"; then
        echo version
    fi
}

request() {
    local wanted='' reason
    # 32 bytes with the newline. A line that is longer, late or cut off is not a version.
    LC_ALL=C IFS= read -r -t 5 -n 33 wanted || wanted=
    reason=$(refusal "$wanted")
    if [[ -z $reason ]] && busy; then reason=busy; fi
    # Returns once the run has the lock and has written its status, or could not start.
    if [[ -z $reason ]] && ! systemctl start "sokmo-update-run@$wanted.service" >&2; then
        if busy; then reason=busy; else reason=$(refusal "$wanted"); fi
        reason=${reason:-setup}
    fi
    # Nobody may be listening any more. The update goes on without the connection.
    echo "${reason:+refused }${reason:-accepted}" || true
}

run() {
    local wanted=$1
    exec 9>"$state_dir/lock"
    flock -n 9 || exit "$not_started"
    [[ -z $(refusal "$wanted") ]] || exit "$not_started"
    read_settings
    # Whatever --repo the install used.
    # shellcheck disable=SC2034
    repo=sokmo-io/sokmo
    version=$wanted updating=1
    install -m 640 -o root -g "$user" /dev/null "$update_dir/log"
    write_status running download "$(serving_version)" "$version" "$(date +%s)"
    exec >>"$update_dir/log" 2>&1
    systemd-notify --ready
    # A program that is started from here must not speak for this unit.
    unset NOTIFY_SOCKET

    info "Updating Sokmo from $(serving_version) to $version"
    new_staging
    download_release "$staging"
    exec bash "$staging/ops/install.sh" --verified "$staging" --version "$version" --domain "$domain" --email "$email"
}

finish() {
    local asked=${1:-} state started was
    [[ ${EXIT_STATUS:-} != "$not_started" ]] || return 0
    state=$(status_field state)
    was=$state
    started=$(status_field started_at)
    # Another update can have started since. Its status is not ours to end.
    [[ -z $asked || $(status_field to) == "$asked" ]] || return 0
    [[ $state != running ]] || exec >>"$update_dir/log" 2>&1
    # The same for a restore. It takes the lock itself, and says what is wrong when it cannot finish.
    [[ ! -f $restore_note ]] || bash "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/restore.sh" finish || true
    exec 9>"$state_dir/lock"
    # `release` has the lock for a moment only. An install over SSH keeps it, and takes care of the rollback.
    if flock -w 10 9; then
        [[ ! -d $rollback_dir || $state != failed ]] || state=running
        clean_up
    fi
    # Another update can have started during the wait, or this one can have ended by itself.
    [[ $state != running || $(status_field state) != "$was" || $(status_field started_at) != "$started" ]] ||
        write_status failed "$(status_field step)"
}

# systemd starts this again until it works.
release() {
    [[ -s ${held_list:?} ]] || return 0
    exec 9>"$state_dir/lock"
    # A run that has the lock may need the hold, and ends it itself.
    flock -n 9 || exit 1
    release_databases
}

# postgres and the panel's user cannot read root's home; commands run as them start here.
cd /
case ${1:-} in
    request) request ;;
    run) run "${2:?}" ;;
    finish) finish "${2:-}" ;;
    release) release ;;
    *) fail 2 "This script is started by systemd. To update over SSH, run the installer again." ;;
esac
