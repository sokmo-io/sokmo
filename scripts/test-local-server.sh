#!/usr/bin/env bash
# Run the installed service without root, a listening socket or an apt repository.
# shellcheck disable=SC2317,SC2329 # the installed scripts call the stubs
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export ROOT=$work
mkdir -p "$work"/{bin,units,needrestart/conf.d,state,report,apt/sources.list.d,apt/preferences.d}
die() { echo "FAILED: $*" >&2; exit 1; }

# Stop the real step at the first change of agent state. Only the local install has a minimum.
cat >"$work/apt-stubs" <<'STUBS'
check_ubuntu() { :; }
visudo() { :; }
ssh-keygen() { :; }
flock() { :; }
gpg() { if [[ $2 == --show-keys ]]; then echo "fpr:::::::::$apt_fingerprint"; fi; }
install() { if [[ $1 == -d ]]; then touch "$ROOT/changed"; exit 0; fi; }
apt-get() { echo "$*" >>"$ROOT/apt-log"; }
apt-cache() { [[ $OFFER != unavailable ]] || return 1; echo "  Candidate: $OFFER"; }
dpkg() { [[ $1 == --compare-versions && $2 == 0.23.0 && $3 == ge && $4 == 0.23.0 ]]; }
STUBS
# shellcheck disable=SC2016 # $ROOT and $EUID are literal shell code.
sed -e "s|/run/sokmo-agent.lock|$work/agent-lock|g; s|/etc/apt|$work/apt|g; s|/etc/ssh|$work/ssh|g" \
    -e "s|/var/lib/sokmo|$work/registry|g" -e 's/\$EUID == 0/0 == 0/' \
    -e '/^check_ubuntu ||/i\
source "$ROOT/apt-stubs"
' ops/provision/08-agent.sh >"$work/step"
blob=$(printf '%068d' 0)
key="ssh-ed25519 $blob sokmo@01234567-89ab-4cde-8fab-0123456789ab"
step() {
    OFFER=$1 SOKMO_MIN_AGENT_VERSION=$2 SOKMO_AGENT_KEY=$key SOKMO_APT_KEY='BEGIN PGP PUBLIC KEY BLOCK' \
        bash "$work/step" >"$work/step-log" 2>&1
}
for offer in 0.22.0 '(none)' unavailable; do
    if step "$offer" 0.23.0 || [[ -e $work/changed ]]; then die "$offer reached the agent registry"; fi
    grep -Fq '0.23.0 or later' "$work/step-log" || die "no reason for $offer"
done
step 0.23.0 0.23.0
[[ -f $work/changed && $(<"$work/apt-log") != *install* ]]
rm "$work/changed"
step 0.22.0 ''
[[ -f $work/changed ]]
echo "ok: the panel checks the candidate before agent settings or keys change"

status=$work/report/status.json
boot=11111111-2222-3333-4444-555555555555
echo "$boot" >"$work/boot_id"
echo 'MemTotal: 2098175 kB' >"$work/meminfo"
echo '10.0.0.2 192.0.2.7 2001:db8::7' >"$work/addresses"
ssh-keygen -q -t ed25519 -N '' -C "${key##* }" -f "$work/agent"
key=$(<"$work/agent.pub")
fingerprint=$(ssh-keygen -lf "$work/agent.pub" -E sha256 | awk '{print $2}')

# Check the whole document, including which values the panel must not use yet.
check_status() {
    python3 -I - "$status" "$boot" "$fingerprint" "$@" <<'PY'
import json, os, sys
path, boot, fingerprint, state, web, address, memory, step, reason, port = sys.argv[1:]
expected = dict(version=1, state=state, step=step or None, reason=reason or None,
                web_server=web, memory_mib=int(memory), boot_id=boot,
                key=None if state == "ready" else fingerprint,
                port=int(port) if port else None, host_key=None)
if address:
    expected["address"] = address
if state == "done":
    with open(os.environ["ROOT"] + "/host") as host:
        expected["host_key"] = host.read().strip()
assert os.stat(path).st_mode & 0o777 == 0o640
assert os.stat(os.path.dirname(path)).st_mode & 0o777 == 0o750
assert os.stat(path).st_size < 1024
with open(path) as report:
    actual = json.load(report)
assert actual == expected, (actual, expected)
PY
}

# Install releases with the same paths and units as on Ubuntu.
sed -e "s|/etc/systemd/system|$work/units|g; s|/etc/needrestart|$work/needrestart|g" \
    -e "s|/usr/local/lib|$work/lib|g; s|/var/lib/sokmo-installer|$work/state|g" \
    -e "s|/var/lib/sokmo-update|$work/update|g; s|/var/lib/sokmo-local-server|$work/report|g" \
    -e "s|/proc/meminfo|$work/meminfo|g; s|/proc/sys/kernel/random/boot_id|$work/boot_id|g" ops/install.sh >"$work/installer"
