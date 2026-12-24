#!/usr/bin/env bash
# Proves on a real server what the unit tests cannot about `security look`: that a healthy server has
# nothing to look at, that each weak spot is in the answer as soon as it is there and gone when it is put
# right, that no secret is ever in the answer, and how long a look takes and how much memory it needs.
#
# It opens a port, turns password sign-in on in the files of SSH (without a reload, so nobody can use it),
# lets PostgreSQL listen on every address behind the firewall and restarts it twice, and makes a user, a
# program and a site. So run it only on a server you can throw away. Needs root, Ubuntu 24.04 or 26.04 set
# up by Sokmo, and the sokmo-agent to test at /usr/sbin/sokmo-agent after `sokmo-agent configure`. Without
# "app" in /var/lib/sokmo/role.json it leaves the site out, and without PostgreSQL the database.
#
#   test-agent-security.sh all       every check, about 1 minute; puts everything back at the end
#   test-agent-security.sh record    keep what the programs of this server say in /root/sokmo-security-output,
#                                    for the unit tests: read it and change addresses and names before use
#   test-agent-security.sh clean     put everything back, also after a run that was cut off
set -Eeuo pipefail

agent=/usr/sbin/sokmo-agent
work=/var/tmp/sokmo-securitytest
output=/root/sokmo-security-output
ssh_file=/etc/ssh/sshd_config.d/00-0-sokmo-check.conf
sudo_file=/etc/sudoers.d/sokmo-check
unit=sokmo-check-port
person=sokmocheck
site=9468
site_user=safecheck
base=/home/$site_user/shop
port=18080
secret="never-shown-$$-$RANDOM"
failures=0
skipped=0
export LC_ALL=C.UTF-8

[[ $EUID == 0 ]] || { echo "Run as root." >&2; exit 1; }
cd / # The other users may not look into /root.

check() { # <what> <command…>
    local what=$1
    shift
    if "$@" >/dev/null 2>&1; then
        echo "[ok]   $what"
    else
        echo "[FAIL] $what"
        failures=$((failures + 1))
    fi
}
skip() {
    echo "[SKIP] $1"
    skipped=$((skipped + 1))
}
not() { ! "$@"; }
wait_for() { # <seconds> <command…>
    local end=$((SECONDS + $1))
    shift
    while ((SECONDS < end)); do
        if "$@" >/dev/null 2>&1; then return 0; fi
        sleep 0.2
    done
    return 1
}

# The answer

