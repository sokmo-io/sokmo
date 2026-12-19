#!/usr/bin/env bash
# Sokmo health check: disk. Read-only; runs as any user (root or sokmo).
# Prints one key=value line per fact about the file systems holding / and
# /home, for the panel to parse. Sizes are bytes; percents are whole numbers.
#
#   schema=1
#   root_mount=/                     mount point of the file system holding /
#   root_total_bytes=…               size of that file system
#   root_used_bytes=…
#   root_free_bytes=…                free for ordinary users (df "Avail"; excludes root's reserve)
#   root_used_percent=…              df's Use%: used / (used + free), rounded up
#   root_inodes_total=…              0 when the file system has no fixed inode count (btrfs)
#   root_inodes_used=…
#   root_inodes_free=…
#   root_inodes_used_percent=…       0 when root_inodes_total is 0
#   home_mount=…                     the same keys for /home, prefixed home_
#   home_same_fs=1                   1 when /home is on the same file system as /
#
# Run: ssh root@<ip> 'bash -s' < health/disk.sh
# Exit codes: 0 ok (every key printed) · 1 unexpected failure · 2 not supported here
set -Eeuo pipefail

fail() {
    local code=$1
    shift
    printf '[err] %s\n' "$*" >&2
    exit "$code"
}
on_error() { printf '[err] health/disk: line %s: "%s" exited with %s\n' "$1" "$2" "$3" >&2; }
trap 'on_error "$LINENO" "$BASH_COMMAND" "$?"' ERR

# GNU df (coreutils) is the only df with --output.
df --version >/dev/null 2>&1 || fail 2 "GNU df is needed (this is not a GNU/Linux system)."

# Prints the keys for one path, prefixed with $2_.
report() {
    local path=$1 prefix=$2 value line size used avail pcent itotal iused iavail ipcent mount
    [[ -d $path ]] || fail 1 "$path does not exist."
    line=$(df -B1 --output=size,used,avail,pcent,itotal,iused,iavail,ipcent,target "$path" | tail -n 1)
    # The mount point is last and may hold spaces; read keeps the rest of the line in it.
    read -r size used avail pcent itotal iused iavail ipcent mount <<<"$line"
    # df prints "-" for inode counts a file system does not have.
    for value in itotal iused iavail; do
        [[ ${!value} =~ ^[0-9]+$ ]] || printf -v "$value" 0
    done
    pcent=${pcent%\%}
    ipcent=${ipcent%\%}
    [[ $pcent =~ ^[0-9]+$ ]] || pcent=0
    [[ $ipcent =~ ^[0-9]+$ ]] || ipcent=0
    [[ $size =~ ^[0-9]+$ && $used =~ ^[0-9]+$ && $avail =~ ^[0-9]+$ ]] ||
        fail 1 "Could not read df's output for $path: $line"
    printf '%s_mount=%s\n' "$prefix" "$mount"
    printf '%s_total_bytes=%s\n' "$prefix" "$size"
    printf '%s_used_bytes=%s\n' "$prefix" "$used"
    printf '%s_free_bytes=%s\n' "$prefix" "$avail"
    printf '%s_used_percent=%s\n' "$prefix" "$pcent"
    printf '%s_inodes_total=%s\n' "$prefix" "$itotal"
    printf '%s_inodes_used=%s\n' "$prefix" "$iused"
    printf '%s_inodes_free=%s\n' "$prefix" "$iavail"
    printf '%s_inodes_used_percent=%s\n' "$prefix" "$ipcent"
}

out=$(
    printf 'schema=1\n'
    report / root
    report /home home
    if [[ $(stat -c %d /) == "$(stat -c %d /home)" ]]; then
        printf 'home_same_fs=1\n'
    else
        printf 'home_same_fs=0\n'
    fi
)
# Printed at once, so a failure never leaves the panel half a report.
printf '%s\n' "$out"
