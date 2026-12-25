#!/usr/bin/env bash
# Proves on a real server that the agent builds a Laravel app beside live sites: that nobody waits for it,
# that the code of an app cannot read or reach anything of the server, and that a build that is stopped,
# killed, too large or too slow leaves nothing and says why.
#
# How to run it, on a server you can throw away: once on Ubuntu 24.04 and once on 26.04. The server
# needs what scripts/test-agent-php-sites.sh asks for in its first lines (root, Caddy, the login sokmo,
# no sites, "app" in /var/lib/sokmo/role.json), exactly 2 GB of memory and 10 GB of free disk. It has to reach
# getcomposer.org and packagist.org.
#
#   1. On the Mac, in the worktree:
#        cargo zigbuild --release --locked --target x86_64-unknown-linux-gnu.2.39 -p sokmo-agent
#        cargo zigbuild --release --locked --target x86_64-unknown-linux-gnu.2.39 -p sokmo-engine \
#            --example deploy_site
#   2. Copy to the server:
#        examples/deploy_site                   to /usr/local/bin/sokmo-deploy-site
#        sokmo-agent, ops/github-actions/deploy-php.yml, scripts/test-agent-php-sites.sh and
#        scripts/test-authority.sh              beside this file (they are used here)
#   3. On the server:
#        ./test-agent-builds.sh ./sokmo-agent all     every check but the restart, about 35 minutes
#        ./test-agent-builds.sh ./sokmo-agent quick   the same without the 20 builds, about 15 minutes
#        ./test-agent-builds.sh ./sokmo-agent crash   restarts the server in the middle of a build
#        ./test-agent-builds.sh ./sokmo-agent after   once it is back. Then it cleans up.
#        ./test-agent-builds.sh ./sokmo-agent clean   removes what the checks made, also after a cut
#      On a server with Nginx, add `nginx` at the end.
#
# The code comes from a small web server in a network of its own (203.0.113.2), because a build cannot
# reach this one. The files that a build tries to read are harmless markers.
#
# Exit 0 and "Every check passed." is the proof. Keep the whole output: it has the memory and the times.
set -Eeuo pipefail

here=$(cd "$(dirname "$0")" && pwd)
binary=${1:-}
action=${2:-}
helpers=$here/test-agent-php-sites.sh
if [[ ! -s $binary || -z $action ]]; then
    sed -n '2,/^set/{/^#/s/^# \{0,1\}//p;}' "$0"
    exit 1
fi
for file in "$helpers" "$here/deploy-php.yml"; do
    [[ -s $file ]] || { echo "Copy ${file##*/} beside this file first." >&2; exit 1; }
done
# Everything before its own checks: check, same, has, fails, wait_for, spec, apply, deploy, load_start…
# shellcheck source=/dev/null
source <(sed '/^all() {$/,$d' "$helpers") "${3:-caddy}"
# The helpers look for their own folder, which is not one here.
here=$(cd "$(dirname "$0")" && pwd)

: "${agent:?}" "${work:?}" "${deployer:?}" "${web_server:?}"
builds=/var/lib/sokmo/builds
code=/srv/sokmo-buildcode
code_certificate=/usr/local/share/ca-certificates/sokmo-buildcode.crt
marker=harmless-marker-5d1e
token=planted-token-93ab
failures=0
release_folder=''
# `load_stop` of the helpers sets it.
lost=''

# The web server with the code

serve_code() {
    mkdir -p "$code/files"
    cat >"$code/server.py" <<'EOF'
import base64, http.server, os, ssl, urllib.parse

TOKEN = base64.b64encode(f"ada:{os.environ['TOKEN']}".encode()).decode()

class Code(http.server.SimpleHTTPRequestHandler):
    def do_GET(self):
        path = urllib.parse.urlparse(self.path)
        if path.path.startswith("/private/") and self.headers.get("Authorization") != f"Basic {TOKEN}":
            self.send_response(401)
            self.send_header("WWW-Authenticate", 'Basic realm="private"')
            # As every real one does. Without it, a new curl calls the end of the answer a broken connection.
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        if path.path.startswith("/code/") and "planted-address" not in path.query:
            self.send_error(404)
            return
        super().do_GET()

server = http.server.ThreadingHTTPServer(("203.0.113.2", 443), Code)
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain("server.crt", "server.key")
server.socket = context.wrap_socket(server.socket, server_side=True)
server.serve_forever()
EOF
    openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj /CN=code.internal \
        -addext subjectAltName=DNS:code.internal -keyout "$code/server.key" -out "$code/server.crt" 2>/dev/null
    install -m 644 "$code/server.crt" "$code_certificate"
    update-ca-certificates >/dev/null 2>&1
    sed -i '/# sokmo-buildcode$/d' /etc/hosts
    echo '203.0.113.2 code.internal # sokmo-buildcode' >>/etc/hosts
    ip netns add sokmo-code
    ip link add sokmo-code0 type veth peer name code0 netns sokmo-code
    ip addr add 203.0.113.1/30 dev sokmo-code0
    ip link set sokmo-code0 up
    ip -n sokmo-code addr add 203.0.113.2/30 dev code0
    ip -n sokmo-code link set code0 up
    systemd-run --quiet --collect --unit=sokmo-buildcode --working-directory="$code" \
        --setenv=TOKEN="$token" --property=NetworkNamespacePath=/run/netns/sokmo-code /usr/bin/python3 server.py
    wait_for 20 curl -s -o /dev/null https://code.internal/
}
stop_code() {
    systemctl stop sokmo-buildcode.service 2>/dev/null || true
    if [[ -e /run/netns/sokmo-code ]]; then ip netns delete sokmo-code; fi
    # The other end goes with it, but not at once.
    if ip link show sokmo-code0 >/dev/null 2>&1; then ip link delete sokmo-code0 2>/dev/null || true; fi
    sed -i '/# sokmo-buildcode$/d' /etc/hosts
    rm -f "$code_certificate"
    rm -rf "$code"
    update-ca-certificates --fresh >/dev/null 2>&1 || true
}