look() { "$agent" security look 0 "$@" </dev/null >"$work/answer" 2>"$work/errors"; }
says() { # <expression>: about the last answer, which is `s`
    [[ $(python3 -c 'import json, sys
s = json.load(open(sys.argv[1]))
OPEN = ("*", "0.0.0.0", "::")
DATABASES = ("postgres", "mysqld", "mariadbd")
def passwords(): return [u for u in s["sign_in"]["users"] if (u["password"] or u["keyboard"])
    and (u["root"] or "yes") == "yes" and not u["methods"]]
def listens(port): return [x for x in s["listeners"] if x["port"] == port and x["address"] in OPEN]
def databases(): return [x for x in s["listeners"] if x["program"] in DATABASES and x["address"] in OPEN]
def allows(port): return [r for r in s["firewall"]["rules"] if r["allow"] and not r["from"]
    and (not r["ports"] or r["ports"][0] <= port <= r["ports"][1])]
def rights(user): return [t for r in s["full_rights"] if r["user"] == user for t in r["through"]]
def site(id): return next((x for x in s["sites"] if x["id"] == id), None)
print(bool(eval(sys.argv[2])))' "$work/answer" "$1") == True ]]
}
now() { # <what> <expression>: a new look, and what it has to say
    look || true
    if says "$2" 2>/dev/null; then
        echo "[ok]   $1"
    else
        echo "[FAIL] $1"
        sed 's/^/       /' "$work/errors"
        failures=$((failures + 1))
    fi
}
hides() { ! grep -qF -- "$1" "$work/answer" "$work/errors"; } # <text>

serves_sites() { grep -qs '"app"' /var/lib/sokmo/role.json || grep -qs 'app_database' /var/lib/sokmo/role.json; }
postgres_here() { [[ $(systemctl show -p LoadState --value postgresql.service) == loaded ]] && command -v psql; }
sql() { runuser -u postgres -- psql -XAtqc "$1"; }

# Each weak spot, and the way back. Every way back is safe to run when there is nothing to put back.

no_passwords() { rm -f "$ssh_file"; }
no_port() {
    if grep -q "^$port/tcp" <<<"$(ufw status)"; then ufw delete allow "$port/tcp" >/dev/null; fi
    systemctl stop "$unit" 2>/dev/null || true
}
no_person() {
    rm -f "$sudo_file"
    if id "$person" >/dev/null 2>&1; then userdel "$person"; fi
}
no_database() {
    [[ -e $work/postgresql.auto.conf ]] || return 0
    cp -a "$work/postgresql.auto.conf" "$(<"$work/data")/postgresql.auto.conf"
    systemctl restart postgresql
    rm -f "$work/postgresql.auto.conf"
}
no_site() {
    [[ -e /var/lib/sokmo/sites/$site.json ]] || return 0
    "$agent" site remove "$site" </dev/null >/dev/null 2>&1 || echo "Could not remove site $site." >&2
}
put_back() {
    no_passwords
    no_port
    no_person
    no_database
    no_site
}

environment() { # <APP_DEBUG> <mode>
    (umask 077 && runuser -u "$site_user" -- tee "$base/shared/.env" >/dev/null) \
        <<<"APP_KEY=$secret"$'\n'"APP_DEBUG=$1"
    chmod "$2" "$base/shared/.env"
}
make_site() {
    local web=''
    if grep -qs nginx /var/lib/sokmo/web_server.json; then web=',"web_server":"nginx"'; fi
    printf '{"id":%s,"user":"%s","database":"safecheck_db","owner":"owner-1","slug":"shop","domain":"safecheck.internal","aliases":[],"www_redirect":false,"port":8968,"binary_name":"app","workers":1,"queues":[]%s}' \
        "$site" "$site_user" "$web" | "$agent" site apply >"$work/site.log" 2>&1
    runuser -u "$site_user" -- mkdir -p "$base/shared"
    environment false 600
}

healthy() {
    echo "A healthy server"
    look certificates
    check "every part could be read" says 'all(s[k] is not None for k in
        ("sign_in", "keys", "key_uses", "full_rights", "listeners", "firewall", "blocking",
         "automatic_updates", "restart", "sites", "certificates"))'
    sed 's/^/       /' "$work/errors"
    check "nobody signs in with a password" says 's["sign_in"]["users"] and not passwords()'
    check "keys are there, as fingerprints" says \
        's["keys"] and all(k["fingerprint"].startswith("SHA256:") for k in s["keys"])'
    check "only root and Sokmo have full rights" says '{r["user"] for r in s["full_rights"]} <= {"root", "sokmo"}'
    check "the firewall is on and closed" says 's["firewall"]["active"] and s["firewall"]["closed"]'
    check "the port of the check is closed" says "not allows($port) and not listens($port)"
    check "no database listens on every address" says 'not databases()'
    check "wrong sign-ins are held back" says 's["blocking"]["running"] or s["sign_in"]["penalties"]'
    check "security updates install by themselves" says 's["automatic_updates"]'
    check "the login of the panel may ask" runuser -u sokmo -- sudo -n "$agent" security look 0
}

refusals() {
    echo "Only this question"
    check "another word is refused" not "$agent" security look 0 all </dev/null
    check "a text is not a time" not "$agent" security look yesterday </dev/null
    check "input is refused" not "$agent" security look 0 <<<'{}'
}

secrets() {
    echo "No secret is in the answer"
    look certificates
    local hash key
    hash=$(getent shadow | awk -F: 'length($2) > 12 { print $2; exit }')
    key=$(awk '$1 ~ /^(ssh|ecdsa|sk)-/ { print $2; exit }' /etc/ssh/sokmo/authorized_keys/sokmo 2>/dev/null || true)
    if [[ -n $hash ]]; then check "no password hash" hides "$hash"; else skip "nobody has a password here"; fi
    if [[ -n $key ]]; then check "no key itself" hides "$key"; else skip "no key file of Sokmo"; fi
    check "nothing of the .env and no command line" hides "$secret"
}

weak_spots() {
    echo "Each weak spot is named, and gone when it is put right"
    printf 'PasswordAuthentication yes\nPermitRootLogin yes\n' >"$ssh_file"
    now "password sign-in, also for root" '"root" in [u["user"] for u in passwords()] and len(passwords()) > 1'
    no_passwords
    now "it is off again" 'not passwords()'

    ufw allow "$port/tcp" >/dev/null
    systemd-run -q --unit "$unit" -p DynamicUser=yes -p WorkingDirectory=/usr/share/doc \
        /usr/bin/python3 -m http.server "$port" "--directory=/usr/share/doc/$secret"
    wait_for 10 bash -c "ss -Hltn | grep -q ':$port '" || true
    now "an open port, with its program" "allows($port) and listens($port)[0][\"program\"].startswith(\"python3\")"
    check "its command line is not there" hides "$secret"
    no_port
    now "it is closed again" "not allows($port) and not listens($port)"

    useradd --no-create-home --shell /bin/bash --groups sudo "$person"
    now "a second user with full rights, through a group" "{\"group\": \"sudo\"} in rights(\"$person\")"
    gpasswd --delete "$person" sudo >/dev/null
    printf '%s ALL=(ALL) NOPASSWD: ALL\n' "$person" >"$sudo_file"
    chmod 440 "$sudo_file"
    now "and through a rule for sudo" "{\"file\": \"$sudo_file\"} in rights(\"$person\")"
    no_person
    now "they are gone" "not rights(\"$person\")"

    if postgres_here >/dev/null 2>&1; then
        sql 'show data_directory' >"$work/data"
        cp -a "$(<"$work/data")/postgresql.auto.conf" "$work/postgresql.auto.conf"
        sql "alter system set listen_addresses = '*'"
        systemctl restart postgresql
        wait_for 20 sql 'select 1' || true
        now "a database on every address" 'databases()'
        no_database
        wait_for 20 sql 'select 1' || true
        now "it listens only where it did" 'not databases()'
    else
        skip "there is no PostgreSQL here"
    fi

    if serves_sites; then
        environment true 600
        now "debug mode" "site($site)[\"debug\"] is True"
        environment false 644
        now "an open .env" "site($site)[\"debug\"] is False and site($site)[\"env\"][\"mode\"] & 0o004"
        environment false 600
        now "both are fine again" "site($site)[\"debug\"] is False and not site($site)[\"env\"][\"mode\"] & 0o077"
    else
        skip "this server has no sites"
    fi
}

cost() { # <what> <most seconds> <most MiB> <arguments…>
    local what=$1 seconds=$2 memory=$3
    shift 3
    if python3 - "$what" "$seconds" "$memory" "$agent" security look "$@" <<'PY'; then :; else failures=$((failures + 1)); fi
import resource, subprocess, sys, time

what, seconds, memory, *command = sys.argv[1:]
start = time.monotonic()
done = subprocess.run(command, stdin=subprocess.DEVNULL, capture_output=True)
took = time.monotonic() - start
used = resource.getrusage(resource.RUSAGE_CHILDREN)
largest = used.ru_maxrss / 1024
good = done.returncode == 0 and took < float(seconds) and largest < float(memory)
print(f"{'[ok]  ' if good else '[FAIL]'} {what}: {took:.2f} s, {used.ru_utime + used.ru_stime:.2f} s of the "
      f"processor, {largest:.1f} MiB in its largest program, an answer of {len(done.stdout) / 1024:.1f} KiB")
sys.exit(not good)
PY
}

record() {
    mkdir -p "$output"
    local who
    keep() { # <name> <command…>
        local name=$1
        shift
        { "$@" </dev/null 2>&1 || echo "exit $?"; } >"$output/$name"
    }
    for who in root sokmo; do keep "sshd-$who" sshd -T -C "user=$who,host=localhost,addr=203.0.113.9"; done
    keep listeners ss -Hltnup
    keep ufw ufw status verbose
    keep fail2ban fail2ban-client status sshd
    keep apt-periodic apt-config dump APT::Periodic
    keep apt-timer systemctl is-enabled apt-daily-upgrade.timer
    keep sign-ins journalctl -q --no-pager -o short-unix -n 5 -g '^Accepted publickey' \
        SYSLOG_IDENTIFIER=sshd SYSLOG_IDENTIFIER=sshd-session
    keep certificate openssl s_client -connect 127.0.0.1:443 -servername "$(hostname)" -verify_hostname "$(hostname)"
    keep answer "$agent" security look 0 certificates
    chmod -R go= "$output"
    echo "Kept in $output. It has addresses, users and fingerprints of this server."
}

all() {
    mkdir -p "$work"
    chmod 700 "$work"
    trap put_back EXIT
    put_back
    if serves_sites; then make_site; fi
    healthy
    refusals
    secrets
    weak_spots
    echo "What one look costs"
    cost "the look of every hour" 10 64 0
    cost "with the certificates of all sites" 45 64 0 certificates
    put_back
    trap - EXIT
    check "nothing of the checks is left" not \
        bash -c "ls '$ssh_file' '$sudo_file' '$base' 2>/dev/null | grep -q . || id '$person' || ufw status | grep -q '^$port'"
    echo
    if ((skipped)); then echo "$skipped checks did not fit this server."; fi
    if ((failures)); then
        echo "$failures checks failed."
        exit 1
    fi
    echo "Every check passed."
}

case ${1:-} in
all) all ;;
record) record ;;
clean)
    put_back
    rm -rf "$work"
    ;;
*)
    sed -n '/^#   test-agent/s/^# *//p' "$0" >&2
    exit 2
    ;;
esac
