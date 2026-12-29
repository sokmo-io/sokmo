#!/usr/bin/env bash
# Sokmo provision step 2/8: packages.
# Updates the server, installs the base packages Sokmo uses, and sets up the
# base system: unattended security upgrades (automatic reboot off by default),
# needrestart without prompts, a size cap on the journal, and swap on
# servers without it. Safe to rerun.
#
# Input:  SOKMO_RESTART_NEW_SERVER  optional; 1 when the panel found nothing on this server and waits
#                              for it. A new server then restarts once when Ubuntu asks for it
# Run as root: ssh root@<ip> 'bash -s' < 02-packages.sh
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
on_error() { printf '[err] 02-packages: line %s: "%s" exited with %s\n' "$1" "$2" "$3" >&2; }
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

[[ $EUID -eq 0 ]] || fail 2 "This step must run as root."
check_ubuntu || exit 2

# No prompts: debconf answers with defaults, changed config files are kept (dpkg
# and ucf), and needrestart only lists services instead of asking which to restart.
export DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=l UCF_FORCE_CONFFOLD=1
apt_get() {
    apt-get -q -o DPkg::Lock::Timeout=600 \
        -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold "$@"
}
# A fresh server runs apt-daily and unattended-upgrades soon after boot, and they
# hold apt's locks. DPkg::Lock::Timeout covers the dpkg lock; this waits out their
# runs as well, for up to 5 minutes. After that apt_busy names the one that still runs.
apt_busy=
wait_for_apt() {
    local i unit state
    for ((i = 0; i < 60; i++)); do
        apt_busy=
        for unit in apt-daily.service apt-daily-upgrade.service; do
            state=$(systemctl show -p ActiveState --value "$unit" 2>/dev/null || true)
            case $state in
                activating | deactivating | reloading) apt_busy=$unit ;;
                *) ;;
            esac
        done
        [[ -n $apt_busy ]] || return 0
        ((i > 0)) || info "Waiting for $apt_busy to finish (it holds apt's lock)"
        sleep 5
    done
    warn "$apt_busy is still running after 5 minutes; continuing (apt waits for its lock a while longer)."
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
# The package mirrors fail now and then; the lists lock has no timeout of its own.
apt_update() {
    local attempt
    for attempt in 1 2 3; do
        if apt_get update; then return 0; fi
        warn "apt-get update failed (attempt $attempt of 3)."
        ((attempt == 3)) || sleep 15
    done
    fail 1 "apt-get update kept failing. Check the server's network and /etc/apt/sources.list.d/."
}

# fail2ban is configured in step 6 (it needs the SSH ports the firewall finds);
# python3-systemd lets it read sshd's log from the journal.
sudo_package=sudo
if [[ $VERSION_ID == 26.04 ]]; then sudo_package=sudo-rs; fi
packages=("$sudo_package" ca-certificates curl gnupg tar unzip cron logrotate ufw unattended-upgrades needrestart
    fail2ban python3-systemd)

# A fresh droplet runs cloud-init, which holds the apt lock while it installs updates.
if command -v cloud-init >/dev/null; then
    info "Waiting for cloud-init to finish"
    timeout 600 cloud-init status --wait >/dev/null 2>&1 ||
        warn "cloud-init did not report a clean finish; continuing."
fi
wait_for_apt
# BEGIN PENDING POSTGRESQL
# A run that was cut off can have unpacked PostgreSQL without configuring it, and the repair does that now. The package
# would make its cluster in the language of the server. Step 5 makes it, and says why. It writes the source first.
if grep -qs '^# Managed by Sokmo\.' /etc/apt/sources.list.d/pgdg.sources; then
    install -d -m 755 /etc/postgresql-common/createcluster.d
    printf '# Managed by Sokmo.\ncreate_main_cluster = false\n' >/etc/postgresql-common/createcluster.d/50-sokmo.conf
    chmod 644 /etc/postgresql-common/createcluster.d/50-sokmo.conf
fi
# END PENDING POSTGRESQL
recover_dpkg

