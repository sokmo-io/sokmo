#!/usr/bin/env bash
# The root half of "On this server". Only the public key crosses the socket.
set -Eeuo pipefail
here=$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")
cd /
# shellcheck source=/dev/null
source "$here/update.sh"
trap - ERR
: "${state_dir:?}" "${local_dir:?}" "${user:?}" "${restore_note:?}" "${web_server=}"
steps=$here/provision
exchange=$state_dir/local-request
authorized=/etc/ssh/sokmo/authorized_keys/sokmo
minimum=0.23.0
log=$local_dir/log

# The caller shuts down its writing half after the newline. Check bytes before Bash can drop NULs.
read_key() {
    python3 -I -c '
import re, signal, sys
signal.alarm(5)
stream = sys.stdin.buffer.raw
line = stream.readline(300)
if not re.fullmatch(rb"ssh-ed25519 [A-Za-z0-9+/]{68} sokmo@[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}\n", line) or stream.read(1):
    sys.exit(1)
sys.stdout.buffer.write(line)'
}

same_key() {
    [[ ! -L $authorized && -f $authorized && $(stat -c '%u:%a' "$authorized") == 0:644 ]] &&
        cmp -s "$authorized" - <<<"restrict $key"
}

refusal() {
    if busy; then
        echo busy
    elif [[ -e $authorized || -L $authorized ]] && ! same_key; then
        echo key
    elif [[ ! -f /etc/systemd/system/sokmo-web.service || -e $restore_note ]] ||
        ! read_settings || ! (choose_web_server); then
        echo setup
    fi
}

agent_fingerprint() {
    local print
    print=$(ssh-keygen -lf - -E sha256 <<<"$key" 2>/dev/null | awk '{print $2}') || return 1
    [[ $print =~ ^SHA256:[A-Za-z0-9+/]{43}$ ]] || return 1
    echo "$print"
}

request() {
    local key reason answer
    key=$(read_key) || { echo 'refused format'; return; }
    agent_fingerprint >/dev/null || { echo 'refused key'; return; }
    reason=$(refusal)
    if [[ -n $reason ]]; then echo "refused $reason"; return; fi

    # MaxConnections=1 serializes the handoff. Only root can read or write this directory.
    if ! printf '%s\n' "$key" >"$exchange"; then echo 'refused setup'; return; fi
    if systemctl start sokmo-local-server-run.service >&2; then
        answer=$(<"$exchange")
        case $answer in
            accepted|done) echo "$answer"; return ;;
        esac
    fi
    reason=$(refusal)
    echo "refused ${reason:-setup}"
}

field() { update_dir=$local_dir status_field "$1"; }

# The installer holds the same lock as run. Only a previous ready report may be refreshed.
initialize() {
    [[ ! -e $local_dir/status.json || $(field state) == ready ]] || return 0
    local web_server=$1 fingerprint='' memory boot address
    facts
    report ready
}