cat >"$work/stubs" <<'STUBS'
hostname() { [[ $1 == -I ]] && cat "$ROOT/addresses"; }
install() {
    case ${!#} in
        "$ROOT/report") [[ $* == '-d -m 750 -o root -g sokmo-panel '* ]] || exit 1 ;;
        "$ROOT/report/status.json.new") [[ $* == '-m 640 -o root -g sokmo-panel '* ]] || exit 1 ;;
    esac
    local args=()
    while (($#)); do
        case $1 in -o|-g) shift 2 ;; *) args+=("$1"); shift ;; esac
    done
    command install "${args[@]}"
}
sync() { [[ $1 != "$ROOT/report/status.json.new" || ! -e $ROOT/full ]]; }
mv() {
    case $1 in
        -T) shift; if [[ $1 == -f ]]; then shift; rm -f "$2"; fi ;;
        -fT) shift ;;
    esac
    command mv "$@"
}
STUBS
# The installer returns when sourced, so load stubs just before that.
# Bash 3.2 lacks lowercase expansion. The test data is already lowercase.
if ((BASH_VERSINFO[0] < 4)); then
    sed 's/,,}/}/g' "$work/installer" >"$work/lowercase"
    cp "$work/lowercase" "$work/installer"
fi
sed '/^# ops\/update.sh and ops\/restore.sh/r '"$work/stubs" "$work/installer" >"$work/service-installer"

install_release_for_test() (
    # shellcheck source=/dev/null
    source "$work/service-installer"
    systemctl() { echo "$*" >>"$ROOT/calls"; }
    # shellcheck disable=SC2034 # read by install_updater
    staging=$work/stage release=$1 web_server=$2
    install_updater
)
(
    staging=$work/stage
    mkdir "$staging"
    cp -R ops "$staging/"
    rm -f "$staging/ops/local-server.sh"
    cp "$work/service-installer" "$staging/ops/install.sh"
    install_release_for_test old nginx
    [[ ! -e $work/units/sokmo-local-server.socket && ! -e $status ]]
    grep -Fxq 'ListenStream=/run/sokmo-update.sock' "$work/units/sokmo-update.socket"
    grep -Fxq "ExecStart=/bin/bash $work/lib/sokmo-update/current/update.sh request" "$work/units/sokmo-update@.service"
    [[ -f ops/local-server.sh ]] || die 'the release has no local server service'
    cp ops/local-server.sh "$staging/ops/"
    install_release_for_test supported caddy
    check_status ready caddy 192.0.2.7 2048 '' '' ''
    rm "$staging/ops/local-server.sh"
    install_release_for_test older caddy
    [[ ! -e $status ]]
    grep -Fxq 'disable --now sokmo-local-server.socket sokmo-local-server-boot.service' "$work/calls"
    cp ops/local-server.sh "$staging/ops/"
    install_release_for_test first nginx
    check_status ready nginx 192.0.2.7 2048 '' '' ''
    ln "$status" "$work/first"
    echo '127.0.0.1 10.1.2.3 100.64.1.1 169.254.1.2 192.168.0.1 172.16.0.1' \
        '::1 fe80::1 fd00::1 0.0.0.0 224.0.0.1 not-an-ip' >"$work/addresses"
    echo 'MemTotal: 4194304 kB' >"$work/meminfo"
    install_release_for_test new nginx
    check_status ready nginx '' 4096 '' '' ''
    grep -Fq '192.0.2.7' "$work/first"
    echo '192.168.0.1 2001:db8::7' >"$work/addresses"
    touch "$work/full"
    if bash "$work/lib/sokmo-update/current/local-server.sh" initialize nginx; then die "ignored a failed sync"; fi
    rm "$work/full"
    [[ ! -e $status.new ]]
    check_status ready nginx '' 4096 '' '' ''
    install_release_for_test new nginx
    check_status ready nginx 2001:db8::7 4096 '' '' ''
    cp "$status" "$work/initial"
)
echo "ok: only supported releases announce setup, and a failed refresh keeps the previous report"
here=$work/lib/sokmo-update/current
for file in local-server.sh provision/{03-sokmo-user.sh,08-agent.sh,sokmo-archive-keyring.asc}; do
    cmp "ops/$file" "$here/$file"
done
for line in ListenStream=/run/sokmo-local-server.sock SocketUser=root SocketGroup=sokmo-panel SocketMode=0660 Accept=yes MaxConnections=1; do
    grep -Fxq "$line" "$work/units/sokmo-local-server.socket"