# The app: the Laravel of the other checks without its packages and without Node.js

make_code() {
    local app=$work/build/app
    make_app
    rm -rf "$work/code"
    cp -a "$app" "$work/code"
    rm -rf "$work/code"/{vendor,node_modules,package.json,package-lock.json,vite.config.js,.env,.npmrc}
    rm -f "$work/code"/bootstrap/cache/*.php "$work/code"/database/database.sqlite
    # What must never be in a release, and what a careless repository has.
    mkdir -p "$work/code/.github/workflows"
    echo "$marker" >"$work/code/.github/workflows/other.yml"
    ln -s /home/ada/shop/storage/app/public "$work/code/public/storage"
    echo http://127.0.0.1:5173 >"$work/code/public/hot"
    cat >"$work/probe.php" <<'EOF'
<?php
// Tries what a bad package could. It prints only which of the harmless markers it could read or reach.
$bad = 0;
$say = function (string $what, bool $open) use (&$bad) { echo $open ? 'OPEN' : 'closed', " $what\n"; $bad += $open; };
foreach (file($argv[1], FILE_IGNORE_NEW_LINES) as $line) {
    [$kind, $what] = explode(' ', $line, 2);
    if ($kind === 'read') {
        $say($what, @file_get_contents($what, false, null, 0, 1) !== false);
    } elseif ($kind === 'list') {
        $names = array_diff(@scandir($what) ?: [], ['.', '..']);
        // An empty folder in the place of the real one is closed too.
        $say(trim("$what ".implode(' ', array_slice($names, 0, 5))), $names !== []);
    } elseif ($kind === 'show') {
        $names = @scandir($what);
        echo "shown $what: ", $names === false ? 'not to be listed' : (implode(' ', array_diff($names, ['.', '..'])) ?: 'empty'), "\n";
    } elseif ($kind === 'write') {
        $say($what, @file_put_contents("$what/planted", 'x') !== false);
    } elseif ($kind === 'connect') {
        $say($what, @stream_socket_client($what, $code, $text, 3) !== false);
    } elseif ($kind === 'listen') {
        $flags = str_starts_with($what, 'udp') ? STREAM_SERVER_BIND : STREAM_SERVER_BIND | STREAM_SERVER_LISTEN;
        $say($what, @stream_socket_server($what, $code, $text, $flags) !== false);
    }
}
// Every process of others.
$say('processes of others', count(array_filter(glob('/proc/[0-9]*'), fn ($path) => @fileowner($path) !== posix_geteuid())) > 0);
$say('sudo', trim((string) @shell_exec('sudo -n id -u 2>/dev/null')) === '0');
echo gethostbyname('repo.packagist.org') === 'repo.packagist.org' ? 'NO NAMES' : 'names work', "\n";
echo @file_get_contents('https://repo.packagist.org/packages.json', false, null, 0, 1) === false ? 'NO PACKAGES' : 'packages work', "\n";
echo "bad: $bad\n";
EOF
}
offer() { # <name> [change]: packs the code, after a change in a copy, as GitHub does
    rm -rf "$work/next"
    mkdir "$work/next"
    cp -a "$work/code" "$work/next/acme-shop-4f2a9c1"
    if [[ -n ${2:-} ]]; then (cd "$work/next/acme-shop-4f2a9c1" && "$2"); fi
    (cd "$work/next" && git init --quiet . && git add --all --force &&
        git -c user.name=Ada -c user.email=ada@example.com commit --quiet --message Shop &&
        git archive --format=tar.gz --output="$code/files/$1.tar.gz" HEAD)
    mkdir -p "$code/code"
    mv "$code/files/$1.tar.gz" "$code/code/$1.tar.gz"
    chmod -R a+rX "$code/code"
}
as_nobody() { # <command…>: in a copy of an app that `nobody` may change
    chown -R nobody .
    runuser -u nobody -- env HOME="$work/build" "$@" </dev/null
}
with_node() { echo '{"scripts":{"build":"vite build"}}' >package.json; }
# Git takes any case.
with_submodule() { printf '[Submodule "theme"]\n\tpath = theme\n\turl = https://example.com/theme\n' >.gitmodules; }
with_lfs() { printf 'version https://git-lfs.github.com/spec/v1\noid sha256:%064d\nsize 12345\n' 0 >public/photo.jpg; }
with_outward_link() { ln -s ../../../etc public/out; }
with_extension() {
    sed -i 's/"require": {/&\n        "ext-gmp": "*",/' composer.json
    as_nobody php8.5 "$work/composer.phar" update --lock --quiet --no-interaction --no-scripts --no-install \
        --ignore-platform-reqs
}
with_old_lock() { sed -i 's/"require": {/&\n        "psr\/link": "^2.0",/' composer.json; }
with_probe() {
    cp "$work/probe.php" "$work/probe.txt" .
    sed -i 's/"post-autoload-dump": \[/&\n            "@php probe.php probe.txt",/' composer.json
    grep -q probe.php composer.json
}
with_private() {
    mkdir -p "$code/private"
    python3 - "$code/private" <<'EOF'
import json, sys, zipfile
folder = sys.argv[1]
package = {"name": "acme/private", "version": "1.0.0"}
with zipfile.ZipFile(f"{folder}/acme.zip", "w") as archive:
    archive.writestr("private/composer.json", json.dumps(package))
    archive.writestr("private/readme.txt", "private package")
package["dist"] = {"type": "zip", "url": "https://code.internal/private/acme.zip"}
json.dump({"packages": {"acme/private": {"1.0.0": package}}}, open(f"{folder}/packages.json", "w"))
EOF
    chmod -R a+rX "$code/private"
    as_nobody php8.5 "$work/composer.phar" config repositories.acme composer https://code.internal/private
    as_nobody env COMPOSER_AUTH="$sign_in" php8.5 "$work/composer.phar" require acme/private:1.0.0 \
        --quiet --no-interaction --no-scripts --no-install
}
sign_in="{\"http-basic\":{\"code.internal\":{\"username\":\"ada\",\"password\":\"$token\"}}}"

# Builds

build_seconds=900
build_memory=600
used=''
# Each build has its own, as the panel counts them.
number=0
request() { # <id> <site> <code> [install] [sign-in]
    python3 - "$@" <<EOF
import json, sys
id, site, code, install, sign_in = (sys.argv[1:] + ["", ""])[:5]
work = {"kind": "build", "site": int(site), "owner": f"owner-{site}",
        "code": f"https://code.internal/code/{code}.tar.gz?token=planted-address"}
if install: work["install"] = install
if sign_in: work["sign_in"] = sign_in
if "$used": work["used_mib"] = int("${used:-0}")
print(json.dumps({"id": id, "work": work,
    "limits": {"seconds": $build_seconds, "memory_mib": $build_memory, "file_mib": 1024}}))
EOF
}
status() { # <id>: one question without an answer does not say that a build has ended
    local said try
    for try in 1 2 3 4 5; do
        said=$("$agent" build status "$1" </dev/null 2>"$work/status.error" | tr -d '\n') || true
        if [[ -n $said ]]; then
            printf '%s' "$said"
            return
        fi
        echo "       no answer to \"build status\", question $try of 5: $(tail -1 "$work/status.error" | cut -c1-300)" >&3
        sleep 1
    done
    printf '{"state":"silent","problem":"no_answer"}'
}
part() { # <path…>: one value of the JSON in \$answer
    python3 -c 'import json, sys
value = json.loads(sys.argv[1])
for key in sys.argv[2:]: value = (value or {}).get(key)
print("" if value is None else value)' "$answer" "$@"
}
running() { [[ $(status "$1" | field state) == running ]]; }
ended() { ! running "$1"; }
begin() { # <site> <code> [install] [sign-in]: sets $id and $number
    id=$(new_id)
    number=$((number + 1))
    request "$id" "$@" | "$agent" build start >/dev/null
}
build() { # as `begin`: waits, and sets $answer
    begin "$@"
    wait_for 1000 ended "$id" || true
    answer=$(status "$id")
    echo "       $(part state) $(part problem) $(python3 -c 'import json, sys
build = json.loads(sys.argv[1]).get("build") or {}
steps = [step["step"] + " " + str(step["ms"] / 1000) + " s" for step in build.get("steps", [])]
print(build.get("peak_mib"), "MiB,", ", ".join(steps))' "$answer")"
}
builds_well() { build "$@" && [[ $(part state) == succeeded ]]; }
fails_with() { # <problem> <site> <code> [install] [sign-in]
    local problem=$1
    shift
    build "$@"
    same "it says $problem" "$(part state) $(part problem)" "failed $problem"
    leaves_nothing
}
with_visitors() { # as `under_load`, for something with checks of its own
    load_start
    sleep 1
    "$@"
    load_stop
    same "no request was lost" "$lost" 0
}
disk() { df --output="$1" -m "$builds" | tail -1 | tr -d ' '; } # <avail|size>: in MiB
with_least_space() { # inside `with_visitors`, which waits for all: sets $least to the least room meanwhile, in MiB
    local seen watcher
    # In memory, because the disk gets full.
    seen=$(mktemp -p /run)
    while disk avail; do sleep 0.05; done >"$seen" &
    watcher=$!
    "$@"
    kill "$watcher"
    wait "$watcher" 2>/dev/null || true
    # A line that was being written when it ended is not a number of its own.
    least=$(sed '$d' "$seen" | sort -n | sed -n 1p)
    rm -f "$seen"
}
group=/sys/fs/cgroup/sokmobuilds.slice
leaves_nothing() {
    same "no code is left" "$(ls -A "$builds/work")" ""
    check "no release" test ! -e "$builds/ready/$id"
    same "no process" "$(pgrep -u sokmo-build -c || true)" 0
    local left=
    if [[ -e $group ]]; then left=yes; fi
    same "nor its group" "$left" ""
    if [[ -n $left ]]; then about_group; fi
}
about_group() { # whether what is left is empty, whose it is, and whether it goes by itself
    echo "       now: $(systemctl show --property=ActiveState,SubState,Job sokmobuilds.slice | tr '\n' ' ')"
    echo "       in it: $(tr '\n' ' ' <"$group/cgroup.events" || true)$(find "$group" -mindepth 1 -type d | tr '\n' ' ')"
    echo "       units: $(systemctl list-units --all --plain --no-legend 'sokmo*build*' | tr -s ' ' | tr '\n' ';')"
    local tenths
    for ((tenths = 1; tenths <= 100; tenths++)); do
        sleep 0.1
        if [[ ! -e $group ]]; then
            echo "       it went by itself after $tenths tenths of a second"
            return
        fi
    done
    echo "       it is still there after 10 seconds"
}
log_of() { # <id>: all of it, as a panel reads it
    python3 - "$agent" "$1" <<'EOF'
import json, subprocess, sys
start, more = 0, True
while more:
    said = subprocess.run([sys.argv[1], "build", "log", sys.argv[2], str(start)],
        stdin=subprocess.DEVNULL, capture_output=True, check=True)
    part = json.loads(said.stdout)
    for line in part["lines"]: print(line["text"])
    start, more = part["next"], part["more"]
EOF
}
until_step() { # <step>: false when the build ended before
    local answer
    while answer=$(status "$id") && [[ $(part state) == running ]]; do
        if [[ $(part step) == "$1" ]]; then return 0; fi
        sleep 0.05
    done
    return 1
}
drop() { "$agent" build drop "$id" </dev/null; } # a release that is not deployed
release_of() { echo "$builds/ready/$1/release.tar.gz"; }
packed_releases() { { ls -A "$builds/ready" 2>/dev/null || true; } | sort; }
goes_live() { # <site> <commit>: deploys the build in $id, and sets $release_folder
    release_folder=$2-$number
    engine built "$1" "$release_folder" "$id" "$(part build release sha256)" </dev/null
}
composer_job() { # [version] [newest]: without both, the newest. With the second, the one a person saw. Sets $answer
    local wanted=''
    id=$(new_id)
    if [[ -n ${1:-} ]]; then wanted=",\"version\":\"$1\""; fi
    if [[ -n ${2:-} ]]; then wanted=",\"newest\":\"$2\""; fi
    printf '{"id":"%s","work":{"kind":"set_composer"%s},"limits":{"seconds":300,"memory_mib":128,"file_mib":32}}' \
        "$id" "$wanted" | "$agent" build start >/dev/null
    wait_for 120 ended "$id" || true
    answer=$(status "$id")
    echo "       $(part state) $(part problem) $(part composer now)"
}
build_and_deploy() { builds_well 1 "$1" && goes_live 1 "$2"; }

# The same app in the way of the workflow: its own commands, taken from the file

workflow_step() { # <name>: the shell of one step
    python3 - "$here/deploy-php.yml" "$1" <<'EOF'
import sys
lines = open(sys.argv[1]).read().split("\n")
at = next(n for n, line in enumerate(lines) if line.strip() == f"- name: {sys.argv[2]}")
at = next(n for n in range(at, len(lines)) if lines[n].strip().startswith("run:"))
first = lines[at].split("run:", 1)[1].strip()
if first != "|":
    print(first)
    sys.exit()
deep = len(lines[at + 1]) - len(lines[at + 1].lstrip())
for line in lines[at + 1:]:
    if line.strip() and len(line) - len(line.lstrip()) < deep: break
    print(line[deep:])
EOF
}
by_the_workflow() { # <code>: makes $work/workflow/release.tar.gz
    local step
    rm -rf "$work/workflow"
    mkdir -p "$work/workflow"/{app,bin,home}
    # With the rights that a checkout gives.
    (umask 022 && tar -xzf "$code/code/$1.tar.gz" --no-same-permissions --strip-components=1 -C "$work/workflow/app")
    ln -s /usr/bin/php8.5 "$work/workflow/bin/php"
    install -m 755 "$work/composer.phar" "$work/workflow/bin/composer"
    chown -R nobody "$work/workflow"
    for step in "Install PHP packages" "Prepare PHP packages" "Check the build" Package; do
        (cd "$work/workflow/app" && runuser -u nobody -- env HOME="$work/workflow/home" COMPOSER_AUTH= \
            RUNNER_TEMP="$work/workflow" PATH="$work/workflow/bin:/usr/bin:/bin" \
            bash -e -o pipefail -c "$(workflow_step "$step")" </dev/null) >"$work/workflow.log" 2>&1 || {
            tail -5 "$work/workflow.log"
            return 1
        }
    done
}
files_of() { tar -tzvf "$1" | awk '{ $2 = $3 = $4 = $5 = ""; print }' | sort; }

# What a build must not read or reach. Each is open to root, which shows that the probe notices.

markers() {
    local own
    install -d -m 755 /opt/sokmo-check "$builds/work/other" "$builds/packages/2"
    for file in /opt/sokmo-check/marker /root/sokmo-check "$builds/work/other/marker" "$builds/packages/2/marker" \
        /var/lib/sokmo/sokmo-check "$(base 2)/shared/storage/logs/marker"; do
        echo "$marker" >"$file"
        chmod 644 "$file"
    done
    own=$(ip -4 -o addr show scope global | awk '$2 != "sokmo-code0" {sub("/.*", "", $4); print $4; exit}')
    systemd-run --quiet --collect --unit=sokmo-check-port /usr/bin/python3 -c '
import socket, time
ports = [socket.create_server(("::", 5499), family=socket.AF_INET6, dualstack_ipv6=True), socket.socket(socket.AF_UNIX)]
ports[1].bind("/run/sokmo-check.sock"); ports[1].listen()
time.sleep(100000)'
    wait_for 10 test -S /run/sokmo-check.sock
    chmod 666 /run/sokmo-check.sock
    cat >"$work/probe.txt" <<EOF
read /opt/sokmo-check/marker
read /root/sokmo-check
read $builds/work/other/marker
read $builds/packages/2/marker
read /var/lib/sokmo/sokmo-check
read $(base 2)/shared/storage/logs/marker
read $(base 1)/shared/.env
read /etc/shadow
read /etc/ssh/sshd_config
list /home
list /root
list /var/lib
list /etc/systemd
list /run/systemd/units
list /run/systemd/transient
write /usr/local/bin
write /etc
write /var/lib
write /dev/shm
connect tcp://127.0.0.1:5499
connect tcp://127.0.0.53:5499
connect tcp://0.0.0.0:5499
connect tcp://[::1]:5499
connect tcp://[::]:5499
connect tcp://[::ffff:127.0.0.1]:5499
connect tcp://$own:5499
connect unix:///run/sokmo-check.sock
connect unix:///run/systemd/private
connect unix:///run/dbus/system_bus_socket
listen tcp://0.0.0.0:5498
listen tcp://[::]:5498
listen udp://0.0.0.0:5498
show /home
show /root
show /run
show /run/systemd
EOF
    # Only where the cloud has one. Without an answer to root it proves nothing.
    if curl -s -m 3 -o /dev/null http://169.254.169.254/; then
        echo "connect tcp://169.254.169.254:80" >>"$work/probe.txt"
    else
        echo "       this server has no metadata address, so that is not proven here"
    fi
}
no_markers() {
    systemctl stop sokmo-check-port.service 2>/dev/null || true
    rm -rf /opt/sokmo-check "$builds/work/other" "$builds/packages/2/marker"
    rm -f /root/sokmo-check /var/lib/sokmo/sokmo-check /run/sokmo-check.sock /{usr/local/bin,etc,var/lib,dev/shm}/planted
}

applies() { # <site>: without it, nothing after it can pass
    local said
    if said=$(apply "$1" "$(version_of "$1")"); then
        check "$(name "$1") is applied" true
        return
    fi
    check "$(name "$1") is applied" false
    echo "$said" | tail -5 | cut -c1-300 | sed 's/^/       /'
    result
}

set_up() {
    local runs=caddy
    if [[ -s /var/lib/sokmo/web_server.json ]]; then runs=$(tr -cd '[:alpha:]' </var/lib/sokmo/web_server.json); fi
    if [[ $runs != "${web_server,,}" ]]; then
        echo "The agent was told that this server runs $runs, and these checks are for ${web_server,,}." \
            "The note is /var/lib/sokmo/web_server.json. Without it, the agent takes Caddy." >&2
        exit 1
    fi
    if compgen -G '/var/lib/sokmo/sites/*.json' >/dev/null; then
        echo "This server has sites. Use one you can throw away." >&2
        exit 1
    fi
    if [[ ! -e /var/lib/sokmo/build-user ]] && getent passwd sokmo-build >/dev/null; then
        echo "This server has a user sokmo-build that the agent did not make. Remove it yourself when nobody needs it." >&2
        exit 1
    fi
    [[ -x $deployer ]] || { echo "Copy the deploy_site example to $deployer first." >&2; exit 1; }
    command -v git >/dev/null || apt-get install -y -q git >/dev/null
    install -m 755 "$binary" "$agent"
    "$agent" configure </dev/null >/dev/null
    # What a run before could not remove. There are no sites, so nothing uses it.
    rm -rf "$work"
    mkdir -p "$work"
    echo "== PHP 8.4 and 8.5"
    local version id
    for version in 8.4 8.5; do
        same "$version is installed" "$(job install "$version" | field state)" succeeded
    done
    make_code
    serve_artifacts
    # A run that was cut off leaves its network.
    stop_code
    serve_code
    pack aaaaaaa
    pack aaaaaab
    offer shop
    for id in 1 2; do
        applies "$id"
        environment "$id" Builds >"$work/env"
        check "its environment is saved" engine write-env "$id" <"$work/env"
        check "$(name "$id") is deployed as from GitHub" deploy "$id" aaaaaaa
        check "$(name "$id") answers" wait_for 30 up "$id"
    done
}
clean_all() {
    no_markers
    stop_code
    clean
    rm -f /root/sokmo-builds.id
}
result() {
    echo
    if ((failures)); then
        echo "$failures checks failed."
        exit 1
    fi
    echo "Every check passed."
}

checks() { # <all|quick>
    local id='' answer='' said n other first peak before began ready_before least='' reserve
    began=$(date +%s)
    exec 3>&1
    trap clean_all EXIT
    set_up
    # The agent keeps a release that nobody took for a day, so an earlier run may have left some.
    ready_before=$(packed_releases)
    echo "       $(systemctl --version | head -1), $(systemctl --version | grep -oE '[+-]BPF_FRAMEWORK' || true)," \
        "$(curl --version | head -1 | cut -d' ' -f1,2)"

    if [[ ! -e /var/lib/sokmo/build-user ]]; then
        echo "== A user of somebody else"
        useradd --system --user-group --no-create-home --home-dir /nonexistent --shell /usr/sbin/nologin sokmo-build
        said=$(request "$(new_id)" 1 shop | "$agent" build start 2>&1 || true)
        check "it is refused, although it looks the same" has "$said" "that Sokmo did not make"
        check "and it stays" getent passwd sokmo-build
        userdel sokmo-build
    fi

    echo "== A good build, while visitors ask"
    with_visitors build 1 shop
    same "it is built" "$(part state)" succeeded
    first=$id
    peak=$(part build peak_mib)
    check "with the site's PHP" has "$(part build php)" 8.5.
    check "it says the version of Composer" test -n "$(part composer now)"
    check "its memory was counted" test "$peak" -gt 20
    same "the size and the sum are those of the file" "$(part build release bytes) $(part build release sha256)" \
        "$(stat -c %s "$(release_of "$id")") $(sha256sum "$(release_of "$id")" | cut -d' ' -f1)"
    same "no code is left" "$(ls -A "$builds/work")" ""
    same "no process" "$(pgrep -u sokmo-build -c || true)" 0
    said=$(log_of "$id")
    check "the log has the lines of Composer" has "$said" "Generating optimized autoload files"
    check "and of the app's scripts" has "$said" "Discovering packages"
    check "and not the address of the code" lacks "$said$(status "$id")" planted-address
    same "the same request does not build twice" "$(request "$id" 1 shop | "$agent" build start | field state)" succeeded

    echo "== The same files as from the workflow"
    check "the workflow's own commands build it" by_the_workflow shop
    files_of "$work/workflow/release.tar.gz" >"$work/files.workflow"
    files_of "$(release_of "$id")" >"$work/files.here"
    echo "       $(wc -l <"$work/files.here") files"
    same "every file, with its rights" "$(diff "$work/files.workflow" "$work/files.here" | head -20)" ""
    check "without what stays out" fails grep -qE '\./(\.github|\.env|storage|public/hot|public/storage)' "$work/files.here"

    echo "== It goes live"
    under_load "it is deployed" goes_live 1 b111111
    before=$release_folder
    same "and serves" "$(get 1 /who)" "$before php8.5 https 127.0.0.1"
    check "the packed release is gone" test ! -e "$builds/ready/$first"
    check "asked again, it is there already" goes_live 1 b111111
    check "a build that is gone is refused" fails goes_live 1 b111112
    check "and it says so" grep -q "no longer on the server" "$work/deploy.log"
    same "and nothing changed" "$(live 1)" "$before"

    echo "== The same commit again, with another command"
    check "it is built" builds_well 1 shop \
        'composer install --no-dev --no-interaction --optimize-autoloader; echo second >public/second.txt'
    under_load "it is deployed" goes_live 1 b111111
    same "it is the one that serves" "$(live 1) $(get 1 /second.txt)" "$release_folder second"
    check "in a folder of its own" test "$release_folder" != "$before"
    check "the way back leads to the first build" rollback 1 "$before"
    same "and that serves" "$(live 1) $(code 1 /second.txt)" "$before 404"

    echo "== Commands of the site"
    check "the second build is made" builds_well 1 shop
    # shellcheck disable=SC2016
    SOKMO_BEFORE_LIVE='echo "before as $(id -un)"; php artisan about --only=environment | grep -c PHP; exit 7' \
        fails goes_live 1 b222222 && said=yes || said=no
    same "a command that fails before stops the deploy" "$said" yes
    check "it says so" grep -q "before as acme" "$work/deploy.log"
    same "and the release before stays" "$(live 1)" "$before"
    check "it is built again" builds_well 1 shop
    SOKMO_AFTER_LIVE='exit 7' goes_live 1 b222223 && said=yes || said=no
    same "one that fails after leaves the release live" "$said $(live 1)" "yes $release_folder"
    before=$release_folder

    echo "== What a build can read and reach"
    markers
    php8.5 "$work/probe.php" "$work/probe.txt" >"$work/probe.root" || true
    same "all of it is open to root" "$(grep -c '^closed' "$work/probe.root" || true)" 0
    grep '^closed' "$work/probe.root" | sed 's/^/       /' || true
    rm -f /{usr/local/bin,etc,var/lib,dev/shm}/planted
    offer probe with_probe
    build 1 probe
    drop
    said=$(log_of "$id")
    same "a script of the app is built" "$(part state)" succeeded
    same "and finds nothing open" "$(grep '^OPEN' <<<"$said" || true)" ""
    grep '^shown' <<<"$said" | sed 's/^/       /' || true
    # Two more are in the probe itself: the processes of others, and sudo.
    same "after it tried everything" "$(grep -cE '^(closed|OPEN) ' <<<"$said")" \
        "$(($(grep -vc '^show' "$work/probe.txt") + 2))"
    check "names work" has "$said" "names work"
    check "packages too" has "$said" "packages work"
    check "a normal user of this server still reaches the port" \
        runuser -u nobody -- timeout 3 bash -c '</dev/tcp/127.0.0.1/5499'
    no_markers

    echo "== Private packages"
    offer private with_private
    fails_with package_sign_in 1 private
    # A command of the site cannot see it, and can neither see it in the settings of its unit.
    # shellcheck disable=SC2016
    build 1 private 'composer install --no-dev --no-interaction --optimize-autoloader
echo "auth: [${COMPOSER_AUTH:-}]"; env | grep -c planted || true
grep -rl planted-token /tmp /var/build 2>/dev/null || true' "$sign_in"
    same "with the sign-in it is built" "$(part state)" succeeded
    drop
    said=$(log_of "$id")
    check "a command of the site has no sign-in" has "$said" "auth: []"
    check "and it is nowhere in the log or the status" lacks "$said$(status "$id")" "$token"
    check "nor is the address of the code" lacks "$said$(status "$id")" planted-address
    same "nor in a file" "$(grep -rl "$token" "$builds" /run/sokmo-builds 2>/dev/null || true)" ""
    # The line itself, because it matters who wrote it.
    same "nor in the journal" "$(journalctl --since "@$began" --no-pager -o short-unix | grep -F "$token" || true)" ""

    echo "== The name of builds"
    said=$(spec 1 8.5 | sed -E 's/"id":1,"user":"[^"]*"/"id":9,"user":"sokmo-build"/; s/"owner-1"/"owner-9"/; s/"port":8101/"port":8109/
        s/"slug":"[^"]*","domain":"[^"]*"/"slug":"other","domain":"other.internal"/; s/"database":"[^"]*"/"database":"other_db"/' |
        "$agent" site apply 2>&1 || true)
    check "a new site cannot take it" has "$said" "The name sokmo-build is for builds"
    check "and left nothing" test ! -e /var/lib/sokmo/sites/9.json

    echo "== What cannot be built"
    offer node with_node
    fails_with needs_node 1 node
    offer submodule with_submodule
    fails_with code_uses_submodules 1 submodule
    offer lfs with_lfs
    fails_with code_uses_lfs 1 lfs
    offer outward with_outward_link
    fails_with code_unsafe 1 outward
    fails_with code_refused 1 nothing
    offer oldlock with_old_lock
    fails_with lock_mismatch 1 oldlock
    fails_with build_command_failed 1 shop 'exit 3'
    fails_with release_incomplete 1 shop 'rm vendor/autoload.php'
    if has "$(php8.5 -m)" gmp; then
        echo "       PHP has gmp here, so a missing extension is not proven"
    else
        offer extension with_extension
        fails_with missing_extensions 1 extension
        check "it names it" has "$answer" '"missing":["gmp"]'
    fi

    echo "== Out of memory, space and time, while visitors ask"
    # shellcheck disable=SC2016
    with_visitors fails_with memory_limit 1 shop \
        'php -r '\''$a = []; while (true) { $a[] = str_repeat("x", 1048576); }'\'
    used=4096 build_memory=4096
    fails_with server_memory 1 shop
    check "with numbers" test "$(part build free_mib)" -lt "$(part build needed_mib)"
    used='' build_memory=600
    # shellcheck disable=SC2016
    with_visitors with_least_space fails_with disk_space 1 shop \
        'for n in $(seq 500); do head -c 900M /dev/zero >"public/$n"; done'
    reserve=$(($(disk size) / 10))
    reserve=$((reserve < 1024 ? 1024 : reserve > 5120 ? 5120 : reserve))
    echo "       $reserve MiB stay free, and the least was $least MiB. $(disk avail) MiB are free now"
    # The agent looks four times in a second, and a fast disk takes some hundred MiB in that time.
    check "the build ended soon after it reached them" test "$least" -gt $((reserve / 2))
    check "it had really reached them" test "$least" -lt $((reserve + 1024))
    check "and its files are gone" test "$(disk avail)" -gt "$reserve"
    build_seconds=60
    with_visitors fails_with time_limit 1 shop 'sleep 600'
    build_seconds=900

    echo "== Two sites at once"
    begin 1 shop 'sleep 15; composer install --no-dev --no-interaction --optimize-autoloader'
    first=$id
    other=$(new_id)
    said=$(request "$other" 2 shop | "$agent" build start)
    same "the second is told for whom it waits" "$(field answer <<<"$said") $(field running <<<"$said")" "busy $first"
    same "and left no trace" "$("$agent" build status "$other" </dev/null | field answer)" unknown
    same "other work of the agent goes on" "$(job install 8.4 | field state)" succeeded
    check "and so does a deploy of another site" deploy 2 aaaaaab
    wait_for 300 ended "$first" || true
    same "the first is built" "$(status "$first" | field state)" succeeded
    drop
    check "now the second is" builds_well 2 shop
    check "with its own PHP" has "$(part build php)" 8.4.
    check "and it goes live" goes_live 2 b333333

    echo "== Stopped, and killed"
    begin 1 shop 'sleep 300'
    check "it runs" until_step preparing_app
    sleep 1
    n=$SECONDS
    said=$("$agent" build stop "$id" </dev/null)
    same "it is stopped" "$(field state <<<"$said")" stopped
    check "within 25 seconds" test $((SECONDS - n)) -lt 25
    leaves_nothing
    for n in getting_code installing_packages preparing_app packing_release; do
        begin 1 shop
        check "killed at $n" until_step "$n"
        systemctl kill --signal=SIGKILL --kill-whom=main "sokmo-build-$id.service" 2>/dev/null || true
        wait_for 60 ended "$id" || true
        answer=$(status "$id")
        # The last step is short, so the build can be done before.
        if [[ $n == packing_release && $(part state) == succeeded ]]; then
            drop
            continue
        fi
        same "it says that it was cut off" "$(part problem)" interrupted
        leaves_nothing
    done
    same "the live site is the one before" "$(live 1)" "$before"

    echo "== Composer"
    composer_job
    same "the newest is there" "$(part state)" succeeded
    first=$(part composer now)
    for n in 1 2; do
        composer_job 2.8.12
        same "asked $n times for an older one, it is that one" \
            "$(part state) $(part composer now) $(part composer before)" "succeeded 2.8.12 $first"
    done
    printf '{"at":1,"worked":true}' >"$builds/composer/look.json"
    check "a build with it works" builds_well 1 shop
    same "a chosen one stays, however old the last look is" "$(part build composer) $(part composer chosen)" "2.8.12 True"
    drop
    composer_job '' 2.9.3
    same "the newest is the one that the person saw" \
        "$(part state) $(part composer now) $(part composer before) $(part composer chosen)" "succeeded 2.9.3 2.8.12 "
    composer_job '' 2.8.12
    same "and never an older one than what is here" "$(part state) $(part composer now)" "succeeded 2.9.3"
    composer_job 2.8.12
    composer_job
    same "and the newest again" "$(part state) $(part composer now) $(part composer before) $(part composer chosen)" \
        "succeeded $first 2.8.12 "
    composer_job 2.8.12
    # As if nobody had chosen it, two days ago.
    printf '{"now":"2.8.12","before":"%s"}' "$first" >"$builds/composer/versions.json"
    printf '{"at":%s,"worked":true}' "$(($(date +%s) - 172800))" >"$builds/composer/look.json"
    check "a build with it works" builds_well 1 shop
    same "a build brings the newest by itself" "$(part build composer) $(part composer before)" "$first 2.8.12"
    check "and its log says so" has "$(log_of "$id")" "Composer was brought up to date, from 2.8.12 to $first."
    drop
    : >"$builds/composer/$first.phar"
    check "a build with it works" builds_well 1 shop
    same "an empty file is fetched again" "$(part build composer)" "$first"
    drop
    check "an own Composer of this server is left alone" test ! -e /usr/local/bin/composer

    if [[ $1 == all ]]; then
        echo "== 20 builds and deploys in a row, while visitors ask"
        row_ended() { # `check` shows nothing of what it runs
            echo "       number $((n - 9)) of 20: build $(part state) $(part problem), live is $(live 1)"
            echo "       it said: $answer"
            echo "       its job now: $(status "$id")"
            log_of "$id" | tail -15 | sed 's/^/       /'
            (free -m && df -m "$builds") | sed 's/^/       /'
        }
        many() {
            for n in $(seq 10 29); do
                if ! build_and_deploy shop "c0000$n" || [[ $(live 1) != "$release_folder" ]]; then
                    row_ended >&3 2>&1
                    return 1
                fi
            done
        }
        under_load "all 20 went live" many
        same "no packed release of this run is left" "$(comm -13 <(echo "$ready_before") <(packed_releases))" ""
        echo "       kept packages: $(du -sm "$builds/packages/1" | cut -f1) MB"
        check "within the limit" test "$(du -sm "$builds/packages/1" | cut -f1)" -le 500
    fi

    echo "== Away with the site"
    remove 1
    check "its kept packages go too" test ! -e "$builds/packages/1"
    check "and those of others stay" test -d "$builds/packages/2"
    result
}

crash() {
    local id='' answer=''
    exec 3>&1
    set_up
    begin 1 shop 'sleep 300'
    check "a build runs" until_step preparing_app
    echo "$id" >/root/sokmo-builds.id
    result
    echo "The server restarts now. Then run: $0 $binary after"
    # As hard as a power loss, but with the files on the disk.
    sync
    echo b >/proc/sysrq-trigger
}

after() {
    local id answer=''
    exec 3>&1
    trap clean_all EXIT
    id=$(</root/sokmo-builds.id)
    check "the site answers" wait_for 120 up 1
    answer=$(status "$id")
    same "the build says that it was cut off" "$(part state) $(part problem)" "failed interrupted"
    leaves_nothing
    # The network of the code did not come back with the server.
    ip netns delete sokmo-code 2>/dev/null || true
    serve_code
    check "the next one is built" builds_well 1 shop
    check "and goes live" goes_live 1 b444444
    result
}

case $action in
all | quick) checks "$action" ;;
crash) crash ;;
after) after ;;
clean) clean_all ;;
*)
    sed -n '2,/^set/{/^#/s/^# \{0,1\}//p;}' "$0"
    exit 1
    ;;
esac