# Take one snapshot for the whole run. Of the installer's addresses, prefer IPv4 as in connect.sh.
facts() {
    memory=$(memory_mib)
    boot=$(boot_id)
    address=$(own_addresses | python3 -I -c '
import ipaddress, sys
global_v6 = ipaddress.ip_network("2000::/3")
v4 = v6 = None
for line in sys.stdin:
    try:
        ip = ipaddress.ip_address(line.strip())
    except ValueError:
        continue
    if ip.version == 4 and 0 < ip.packed[0] < 224:
        v4 = v4 or ip
    elif ip in global_v6 and "%" not in str(ip):
        v6 = v6 or ip
print(v4 or v6 or "")')
}

status_json() {
    python3 -I - "$web_server" "$address" "$memory" "$boot" "$fingerprint" \
        "$1" "${2:-}" "${3:-}" "${4:-}" "${5:-}" <<'PY'
import json, sys
web, address, memory, boot, key, state, step, reason, port, host_key = sys.argv[1:]
if web not in ("nginx", "caddy") or not boot or int(memory) <= 0:
    sys.exit(1)
report = dict(version=1, state=state, step=step or None, reason=reason or None,
              web_server=web, memory_mib=int(memory), boot_id=boot,
              key=key or None, port=int(port) if port else None, host_key=host_key or None)
if address:
    report["address"] = address
print(json.dumps(report, separators=(",", ":")))
PY
}

report() {
    local file=$local_dir/status.json
    if ! install -m 640 -o root -g "$user" /dev/null "$file.new" ||
        ! status_json "$@" >"$file.new" || ! sync "$file.new"; then
        rm -f "$file.new"
        return 1
    fi
    mv -fT "$file.new" "$file"
    sync "$local_dir"
}

ready() {
    echo "$1" >"$exchange"
    systemd-notify --ready
    unset NOTIFY_SOCKET
}

# The configured ports may not be listening. A wildcard socket can serve IPv4 too.
ssh_listeners() {
    if systemctl is-active --quiet ssh.socket; then
        systemctl show -p Listen --value ssh.socket |
            awk '{ for (i = 2; i <= NF; i++) if ($i == "(Stream)") print $(i-1) }'
    fi
    ss -Hltnp | awk '/"sshd"/ { print $4 }'
}

ssh_ports() {
    ssh_listeners | sed -nE 's/^((127\.0\.0\.1|0\.0\.0\.0|\*|\[::\]):)?([0-9]+)$/\3/p' | sort -un
}

ssh_answers() {
    local scan
    host_key=$(awk '$1=="ssh-ed25519" {print $1,$2}' /etc/ssh/ssh_host_ed25519_key.pub) || return 1
    [[ $host_key =~ ^ssh-ed25519\ [A-Za-z0-9+/]{68}$ ]] || return 1
    while read -r port; do
        [[ $port =~ ^[1-9][0-9]{0,4}$ && $port -le 65535 ]] || continue
        scan=$(ssh-keyscan -T 2 -t ed25519 -p "$port" 127.0.0.1 2>/dev/null) || continue
        [[ ${scan#* } != "$host_key" ]] || return 0
    done < <(ssh_ports)
    return 1
}

agent_works() {
    local answer
    answer=$(timeout 5 runuser -u sokmo -- sudo -n /usr/sbin/sokmo-agent version </dev/null 9>&-) || return 1
    [[ ${answer##*$'\n'} =~ ^sokmo-agent\ ([0-9.]+)\ protocol\ 1\ configured$ ]] &&
        dpkg --compare-versions "${BASH_REMATCH[1]}" ge "$minimum"
}

done_report() {
    report 'done' ssh '' "$port" "$host_key"
}

failed_step() {
    echo "$3" >>"$log"
    report failed "$1" "$2"
    exit 1
}

# No package output or command lines in the panel's log. Keep only known diagnostics.
provision() {
    local step=$1
    shift
    echo "Running $step" >>"$log"
    if ! env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/root "$@" bash "$steps/$step.sh" 9>&- 2>&1 |
        awk -v min="$minimum" '
            $0 == "[err] This server needs sokmo-agent " min " or later. Try again later." ||
            $0 == "[err] Cannot read https://apt.sokmo.io." ||
            $0 == "[err] Cannot install nftables and sokmo-agent." ||
            $0 == "[err] sokmo-agent could not apply the required security settings." {print}
        ' 9>&- | tail -n 10 9>&- >>"$log"; then
        failed_step "$step" provision "$step failed. Check the server and try again."
    fi
}

run() {
    local key fingerprint port host_key memory boot address
    exec 9>"$state_dir/lock"
    flock -n 9 || exit 75
    key=$(read_key <"$exchange")
    fingerprint=$(agent_fingerprint)
    [[ ! -L $authorized && ! -e $authorized ]] || same_key || exit 75
    [[ -f /etc/systemd/system/sokmo-web.service && ! -e $restore_note ]] || exit 75
    read_settings
    choose_web_server
    facts
    if [[ $(field state) == "done" ]] && same_key && agent_works && ssh_answers; then
        done_report
        ready "done"
        return
    fi

    install -m 640 -o root -g "$user" /dev/null "$log"
    report running 03-sokmo-user
    ready accepted
    # 01 checks a remote connection. The installer did 02 packages, 05 PostgreSQL,
    # 06 firewall and 07 web server. 04 would turn off the owner's password.
    provision 03-sokmo-user
    report running 08-agent
    provision 08-agent SOKMO_AGENT_KEY="$key" SOKMO_SERVER_ROLE=app_database SOKMO_WEB_SERVER="$web_server" \
        SOKMO_MIN_AGENT_VERSION="$minimum" SOKMO_APT_KEY="$(<"$steps/sokmo-archive-keyring.asc")"
    report running agent
    if ! same_key || ! agent_works; then
        failed_step agent agent_unconfirmed "The agent did not confirm setup. Check its installation and try again."
    fi
    report running ssh
    ssh_answers || failed_step ssh ssh_unverified "SSH did not answer with this server's key on 127.0.0.1. Check sshd and try again."
    done_report
}

# ExecStopPost and the boot unit both run before systemd can start another run.
finish() {
    local web_server address memory boot fingerprint
    [[ $(field state) == running ]] || return 0
    # The network may not be up yet, and the boot ID belongs to the run that was cut off.
    web_server=$(field web_server)
    address=$(field address)
    memory=$(field memory_mib)
    boot=$(field boot_id)
    fingerprint=$(field key)
    echo 'Setup was interrupted. Try again with the same key.' >>"$log"
    report failed "$(field step)" interrupted
}

case ${1:-} in
    initialize) initialize "${2:?}" ;;
    request) request ;;
    run) run ;;
    finish) finish ;;
    *) exit 2 ;;
esac