done
grep -Fq 'sokmo-local-server' "$work/needrestart/conf.d/51-sokmo-update.conf"
grep -Fxq 'restart sokmo-local-server.socket' "$work/calls"
grep -Fxq 'enable sokmo-local-server.socket sokmo-local-server-boot.service' "$work/calls"
for pair in '@:request' '-run:run' '-boot:finish'; do
    grep -Fxq "ExecStart=/bin/bash $here/local-server.sh ${pair#*:}" "$work/units/sokmo-local-server${pair%:*}.service"
done
grep -Fxq "ExecStopPost=/bin/bash $here/local-server.sh finish" "$work/units/sokmo-local-server-run.service"
if command -v systemd-analyze >/dev/null; then
    systemd-analyze verify --recursive-errors=no "$work/units"/sokmo-local-server{.socket,-run.service,-boot.service} \
        "$work/units/sokmo-local-server@.service:sokmo-local-server@1.service"
fi
echo "ok: the socket and scripts arrive with the updater"

sed -e "s|/etc/ssh/sokmo/authorized_keys/sokmo|$work/key|g; s|/etc/ssh/ssh_host_ed25519_key.pub|$work/host|g" \
    -e "s|/etc/systemd/system|$work/units|g" \
    ops/local-server.sh >"$here/local-server.sh"
touch "$work/units/sokmo-web.service"
cat >"$work/bin/fake" <<'FAKE'
#!/bin/bash
set -eu
case ${0##*/} in
    flock)
        # Hold a real lock on the passed descriptor even on macOS.
        python3 -I -c '
import fcntl, sys
try:
    fcntl.flock(int(sys.argv[1]), fcntl.LOCK_EX | fcntl.LOCK_NB)
