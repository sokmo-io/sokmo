#!/usr/bin/env bash
# Sokmo health check: memory and swap. Read-only; runs as any user (root or sokmo).
# Prints one key=value line per fact, for the panel to parse. Sizes are bytes;
# percents are whole numbers, rounded down.
#
#   schema=1
#   mem_total_bytes=…
#   mem_available_bytes=…        MemAvailable: what new work can use without swapping
#   mem_used_bytes=…             total - available
#   mem_used_percent=…
#   swap_total_bytes=…           0 when there is no swap
#   swap_free_bytes=…
#   swap_used_bytes=…
#   swap_used_percent=…          0 when there is no swap
#   swappiness=…                 vm.swappiness (Sokmo sets 10)
#   load_1m=… load_5m=… load_15m=…   load averages, as /proc/loadavg prints them (decimals)
#   cpus=…                       online CPUs, to judge the load against
#
# Run: ssh root@<ip> 'bash -s' < health/memory.sh
# Exit codes: 0 ok (every key printed) · 1 unexpected failure · 2 not supported here
set -Eeuo pipefail

fail() {
    local code=$1
    shift
    printf '[err] %s\n' "$*" >&2
    exit "$code"
}
on_error() { printf '[err] health/memory: line %s: "%s" exited with %s\n' "$1" "$2" "$3" >&2; }
trap 'on_error "$LINENO" "$BASH_COMMAND" "$?"' ERR

[[ -r /proc/meminfo && -r /proc/loadavg ]] || fail 2 "/proc/meminfo is not readable (this is not Linux)."

# /proc/meminfo counts in kB (KiB).
out=$(awk '
    $1 == "MemTotal:" { mt = $2 * 1024 }
    $1 == "MemAvailable:" { ma = $2 * 1024; has_ma = 1 }
    $1 == "SwapTotal:" { st = $2 * 1024 }
    $1 == "SwapFree:" { sf = $2 * 1024 }
    END {
        if (!mt || !has_ma) exit 1
        mu = mt - ma
        su = st - sf
        printf "schema=1\n"
        printf "mem_total_bytes=%.0f\nmem_available_bytes=%.0f\nmem_used_bytes=%.0f\nmem_used_percent=%d\n", mt, ma, mu, mu * 100 / mt
        printf "swap_total_bytes=%.0f\nswap_free_bytes=%.0f\nswap_used_bytes=%.0f\nswap_used_percent=%d\n", st, sf, su, (st > 0 ? su * 100 / st : 0)
    }' /proc/meminfo) || fail 1 "Could not read MemTotal and MemAvailable from /proc/meminfo."

read -r load1 load5 load15 _ </proc/loadavg
swappiness=$(</proc/sys/vm/swappiness)
cpus=$(nproc)

printf '%s\nswappiness=%s\nload_1m=%s\nload_5m=%s\nload_15m=%s\ncpus=%s\n' \
    "$out" "$swappiness" "$load1" "$load5" "$load15" "$cpus"