info "Updating package lists"
apt_update

# The programs of a database that is here already stay as they are, so it is not restarted either.
# The list says which holds are Sokmo's. ops/install.sh has the same function, for a run that was cut off.
held_list=/var/lib/sokmo-held-packages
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
# Where Ubuntu did not update this server every night, it does from now on, but not its old database.
keep_from_nightly_updates() {
    local families file=/etc/apt/apt.conf.d/51-sokmo-keep-database
    # Only the kinds that run here: Sokmo's own PostgreSQL beside an old MySQL gets its fixes.
    mapfile -t families < <(printf '%s\n' "$@" | sed -nE 's/^(mysql|mariadb|percona).*-server.*/\1/p; s/^(postgresql)-[0-9].*/\1/p' | sort -u)
    ((${#families[@]} > 0)) || return 0
    if apt-config dump 2>/dev/null | grep -Fx 'APT::Periodic::Unattended-Upgrade "1";' >/dev/null; then return 0; fi
    {
        echo '// Managed by Sokmo. The database that was here before Sokmo stays as it is.'
        printf 'Unattended-Upgrade::Package-Blacklist:: "^%s";\n' "${families[@]}"
    } >"$file"
    info "Wrote $file"
}
hold_databases() {
    local packages
    # This run ends the hold itself. A later try of the installer could take the new list for its own.
    systemctl stop sokmo-release-packages.service 2>/dev/null || true
    # A run that was cut off can have left some on hold.
    release_databases || true
    mapfile -t packages < <(dpkg-query -W -f='${db:Status-Want} ${db:Status-Status} ${binary:Package}\n' \
        'mysql-*' 'mariadb-*' 'percona-*' 'postgresql*' 2>/dev/null |
        awk '$1 == "install" && $2 == "installed" { print $3 }' || true)
    ((${#packages[@]} > 0)) || return 0
    info "Leaving the database packages as they are: ${packages[*]}"
    keep_from_nightly_updates "${packages[@]}"
    # On the disk before the hold. What could not be released above stays on the list.
    { [[ ! -f $held_list ]] || cat "$held_list"; printf '%s\n' "${packages[@]}"; } | sort -u >"$held_list.new"
    sync "$held_list.new"
    mv -f "$held_list.new" "$held_list"
    sync "${held_list%/*}"
    apt-mark hold "${packages[@]}" >/dev/null || fail 1 "apt could not hold the database packages."
}

info "Upgrading installed packages"
trap release_databases EXIT
hold_databases
apt_get -y upgrade
for ((i = 0; i < 30; i++)); do
    if release_databases; then break; fi
    ((i > 0)) || info "Waiting for apt to take the hold away from the database packages"
    sleep 10
done
[[ ! -s $held_list ]] || warn "Some database packages are still on hold. See: apt-mark showhold"
trap - EXIT

info "Installing ${packages[*]}"
apt_get -y install "${packages[@]}"

for package in "${packages[@]}"; do
    [[ $(dpkg-query -W -f='${Status}' "$package" 2>/dev/null || true) == 'install ok installed' ]] ||
        fail 3 "$package did not install."
done
ok "Base packages installed"

# Writes a config file only when its content differs, through a temporary file
# so a cut-off run never leaves half a file. Sets config_written to 1 when it
# wrote. (Always called as a plain command, so set -e and the ERR trap apply.)
config_written=
write_config() {
    local file=$1 content=$2
    config_written=
    if [[ -f $file && $(<"$file") == "$content" ]]; then return 0; fi
    install -d -m 755 "$(dirname "$file")"
    printf '%s\n' "$content" >"$file.sokmo-new"
    chmod 644 "$file.sokmo-new"
    mv -f "$file.sokmo-new" "$file"
    info "Wrote $file"
    config_written=1
}

# Unattended security upgrades. Ubuntu's default 50unattended-upgrades already
# limits them to the security pocket; 52-sokmo sorts after it and pins the
# settings Sokmo relies on: never reboot by itself (the panel reports
# reboot_required instead, see health/reboot-required.sh) and remove old kernels
# so /boot does not fill up.
setup_unattended_upgrades() {
    write_config /etc/apt/apt.conf.d/20auto-upgrades '// Managed by Sokmo.
APT::Periodic::Update-Package-Lists "1";
APT::Periodic::Unattended-Upgrade "1";
APT::Periodic::AutocleanInterval "7";'
    write_config /etc/apt/apt.conf.d/52-sokmo-unattended-upgrades '// Managed by Sokmo. Edits are overwritten on the next provision.
// Never reboot by itself: the panel shows when a reboot is needed.
Unattended-Upgrade::Automatic-Reboot "false";
Unattended-Upgrade::Remove-Unused-Kernel-Packages "true";
Unattended-Upgrade::Remove-New-Unused-Dependencies "true";'
    systemctl enable --now unattended-upgrades.service cron.service apt-daily.timer apt-daily-upgrade.timer >/dev/null

    local config
    config=$(apt-config dump 2>/dev/null || true)
    local reboot=false
    if [[ -f /etc/apt/apt.conf.d/53sokmo-reboot ]]; then reboot=true; fi
    grep -Fqx "Unattended-Upgrade::Automatic-Reboot \"$reboot\";" <<<"$config" ||
        fail 3 "Another apt file overrides the Sokmo reboot policy."
    grep -Fqx 'APT::Periodic::Unattended-Upgrade "1";' <<<"$config" ||
        fail 3 "apt does not read APT::Periodic::Unattended-Upgrade \"1\". Check /etc/apt/apt.conf.d/ for a later file that overrides it."
    systemctl is-active --quiet unattended-upgrades.service || fail 3 "unattended-upgrades is not running."
    systemctl is-active --quiet cron.service || fail 3 "cron is not running."
    ok "Unattended security upgrades on (automatic reboot: $reboot)"
}

# Apply library fixes without interrupting site traffic or the database.
setup_needrestart() {
    local content
    content=$(
        cat <<'EOF'
# Managed by Sokmo. Edits are overwritten on the next provision.
$nrconf{restart} = 'a';
$nrconf{override_rc}{qr(^[a-z0-9-]+-(web|worker@\d+|scheduler|redis)\.service$)} = 0;
$nrconf{override_rc}{qr(^sokmo-(worker|maintenance|background)\.service$)} = 0;
$nrconf{override_rc}{qr(^sokmo-(job|build|refresh)-[0-9a-z-]+\.service$)} = 0;
# Short work of the agent. Some of it waits for dpkg, and dpkg would wait for its restart.
$nrconf{override_rc}{qr(^sokmo-(changes|updates|openings|php-usage|php-extensions|php-repair|guard|certificates)\.service$)} = 0;
$nrconf{override_rc}{qr(^(postgresql|mysql|mariadb))} = 0;
# Print kernel and microcode hints without waiting for a key press.
$nrconf{kernelhints} = -1;
$nrconf{ucodehints} = 0;
EOF
    )
    write_config /etc/needrestart/conf.d/50-sokmo.conf "$content"
    perl -c /etc/needrestart/conf.d/50-sokmo.conf >/dev/null 2>&1 ||
        fail 3 "/etc/needrestart/conf.d/50-sokmo.conf is not valid Perl."
    ok "needrestart automatic except for sites and PostgreSQL"
}

# The journal keeps growing with every deploy and app log line; cap it. The cap
# applies on journald's restart, which keeps the logging streams of running
# services open.
setup_journald() {
    write_config /etc/systemd/journald.conf.d/60-sokmo.conf '# Managed by Sokmo. Edits are overwritten on the next provision.
[Journal]
SystemMaxUse=500M
SystemMaxFileSize=50M
ForwardToSyslog=no'
    if [[ -n $config_written ]]; then systemctl restart systemd-journald.service; fi
    systemctl is-active --quiet systemd-journald.service || fail 3 "systemd-journald is not running."
    # logrotate rotates /var/log (auth.log, fail2ban.log); Ubuntu runs it from a timer.
    systemctl enable --now logrotate.timer >/dev/null 2>&1 || warn "Could not turn on logrotate.timer."
    ok "Journal capped at 500 MB ($(journalctl --disk-usage 2>/dev/null | grep -oE '[0-9.]+[KMGT]?B?' | head -n 1 || true) used now)"
}

# Small droplets (1 or 2 GB) run out of memory during a busy deploy or a large
# query. A swap file makes that a slowdown instead of the OOM killer. Swap that
# already exists, of any kind, is left alone.
swap_file=/swapfile
setup_swap() {
    local mem_mb size_mb free_mb
    mem_mb=$(awk '/^MemTotal:/ { printf "%d", $2 / 1024 }' /proc/meminfo)

    # Low swappiness: use swap only under real memory pressure.
    write_config /etc/sysctl.d/60-sokmo-swap.conf '# Managed by Sokmo. Edits are overwritten on the next provision.
vm.swappiness = 10'
    sysctl -q -p /etc/sysctl.d/60-sokmo-swap.conf >/dev/null 2>&1 ||
        warn "Could not set vm.swappiness (a container?). It applies after the next reboot."

    # Left by a run that lost its power. It takes space, also when there is swap by now.
    if ! grep -Fqx "$swap_file.sokmo-new" <<<"$(swapon --show=NAME --noheadings 2>/dev/null || true)"; then
        rm -f "$swap_file.sokmo-new"
    fi

    if [[ -n $(swapon --show --noheadings 2>/dev/null || true) ]]; then
        info "Swap already on: $(swapon --show --noheadings --bytes 2>/dev/null | awk '{ printf "%s%s (%d MB)", sep, $1, $3 / 1048576; sep = ", " }')"
        ensure_swap_in_fstab
        return 0
    fi
    if ((mem_mb >= 1500 && mem_mb < 3000)); then size_mb=1024; else size_mb=2048; fi

    if [[ -L $swap_file ]]; then warn "Skipping symlink $swap_file"; return 0; fi
    if [[ -e $swap_file ]]; then
        # Left by an earlier run, or made by hand: use it only if it is a swap file.
        if [[ $(blkid -o value -s TYPE "$swap_file" 2>/dev/null || true) != swap ]]; then
            warn "$swap_file exists but is not a swap file, so no swap was added. Move it away and run this step again."
            return 0
        fi
        info "Turning on the existing $swap_file"
    else
        # Keep at least 2 GB free for releases, logs and PostgreSQL.
        free_mb=$(df -Pm / | awk 'NR == 2 { print $4 }')
        if ((free_mb < size_mb + 2048)); then
            warn "Only ${free_mb} MB free on /, so no ${size_mb} MB swap file was added."
            return 0
        fi
        info "Creating a ${size_mb} MB swap file at $swap_file (${mem_mb} MB of memory)"
        # Private from the first byte: swap can hold any process's memory.
        install -m 600 /dev/null "$swap_file.sokmo-new"
        # fallocate is instant on ext4; some file systems need real zeroes.
        if ! fallocate -l "${size_mb}M" "$swap_file.sokmo-new" 2>/dev/null; then
            dd if=/dev/zero of="$swap_file.sokmo-new" bs=1M count="$size_mb" status=none
        fi
        mkswap "$swap_file.sokmo-new" >/dev/null
        mv -f "$swap_file.sokmo-new" "$swap_file"
    fi
    chmod 600 "$swap_file"
    if ! swapon "$swap_file" 2>/dev/null; then
        warn "Could not turn on $swap_file (a container, or a file system without swap files). Continuing without swap."
        return 0
    fi
    ensure_swap_in_fstab
    ok "Swap on: $swap_file, $(($(stat -c %s "$swap_file") / 1048576)) MB, swappiness 10"
}
# Only for /swapfile, so a server's own swap setup is never touched.
ensure_swap_in_fstab() {
    grep -Fqx "$swap_file" <<<"$(swapon --show=NAME --noheadings 2>/dev/null || true)" || return 0
    if ! awk -v f="$swap_file" '$1 == f && $3 == "swap" { found = 1 } END { exit !found }' /etc/fstab; then
        printf '%s none swap sw 0 0\n' "$swap_file" >>/etc/fstab
        info "Added $swap_file to /etc/fstab"
    fi
}

setup_unattended_upgrades
setup_needrestart
setup_journald
setup_swap

# BEGIN NEW SERVER
# Holds the boot ID that the restart ended. The panel compares it, and with it here nothing restarts again.
restart_file=/var/lib/sokmo-setup-restart
# Whether nobody has used this machine yet, as far as it can tell. Each doubt is a no: a restart that did
# not happen costs a hint on a page, and one too many stops somebody's work.
new_server() {
    local machines installed
    # Restarted before, or in Sokmo before: its sites can still run.
    [[ ! -e $restart_file ]] || return 1
    if id -u sokmo >/dev/null 2>&1; then return 1; fi
    # cloud-init keeps a folder for each machine that this disk was, so a copy of a used server has two.
    # The config_ files in sem/ are from the first start, and nothing writes them again. A provider can put
    # files of its own beside them that carry the date of its image.
    machines=$(find /var/lib/cloud/instances -mindepth 1 -maxdepth 1 -type d 2>/dev/null) || return 1
    [[ -n $machines && $machines != *$'\n'* ]] || return 1
    [[ -n $(find "$machines/sem" -type f -name 'config_*' 2>/dev/null) ]] || return 1
    [[ -z $(find "$machines/sem" -type f -name 'config_*' -mmin +1440) ]] || return 1
    # Step 1 sees what runs and listens. These may be off, or have no port.
    installed=$(dpkg-query -W -f='${db:Status-Status}\n' 'mysql-server*' 'mariadb-server*' 'percona-server*' \
        'postgresql*' nginx apache2 caddy 'docker*' 'containerd*' podman 2>/dev/null || true)
    if grep -qx installed <<<"$installed"; then return 1; fi
    if compgen -G '/var/spool/cron/crontabs/*' >/dev/null; then return 1; fi
    if other_logins_work; then return 1; fi
}
# Whether a program that somebody started by hand still runs, such as an import in tmux. An open shell does not count.
other_logins_work() {
    local own group name dir
    read -r own </proc/self/cgroup || return 0
    [[ $own == 0::/* ]] || return 0
    for dir in /proc/[0-9]*; do
        # A process can end while this looks.
        { read -r group <"$dir/cgroup" && read -r name <"$dir/comm"; } 2>/dev/null || continue
        [[ $group == 0::/user.slice/* && $group != "$own" ]] || continue
        case $name in
            systemd | '(sd-pam)' | sshd | sshd-session | sshd-auth | sftp-server | login | sudo | su) ;;
            bash | sh | dash | zsh | fish | dbus-daemon | dbus-broker | dbus-broker-lau | gpg-agent | ssh-agent) ;;
            *) return 0 ;;
        esac
    done
    return 1
}
# Runs in a condition, where bash does not stop at an error by itself.
restart_once() {
    local boot
    wait_for_apt
    [[ -z $apt_busy ]] || return 1
    boot=$(</proc/sys/kernel/random/boot_id)
    [[ -n $boot ]] || return 1
    # Without the note a second run could restart again.
    printf '%s\n' "$boot" >"$restart_file" || return 1
    chmod 644 "$restart_file" || return 1
    sync
    # The connection ends first, so that the panel gets the answer.
    systemd-run --quiet --collect --no-block /bin/sh -c 'sleep 3; systemctl reboot' || return 1
    info "This server is new, so it restarts once to use the updates."
    # For the engine, and the last line.
    printf 'sokmo:restarting %s\n' "$boot"
}
# END NEW SERVER

ok "Packages ready"
if [[ -f /var/run/reboot-required ]]; then
    if [[ -n ${SOKMO_RESTART_NEW_SERVER:-} ]] && new_server && restart_once; then exit 0; fi
    warn "The updates work fully after a restart of the server. Restart it when it suits you."
fi