except BlockingIOError:
    sys.exit(1)' "$2" ;;
    stat) [[ ! -e $ROOT/unsafe ]] && echo 0:644 || echo 0:666 ;;
    systemd-notify)
        if flock -n 8 8>"$ROOT/state/lock"; then exit 1; fi
        cp "$ROOT/report/status.json" "$ROOT/report/ready" ;;
    systemctl)
        case "$*" in
            'start sokmo-local-server-run.service')
                exec 2>>"$ROOT/journal"
                rm -f "$ROOT/report/ready"
                bash "$ROOT/lib/sokmo-update/current/local-server.sh" run </dev/null >>"$ROOT/journal" 2>&1 || :
                [[ -f $ROOT/report/ready ]] ;;
            'is-active --quiet ssh.socket') [[ -e $ROOT/socket ]] ;;
            'show -p Listen --value ssh.socket') echo '[::]:2202 (Stream) 192.0.2.1:22 (Stream)' ;;
            *) exit 1 ;;
        esac ;;
    ss) echo 'LISTEN 0 128 0.0.0.0:2222 0.0.0.0:* users:(("sshd",pid=2,fd=3))' ;;
    ssh-keyscan)
        [[ " $* " != *" -p 22 "* ]] || touch "$ROOT/wrong-address"
        [[ ! -e $ROOT/no-ssh && ${!#} == 127.0.0.1 ]] || exit 1
        port=2222
        if [[ -e $ROOT/socket ]]; then port=2202; fi
        [[ " $* " == *" -p $port "* ]] || exit 1
        echo "# 127.0.0.1:$port SSH-2.0-OpenSSH_10.2p1"
        echo "[127.0.0.1]:$port $(cat "$ROOT/host")" ;;
    runuser)
        [[ $* == '-u sokmo -- sudo -n /usr/sbin/sokmo-agent version' && -f $ROOT/works ]] || exit 1
        echo 'sokmo-agent 0.23.0 protocol 1 configured' ;;
    dpkg) [[ $2 == 0.23.0 && $4 == 0.23.0 ]] ;;
esac
FAKE
chmod +x "$work/bin/fake"
for tool in flock stat systemd-notify systemctl ss ssh-keyscan runuser dpkg; do ln -s fake "$work/bin/$tool"; done
export PATH="$work/bin:$PATH"
for step_file in ops/provision/0*.sh; do
    cat >"$here/provision/${step_file##*/}" <<'STEP'
set -eu
base=$(cd "$(dirname "$0")/../../../.." && pwd)
echo "${0##*/}" >>"$base/order"
env | sed -n 's/^\(SOKMO_[A-Z_]*\)=.*/\1/p' | sort >"$base/${0##*/}.env"
[[ ${0##*/} == 08-agent.sh ]] || exit 0
[[ $SOKMO_AGENT_KEY == "$(cat "$base/expected")" && $SOKMO_SERVER_ROLE == app_database &&
    $SOKMO_APT_KEY == "$(cat "$(dirname "$0")/sokmo-archive-keyring.asc")" &&
    $SOKMO_WEB_SERVER == "$(cat "$base/state/web-server" 2>/dev/null || echo caddy)" &&
    $SOKMO_MIN_AGENT_VERSION == 0.23.0 ]]
echo "restrict $SOKMO_AGENT_KEY" >"$base/key"
if [[ -e $base/cut ]]; then kill -KILL "$PPID"; exit 1; fi
if [[ -e $base/old ]]; then
    echo 'private output' >&2
    echo '[err] 08-agent: line 9: "private output" exited with 1' >&2
    echo '[err] This server needs sokmo-agent 0.23.0 or later. Try again later.' >&2
    exit 3
fi
[[ -e $base/unconfirmed ]] || touch "$base/works"
STEP
done

export SOKMO_REPLACE_KEY=unused SOKMO_IMPORTS=unused SOKMO_WEB_SERVER=caddy
service() { bash "$here/local-server.sh" "$@"; }
answer() {
    local got
    got=$(printf '%s\n' "$2" | service request)
    [[ $got == "$1" ]] || die "expected $1, got $got"
}
update_keeps_status() {
    ln "$status" "$work/before"
    install_release_for_test new nginx >/dev/null
    [[ $status -ef $work/before ]] || die 'update replaced the setup report'
    rm "$work/before"
}
echo "$key" >"$work/expected"
echo "ssh-ed25519 $blob" >"$work/host"
answer 'refused format' "$key"$'\nsecond'
answer 'refused format' "$(printf '%0301d' 0)"
answer 'refused format' "restrict $key"
answer 'refused format' "${key/ed25519/rsa}"
answer 'refused format' "${key%@*}@------------------------------------"
[[ $(printf '%s\0\n' "$key" | service request) == 'refused format' ]]
[[ $(printf '%s' "$key" | service request) == 'refused format' ]]
answer 'refused key' "ssh-ed25519 $blob ${key##* }"
answer 'refused setup' "$key"
printf 'domain=panel.example.com\nemail=\nversion=v0.3.0\n' >"$work/state/settings"
echo nginx >"$work/state/web-server"
exec 8>"$work/state/lock"
flock -n 8
answer 'refused busy' "$key"
exec 8>&-
echo "restrict $key" >"$work/key"
touch "$work/unsafe"
answer 'refused key' "$key"
rm "$work/unsafe"
echo "restrict ${key/01234567/11234567}" >"$work/key"
answer 'refused key' "$key"
[[ ! -e $work/order ]]
cmp "$work/initial" "$status"
rm "$work/key"
echo "ok: only a complete, valid first key can start work"

touch "$work/cut"
answer accepted "$key"
[[ $(<"$work/key") == "restrict $key" ]]
status=$work/report/ready check_status running nginx 2001:db8::7 4096 03-sokmo-user '' ''
check_status running nginx 2001:db8::7 4096 08-agent '' ''
update_keeps_status
echo 66666666-7777-8888-9999-000000000000 >"$work/boot_id"
echo '10.1.2.3' >"$work/addresses"
service finish
check_status failed nginx 2001:db8::7 4096 08-agent interrupted ''
update_keeps_status
boot=$(<"$work/boot_id")
flock -n 8 8>"$work/state/lock"
rm "$work/cut"
touch "$work/old"
answer accepted "$key"
check_status failed nginx '' 4096 08-agent provision ''
grep -Fq '0.23.0 or later' "$work/report/log"
if grep -Fq 'private output' "$work/report/log"; then die "raw output reached the panel"; fi
rm "$work/old"
touch "$work/unconfirmed"
answer accepted "$key"
check_status failed nginx '' 4096 agent agent_unconfirmed ''
rm "$work/unconfirmed"
touch "$work/no-ssh"
answer accepted "$key"
check_status failed nginx '' 4096 ssh ssh_unverified ''
grep -Fq '127.0.0.1' "$work/report/log"
rm "$work/no-ssh"
echo '192.0.2.8' >"$work/addresses"
touch "$work/socket"
answer accepted "$key"
service finish
answer "done" "$key"
[[ ! -e $work/wrong-address ]]
check_status 'done' nginx 192.0.2.8 4096 ssh '' 2202
update_keeps_status
[[ ! -s $work/03-sokmo-user.sh.env ]]
printf '%s\n' SOKMO_{AGENT_KEY,APT_KEY,MIN_AGENT_VERSION,SERVER_ROLE,WEB_SERVER} | diff -u - "$work/08-agent.sh.env"
for _ in 1 2 3 4 5; do printf '%s\n' 03-sokmo-user.sh 08-agent.sh; done | diff -u - "$work/order"
rm "$work/works" "$work/state/web-server" "$work/socket"
answer accepted "$key"
check_status 'done' caddy 192.0.2.8 4096 ssh '' 2222
echo "ok: retries, boot recovery, agent health and both kinds of SSH listener"
