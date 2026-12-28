#!/usr/bin/env bash
# Runs the installer and the updater against a temporary directory with stubbed system commands, and
# stops them at every single command. A rerun must finish the job with the same credentials, and a
# failed upgrade must leave the previous build running. Needs bash 5, flock, gpg and GNU tools, but
# no root.
#
#   scripts/test-installer-recovery.sh          every scenario
#   STEP=7 START=3 scripts/test-installer-recovery.sh   stop at commands 3, 10, 17 … only (quicker)
# The stubs below are called by the installer, which ShellCheck cannot see.
# shellcheck disable=SC2016,SC2030,SC2031,SC2034,SC2317,SC2329
set -Eeuo pipefail

# --- Stubs -----------------------------------------------------------------------------------
# Every script under test has its absolute paths moved under $ROOT, and reads this part of the file
# after it defined its own functions (see patch_scripts).
if [[ ${1:-} == stubs ]]; then
    pg=$ROOT/pg
    check_server() { os_name='Ubuntu 26.04 LTS'; }
    latest_tag() { printf v1.0.0; }
    hostname() { echo '203.0.113.10 10.0.0.5 '; }
    timeout() { shift 2; "$@"; }
    # `meanwhile` is what somebody else does while the questions are open.
    # shellcheck disable=SC1091
    resolvectl() { [[ ! -f $ROOT/meanwhile ]] || source "$ROOT/meanwhile"; [[ $* != *--type=A\ * || -f $ROOT/no-dns ]] || echo "${!#} IN A 203.0.113.10    -- link: eth0"; }
    release_keyring() { cat "$ROOT/release-key.gpg"; }
    id() { if [[ $1 == -nG ]]; then echo sokmo-panel; else [[ -f $ROOT/user ]]; fi; }
    useradd() { touch "$ROOT/user"; }
    chown() { :; }
    # Only the clock on the terminal takes its time.
    sleep() { [[ ${FUNCNAME[1]:-} != next_part ]] || command sleep "$@"; }
    caddy() { web_config || { echo bad; return 1; }; }
    nginx() { web_config || { printf 'nginx: [emerg] bad\nnginx: test failed\n'; return 1; }; }
    # Whether the web server takes its files. `refuses-new`: not with the site of this installer.
    web_config() {
        [[ ! -f $ROOT/die-at-check ]] || kill -KILL 0
        [[ ! -f $ROOT/config-fails ]] || return 1
        [[ ! -f $ROOT/refuses-new ]] || ! grep -qs "$NEW_SITE" "$ROOT"/etc/{caddy/sites/sokmo-panel.caddy,nginx/sites/sokmo-panel.conf}
    }
    # A disk without room for the panel's site.
    if [[ -f $ROOT/disk-full ]]; then
        cat() {
            [[ ${FUNCNAME[1]:-} != *_site ]] || { head -c 200; return 1; }
            command cat "$@"
        }
    fi
    # No room for the last report of an update.
    if [[ -f $ROOT/no-room-for-report ]]; then
        printf() {
            [[ ${FUNCNAME[1]:-} != write_status || ${4:-} != failed ]] || return 1
            # shellcheck disable=SC2059
            builtin printf "$@"
        }
    fi
    install() {
        local args=()
        while (($# > 0)); do
            case $1 in -o | -g) shift 2 ;; *) args+=("$1"); shift ;; esac
        done
        command install "${args[@]}"
    }
    runuser() {
        local as_user=1
        shift 3
        "$@"
    }
    # Keeps what PostgreSQL would: a role password and a database, each committed on its own.
    psql() {
        local sql
        case "$*" in
            *pg_database_size*) echo 5000000 ;;
            *pg_database*) if [[ -d $pg/db ]]; then echo 1; else echo 0; fi ;;
            *pg_tables*) if [[ -f $pg/db/key ]]; then echo 9; else echo 0; fi ;;
            *)
                sql=$(cat)
                [[ $sql =~ \\set\ pw\ \'([0-9a-f]+)\' ]]
                printf '%s' "${BASH_REMATCH[1]}" >"$pg/password"
                [[ ! -f $ROOT/psql-fails ]] || return 1
                mkdir -p "$pg/db"
                ;;
        esac
    }
    pg_dump() {
        echo "dump of $(cat "$pg/db/key")"
        [[ ! -f $ROOT/dump-fails ]] || return 1
    }
    pg_restore() { grep -q '^dump of base64' "$2"; }
    df() {
        if [[ $1 == -Pm ]]; then printf 'Size Used Avail\n0 0 0 38912\n'; return; fi
        printf 'Avail\n%s\n' "$(cat "$ROOT/free" 2>/dev/null || echo 9000000000)"
    }
    # Every state of the update's status, in order, and the ones that a power cut cannot take back.
    sync() {
        [[ $1 != */status.json.new ]] || cat "$1" >>"$ROOT/statuses"
        [[ $1 != "${update_dir:?}" ]] || cat "$1/status.json" >>"$ROOT/statuses-on-disk"
        command sync "$@"
    }
    # What dpkg knows: "<wanted> <state> <package>" on each line. apt-mark changes the first word.
    dpkg-query() {
        case $* in
            # As the real one, it ends with 1 when it knows none of them.
            '-W -f=${db:Status-Status} '*)
                [[ -f $ROOT/packages ]] || return 1
                awk '$3 ~ /^postgresql-/ { print $2, $3; found = 1 } END { exit !found }' "$ROOT/packages" ;;
            *Status-Status*) grep -E ' (mysql|mariadb|percona)-| postgresql' "$ROOT/packages" ;;
            *) awk '{ print $1, $3 }' "$ROOT/packages" ;;
        esac
    }
    # `apt-busy` has how often it is refused, because another program has the lock.
    apt-mark() {
        local word=$1 name busy
        if [[ -f $ROOT/apt-busy ]]; then
            busy=$(cat "$ROOT/apt-busy")
            if ((busy > 1)); then echo $((busy - 1)) >"$ROOT/apt-busy"; else rm "$ROOT/apt-busy"; fi
            return 100
        fi
        shift
        for name in "$@"; do
            grep -q " $name\$" "$ROOT/packages" || { echo "E: Unable to locate package $name"; return 100; }
        done
        for name in "$@"; do
            if [[ $word == hold ]]; then sed -i "s/^install \(.* $name\)\$/hold \1/" "$ROOT/packages"; else sed -i "s/^hold \(.* $name\)\$/install \1/" "$ROOT/packages"; fi
        done
    }
    apt-config() { echo 'APT::Periodic::Unattended-Upgrade "1";'; }
    # shellcheck disable=SC1091
    apt_get() { [[ ! -f $ROOT/at-upgrade ]] || source "$ROOT/at-upgrade"; }
    # What systemd does later: the command after the options. Without the first two it would try only once, and
    # without the last one a try that hangs could keep the lock from `finish`, which waits 10 seconds.
    systemd-run() {
        [[ " $* " == *' --property=Restart=on-failure '* && " $* " == *' --property=RestartSec=600 '* ]] || return 1
        [[ " $* " == *' --property=RuntimeMaxSec=8 '* ]] || return 1
        while [[ $1 == -* ]]; do shift; done
        # With the bash of this test, not /bin/bash.
        echo "bash ${*:2}" >"$ROOT/later"
    }
    if [[ -f $ROOT/filter-fails ]]; then
        grep() { [[ $1 != -Fxf ]] || return 2; command grep "$@"; }
    fi
    # Killed between the new cron file and its name. The file has this text.
    if [[ -f $ROOT/die-at-cron ]]; then
        mv() {
            [[ $* != */cron.d/sokmo-panel ]] || ! grep -q "$(cat "$ROOT/die-at-cron")" "${@: -2:1}" || kill -KILL 0
            command mv "$@"
        }
    fi
    systemd-notify() { [[ $* == --ready ]] && touch "$ROOT/ready"; }
    # A restarted service runs what `current` points at. The web server gets process 4242.
    systemctl() {
        local unit version
        [[ $1 != --no-block ]] || shift
        case $1 in
            restart)
                # Stopped when `current` and the units are the new ones already.
                if [[ -f $ROOT/term-at-restart ]]; then
                    rm "$ROOT/term-at-restart"
                    kill -TERM $$
                fi
                for unit in "${@:2}"; do
                    rm -f "$ROOT/running/$unit"
                    [[ $unit != sokmo-web.service ]] || rm -f "$ROOT/proc/4242/exe"
                    [[ -f $ROOT/etc/systemd/system/$unit ]] || return 1
                    [[ ! -f $app_dir/current/no-start ]] || return 1
                    basename "$(readlink "$app_dir/current")" >"$ROOT/running/$unit"
                    [[ $unit != sokmo-web.service ]] ||
                        command ln -s "$(readlink -f "$app_dir/current/sokmo")" "$ROOT/proc/4242/exe"
                done
                ;;
            # A run of the updater: start returns when it is ready, or when it ended before that.
            start)
                version=${2#sokmo-update-run@}
                version=${version%.service}
                rm -f "$ROOT/ready" "$ROOT/ended"
                # In a process of its own, so that it does not keep the connection open.
                bash -c '
                    status=0
                    bash "$0" run "$1" || status=$?
                    EXIT_STATUS=$status bash "$0" finish "$1"
                    touch "$ROOT/ended"
                ' "${updater_dir:?}/current/update.sh" "$version" </dev/null >"$ROOT/unit-log" 2>&1 9>&- &
                until [[ -e $ROOT/ready || -e $ROOT/ended ]]; do command sleep 0.05; done
                [[ -e $ROOT/ready ]]
                ;;
            # Only the second one starts a web server that does not run.
            reload | reload-or-restart)
                [[ ! -f $ROOT/die-at-reload ]] || kill -KILL 0
                [[ $1 == reload-or-restart || -f $ROOT/running/$2 ]] || return 1
                [[ ! -f $ROOT/reload-fails ]] && web_config || return 1
                touch "$ROOT/running/$2"
                ;;
            is-active) [[ -f $ROOT/running/${!#} ]] ;;
            stop) [[ $2 != sokmo-release-packages.service ]] || rm -f "$ROOT/later" ;;
            show) echo 4242 ;;
            *) ;;
        esac
    }
    ss() {
        [[ $* != *':80 or '* && $* != *:5432 ]] || return 0
        [[ $* == "-Hltnp src 127.0.0.1:8000" ]]
        printf 'LISTEN 0 1024 127.0.0.1:8000 0.0.0.0:* users:(("sokmo",pid=%s,fd=9))\n' \
            "$(cat "$ROOT/listener" 2>/dev/null || echo 4242)"
    }
    # GitHub Releases, or the panel's own port.
    curl() {
        local url=${!#}
        if [[ $url == https://* ]]; then
            [[ $url == "https://github.com/sokmo-io/sokmo/releases/download/$version/"* ]] || return 22
            cp "$ROOT/dist/$ARCHIVE/${url##*/}" "${*: -2:1}" 2>/dev/null || return 22
            return 0
        fi
        [[ $* != *" -L"* && $url == http://127.0.0.1:8000/up ]]
        [[ ! -f $ROOT/die-at-health ]] || kill -KILL 0
        [[ ! -f $ROOT/die-at-domain ]] || ! grep -q "$(cat "$ROOT/die-at-domain")" "$app_dir/shared/.env" || kill -KILL 0
        cat "$ROOT/proc/4242/exe.status" 2>/dev/null || cat "$(dirname "$(readlink "$ROOT/proc/4242/exe")")/status"
    }
    # GUARD=1 lists what root itself writes in the panel's home, where it could follow a symlink.
    if [[ -n ${GUARD:-} ]]; then
        guard() {
            local word
            for word in "$@"; do
                [[ -n ${as_user:-} || $word != "$ROOT"/home/sokmo-panel/* ]] || echo "$*" >>"$ROOT/root-writes"
            done
            command "$@"
        }
        for tool in chmod cp ln mkdir mktemp mv rm tee touch; do eval "$tool() { guard $tool \"\$@\"; }"; done
    fi

    # This signal comes just when the clean-up begins, before it can ignore any.
    if [[ -n ${LATE:-} ]]; then
        trap() {
            if [[ ${FUNCNAME[1]:-} == on_exit ]]; then
                : >"$ROOT/late"
                kill "-$LATE" $$
            fi
            # shellcheck disable=SC2064
            builtin trap "$@"
        }
    fi

    # One dot per command, in a file: subshells and both ends of a pipe count too. The updater goes
    # on counting in the installer that it starts.
    if [[ -n ${STOP_SIGNAL:-} ]]; then
        stop() {
            local dots=
            [[ ! -e $ROOT/stopped ]] || return 0
            printf . >>"$ROOT/commands"
            read -r dots <"$ROOT/commands" || true
            if ((${#dots} >= STOP_AT)); then
                : >"$ROOT/stopped"
                [[ $STOP_SIGNAL != KILL ]] || kill -KILL 0
                kill "-$STOP_SIGNAL" $$ "$BASHPID"
            fi
        }
        set -T
        trap stop DEBUG
    fi
    return 0
fi

# --- Checks ----------------------------------------------------------------------------------
if ((BASH_VERSINFO[0] < 5)) || ! mv --version >/dev/null 2>&1; then
    echo "This test needs bash 5 and GNU coreutils; CI runs it on Ubuntu." >&2
    exit 1
fi
cd "$(dirname "$0")/.."
work=$(mktemp -d)
work=$(readlink -f "$work")
trap 'gpgconf --kill gpg-agent || true; rm -rf "$work"' EXIT
export SELF=$PWD/scripts/test-installer-recovery.sh NEW_SITE='Managed by the Sokmo installer'
export GNUPGHOME=$work/gnupg
mkdir -m 700 "$GNUPGHOME"
gpg --batch --quiet --pinentry-mode loopback --passphrase '' --quick-gen-key 'Test <test@example.invalid>' ed25519 sign 1d 2>/dev/null

# Copies the installed scripts to $1, with their absolute paths under $ROOT and the stubs above.
patch_scripts() {
    mkdir -p "$1"
    sed -E -e 's|^# ops/update\.sh and ops/restore\.sh read this file.*|source "$SELF" stubs|' \
        -e 's#/(etc/systemd|etc/cron\.d|etc/caddy|etc/nginx|etc/needrestart|etc/apt|etc/postgresql|usr/local/(lib|sbin)|var/lib/sokmo|var/log/|var/backups|home/|proc/)#$ROOT/\1#g' \
        -e 's#/root/#$ROOT/root/#g' ops/install.sh >"$1/install.sh"
    grep -q '^source "$SELF" stubs$' "$1/install.sh"
    cp ops/update.sh "$1/"
    sed -E -e 's#/(etc/systemd|etc/cron.d|run/systemd)#$ROOT/\1#g' -e 's/\$EUID -eq 0/0 -eq 0/' \
        -e '/^main "\$@"$/i\
source "${SELF%/*}/test-installer-restore.sh" stubs
' ops/restore.sh >"$1/restore.sh"
}
patch_scripts "$work/ops"

die() {
    printf 'FAILED: %s\n' "$*" >&2
    [[ ! -f $root/log ]] || tail -n 25 "$root/log" >&2
    exit 1
}
asset=sokmo-linux-x86_64.tar.gz
# build <name> <status> [<version>] [<file>…]: a signed release whose /up answers with that status,
# with empty extra files.
build() {
    local dir=$root/build/$1 dist=$root/dist/$1 step
    mkdir -p "$dir"/{public,resources/views,ops/provision} "$dist"
    cp "$work"/ops/*.sh "$dir/ops/"
    # `hold` keeps an update in its prepare step.
    for step in 01-connect 02-packages 05-postgresql 06-firewall 07-caddy 07-nginx; do
        echo 'while [ -e "$ROOT/hold" ]; do sleep 0.05; done' >"$dir/ops/provision/$step.sh"
    done
    for step in caddy nginx; do
        echo 'printf "%s %s" "${0##*/}" "$SOKMO_TLS_ASK" >"$ROOT/web-step"; touch "$ROOT/running/'$step'.service"' >>"$dir/ops/provision/07-$step.sh"
    done
    # As step 5: first the source, then the package, then the cluster. A run that is cut off has some of them.
    cat >>"$dir/ops/provision/05-postgresql.sh" <<'STEP'
echo '# Managed by Sokmo.' >"$ROOT/etc/apt/sources.list.d/pgdg.sources"
grep -qs ' postgresql-18$' "$ROOT/packages" || echo 'install installed postgresql-18' >>"$ROOT/packages"
mkdir -p "$ROOT/etc/postgresql/18/main"
touch "$ROOT/etc/postgresql/18/main/postgresql.conf"
STEP
    # The first step must know both: which agent the server would need, and that it gets none.
    echo 'printf "%s %s" "$SOKMO_WEB_SERVER" "$SOKMO_WITHOUT_AGENT" >"$ROOT/first-step"' >>"$dir/ops/provision/01-connect.sh"
    echo "$2" >"$dir/status"
    echo "$1" >"$dir/public/name"
    # A mirror of Ubuntu that does not answer for a moment.
    echo '[ ! -e "$ROOT/no-network" ] || exit 75' >>"$dir/ops/provision/01-connect.sh"
    cat >"$dir/sokmo" <<'BIN'
#!/bin/sh
case "$1" in
    key:generate) printf 'base64:%s=\n' "$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')" ;;
    # Data is written with the key of the first migration; another key or password cannot read it.
    migrate)
        # A large index needs longer than a page may take.
        [ "$SOKMO_DB_STATEMENT_SECONDS" = 2400 ] || exit 1
        echo x >>"$PG/migrations"
        [ ! -f migrate-fails ] || exit 1
        key=$(sed -n 's/^APP_KEY=//p' .env)
        password=$(sed -n 's|.*postgres://sokmo:\(.*\)@.*|\1|p' .env)
        [ "$password" = "$(cat "$PG/password")" ] || exit 1
        [ -f "$PG/db/key" ] || printf '%s' "$key" >"$PG/db/key"
        [ "$key" = "$(cat "$PG/db/key")" ] ;;
    sokmo:setup-token) [ ! -f "$ROOT/token" ] || cat "$ROOT/token" ;;
    list) printf 'migrate:status\nsokmo:after-restore\n' ;;
esac
BIN
    chmod 755 "$dir/sokmo"
    [[ -z ${4:-} ]] || touch "${@:4}"
    pack "$1" "${3:-v1.0.0}"
}
pack() { # pack <name> <version>: archive, checksums and signature
    local dist=$root/dist/$1
    (cd "$root/build/$1" && tar -czf "$dist/$asset" -- *)
    (cd "$dist" && { echo "# Sokmo $2"; sha256sum "$asset"; } >SHA256SUMS)
    gpg --batch --quiet --yes --detach-sign -o "$dist/SHA256SUMS.sig" "$dist/SHA256SUMS"
}
fresh() {
    use "$1"
    mkdir -p "$root"/{build,dist,root,home,running,pg,usr/local/{lib,sbin},var/{lib,log,backups},proc/{4242,sys/kernel/random}} \
        "$root"/etc/{systemd/system,cron.d,caddy/sites,nginx/sites,needrestart/conf.d,apt/sources.list.d}
    gpg --batch --export >"$root/release-key.gpg"
    echo 11111111-2222-3333-4444-555555555555 >"$root/proc/sys/kernel/random/boot_id"
    echo 'MemTotal:        2010000 kB' >"$root/proc/meminfo"
    touch "$root/running/systemd-resolved.service"
    build good 200
    build rebuilt 200
    build redirects 302
    build broken 500
    build no-start 200 v1.0.0 "$root/build/no-start/no-start"
    build no-migrate 200 v1.0.0 "$root/build/no-migrate/migrate-fails"
}
use() {
    root=$1
    export ROOT=$root PG=$root/pg
}
# alone <command>: runs it in a process group of its own. KILL ends the whole group, like a power cut
# or systemd. Prints its errors on standard output. The outer redirection hides bash's own "Killed" lines.
alone() { (set -m; "$@" 2>&1 & wait $!); } 2>/dev/null
# install_panel <archive> [<signal> <n>]: one run of the installer, as over SSH. It gets the signal
# at command n. A first install takes Caddy here, unless WEB names another one. WEB= names none.
# $root/log has what the terminal showed, and after it the installer's own log.
install_panel() {
    local web=${WEB-caddy} status=0 domain=(--domain "${DOMAIN:-panel.example.com}")
    [[ -z ${NO_DOMAIN:-} ]] || domain=()
    if [[ -z ${WEB+set} && ( -e $root/var/lib/sokmo-installer/web-server || -e $root/var/lib/sokmo-installer/settings || -L $(panel)/current ) ]]; then
        web=
    fi
    rm -f "$root/stopped" "$root/commands"
    ARCHIVE=$1 STOP_SIGNAL=${2:-} STOP_AT=${3:-0} \
        alone bash "$work/ops/install.sh" --version "${VERSION:-v1.0.0}" "${domain[@]}" \
        ${web:+--web-server "$web"} >"$root/log" 2>&1 || status=$?
    [[ ! -f $root/var/log/sokmo-install.log ]] || cat "$root/var/log/sokmo-install.log" >>"$root/log"
    return "$status"
}
panel() { printf '%s/home/sokmo-panel/panel' "$root"; }
name() { sed -n "s/^# Sokmo //p" "$root/dist/$1/SHA256SUMS" | tr '\n' -; tail -n 1 "$root/dist/$1/SHA256SUMS" | cut -c1-12; }
serves() {
    local unit
    [[ $(readlink "$(panel)/current") == "releases/$(name "$1")" ]] || die "current is not $1 ($2)"
    for unit in web worker maintenance background; do
        # Releases before the maintenance worker do not have its unit.
        [[ $1 != good || $unit != maintenance || -f $root/etc/systemd/system/sokmo-maintenance.service ]] || continue
        [[ $(cat "$root/running/sokmo-$unit.service" 2>/dev/null) == "$(name "$1")" ]] || die "sokmo-$unit does not run $1 ($2)"
    done
}
no_leftovers() {
    local found
    found=$(find "$(panel)" "$root/var" "$root/root" "$root/usr" "$root/etc" ! -name status.json.new \( -name '*.new' -o -name '*.old' -o -name '*.old.*' -o -name 'site-before' -o -name '*.tmp' -o -name '*.tmp.*' -o -name '.env.*' \
        -o -name 'previous*' -o -name 'sokmo-release.*' -o -name 'settings.*' \) 2>/dev/null || true)
    [[ -z $found ]] || die "left behind ($1): $found"
}
# Whatever stopped a run, the web server must find a whole file for the panel at its next start.
whole_site() {
    [[ $(tail -n 1 "$root/etc/caddy/sites/sokmo-panel.caddy") == '}' ]] || die "the panel's site is not complete after $1"
}
# keeps_site <old> <live>: a full disk, a rejected site and a killed run all leave the old file.
keeps_site() {
    local failure
    for failure in config-fails reload-fails disk-full; do
        cp "$1" "$2"
        touch "$root/$failure"
        if install_panel rebuilt; then die "$failure was ignored"; fi
        rm "$root/$failure"
        serves rebuilt "$failure after a healthy start"
        cmp -s "$1" "$2" || die "$failure did not keep the old file ${2##*/}"
        no_leftovers "$failure"
    done
    for next in boot "install_panel no-migrate"; do
        cp "$1" "$2"
        touch "$root/die-at-reload"
        if install_panel rebuilt; then die "still alive"; fi
        rm "$root/die-at-reload"
        cmp -s "$1" "$(sed -n 2p "$root/var/lib/sokmo-installer/site-before")" || die "the old file ${2##*/} is not on the disk"
        if cmp -s "$1" "$2"; then die "killed too early"; fi
        # The second one fails before it comes to the web server.
        $next || [[ $next != boot ]] || die "boot"
        cmp -s "$1" "$2" || die "$next did not bring the old file ${2##*/} back"
        no_leftovers "$next after a killed run"
    done
    # The power went when the old file had its second name and the new one was not there yet.
    cp "$1" "$2"
    ln "$2" "$2.old.cutoff"
    printf '%s\n' "$2" "$2.old.cutoff" >"$root/var/lib/sokmo-installer/site-before"
    boot || die "boot with two names of one file"
    cmp -s "$1" "$2" || die "the old file ${2##*/} is gone"
    no_leftovers "two names of one file"
    # The power went before anything checked the new file. At its next start the web server refuses it.
    local service=caddy
    [[ $2 != *.conf ]] || service=nginx
    cp "$1" "$2"
    touch "$root/die-at-check" "$root/refuses-new"
    if install_panel rebuilt; then die "still alive"; fi
    rm "$root/die-at-check"
    if cmp -s "$1" "$2"; then die "killed too early"; fi
    boot || die "boot after a refused file"
    cmp -s "$1" "$2" || die "boot did not bring the old file ${2##*/} back"
    [[ -f $root/running/$service.service ]] || die "$service stays down after a refused file"
    rm "$root/refuses-new"
    no_leftovers "a refused file"
    # Somebody's own file beside the site is not ours, whatever is in it.
    for own in 'other.example.com { }' ''; do
        cp "$1" "$2"
        printf '%s' "$own" >"$2.old"
        if install_panel no-migrate; then die "no-migrate was accepted"; fi
        cmp -s "$1" "$2" || die "a file of somebody else replaced the panel's site ${2##*/}"
        install_panel rebuilt || die "an install beside somebody's own file"
        grep -q "$NEW_SITE" "$2" || die "no new site beside somebody's own file"
        [[ -f $2.old && $(cat "$2.old") == "$own" ]] || die "somebody's own file ${2##*/}.old changed"
        rm "$2.old"
        no_leftovers "somebody's own file"
    done
}
private() { [[ $(stat -c %a "$1") == 600 ]] || die "$1 is not mode 600 ($2)"; }

# Starts over in $1 with a copy of $work/template. Its absolute links point into the template.
from_template() {
    local file
    use "$1"
    rm -rf "$root"
    cp -a "$work/template" "$root"
    while IFS= read -r file; do
        ln -sfn "$(readlink "$file" | sed "s#^$work/template#$root#")" "$file"
    done < <(find "$root" -type l)
}

# sweep <scenario> <signal>: stops the scenario at command 1, 2, 3 … until it runs to its end.
sweep() {
    local scenario=$1 signal=$2 n=${START:-1}
    rm -rf "$work/template"
    fresh "$work/template"
    if [[ $scenario != install ]]; then
        install_panel good || die "first install"
        if [[ $scenario == update ]]; then
            build new 200 v1.1.0
            build newer 200 v1.2.0
        fi
        # Units of the old release, which a rollback has to bring back.
        echo '# old' >>"$root/etc/systemd/system/sokmo-worker.service"
        echo '# old' >>"$root/etc/cron.d/sokmo-panel"
        # It is from before the maintenance worker.
        [[ $scenario == update ]] || rm "$root/etc/systemd/system/sokmo-maintenance.service" "$root/running/sokmo-maintenance.service"
    fi
    while :; do
        from_template "$work/$scenario-$signal"
        if [[ $scenario == update ]]; then
            if update_panel new v1.1.0 "$signal" "$n"; then break; fi
        elif install_panel rebuilt "$signal" "$n"; then
            break
        fi
        [[ -e $root/stopped ]] || die "$scenario failed by itself, before command $n"
        "after_$scenario" "$signal at command $n"
        n=$((n + ${STEP:-1}))
    done
    ((n > 100)) || die "$scenario ended after only $n commands"
    if [[ $scenario == update ]]; then status_is succeeded health v1.1.0 "not stopped"; else serves rebuilt "$scenario, not stopped"; fi
    echo "ok: $scenario, $signal from command ${START:-1} to $n, step ${STEP:-1}"
}

after_install() {
    local file
    for file in "$(panel)"/shared/.env*; do [[ ! -f $file ]] || private "$file" "$1"; done
    install_panel rebuilt || die "the rerun failed after $1"
    serves rebuilt "$1"
    private "$(panel)/shared/.env" "$1"
    no_leftovers "$1"
}

after_upgrade() {
    whole_site "$1"
    [[ -x $(panel)/releases/$(name good)/sokmo ]] || die "the running build is gone after $1"
    if [[ $1 != KILL* ]]; then
        # The run cleaned up after itself: whichever build runs, it runs completely.
        if [[ $(readlink "$(panel)/current") == *"$(name good)" ]]; then
            serves good "$1"
            grep -q '# old' "$root/etc/systemd/system/sokmo-worker.service" || die "the old unit is not back after $1"
            grep -q '# old' "$root/etc/cron.d/sokmo-panel" || die "the old cron file is not back after $1"
        else
            serves rebuilt "$1"
        fi
        [[ ! -e $root/var/lib/sokmo-installer/previous ]] || die "unfinished rollback after $1"
    fi
    # The next run fails too, and still knows which build worked.
    if install_panel broken; then die "a broken build was accepted after $1"; fi
    if [[ $(readlink "$(panel)/current") == *"$(name good)" ]]; then
        serves good "$1, then a broken build"
        grep -q '# old' "$root/etc/systemd/system/sokmo-worker.service" || die "the old unit is lost after $1"
    else
        # Only when the stopped run had already seen the new build healthy.
        [[ ! -e $root/var/lib/sokmo-installer/previous ]] || die "unfinished rollback after $1"
        serves rebuilt "$1, then a broken build"
    fi
    install_panel rebuilt || die "the rerun failed after $1"
    serves rebuilt "$1, then a rerun"
    no_leftovers "$1, then a rerun"
}

# update_panel <archive> <version> [<signal> <n>]: one update, as systemd runs it: `run`, then
# `finish` with the exit code of `run`. Only `run` gets the signal.
update_panel() {
    local updater=$root/usr/local/lib/sokmo-update/current/update.sh status=0
    rm -f "$root/stopped" "$root/commands"
    ARCHIVE=$1 STOP_SIGNAL=${3:-} STOP_AT=${4:-0} alone bash "$updater" run "$2" >"$root/log" 2>&1 || status=$?
    EXIT_STATUS=$status bash "$updater" finish "$2" >>"$root/log" 2>&1 || die "finish failed after $status"
    return "$status"
}
# updater <arguments>: update.sh alone, which something may kill.
updater() { alone bash "$root/usr/local/lib/sokmo-update/current/update.sh" "$@" >"$root/log" 2>&1; }
# A start of the server: the web server reads its files, and then sokmo-update-boot.service runs.
boot() {
    local service site
    echo 66666666-7777-8888-9999-000000000000 >"$root/proc/sys/kernel/random/boot_id"
    for service in caddy nginx; do
        site=$(find "$root/etc/$service/sites" -name 'sokmo-panel.c*' ! -name '*.new' ! -name '*.old*')
        if [[ -f $root/refuses-new && -n $site ]] && grep -q "$NEW_SITE" "$site"; then
            rm -f "$root/running/$service.service"
        fi
    done
    updater finish
}
# request <archive> <bytes>: sends them to the socket's unit and prints the answer.
request() {
    printf '%b' "$2" |
        ARCHIVE=$1 bash "$root/usr/local/lib/sokmo-update/current/update.sh" request 2>"$root/log"
}
answers() { # answers <archive> <bytes> <expected answer>
    local answer
    answer=$(request "$1" "$2")
    [[ $answer == "$3" ]] || die "'$2' was answered with '$answer', not '$3'"
}
field() { sed -n "s/.*\"$1\":\"\{0,1\}\([^\",}]*\).*/\1/p" "$root/var/lib/sokmo-update/status.json" 2>/dev/null || true; }
# status_is <state> <step> <serving>: the whole status, and that it is true.
status_is() {
    local file=$root/var/lib/sokmo-update/status.json
    grep -Eqx '\{"from":"v1\.0\.0","to":"v1\.1\.0","state":"'"$1"'","step":"'"$2"'","serving":"'"$3"'","boot_id":"[0-9a-f-]{36}","started_at":[0-9]{10},"updated_at":[0-9]{10}\}' "$file" ||
        die "the status is $(cat "$file"), not $1 $2 $3 ($4)"
    [[ $(basename "$(readlink "$(panel)/current")") == "$3"-* ]] || die "the status names a release that does not serve ($4)"
    [[ $(stat -c %a "$file") == 640 && $(stat -c %a "$root/var/lib/sokmo-update/log") == 640 ]] || die "modes ($4)"
}
backups() { find "$root/var/backups/sokmo" -type f -printf '%f\n' | sort | cut -c7-14 | paste -sd' '; }
# rename_newest <n>: gives the newest backup the date 2021-01-0n, also where the installer has it on record.
rename_newest() {
    local newest name=sokmo-2021010${1}T000000Z-v1.0.0.dump record=$root/var/lib/sokmo-installer/first-backup
    newest=$(find "$root/var/backups/sokmo" -type f -printf '%f\n' | sort | tail -n 1)
    mv "$root/var/backups/sokmo/$newest" "$root/var/backups/sokmo/$name"
    [[ ! -f $record ]] || sed -i "s/^$newest\$/$name/" "$record"
}
# A server on v1.0.0 with the updater, and releases of v1.1.0.
updatable() {
    fresh "$1"
    install_panel good || die "first install"
    build new 200 v1.1.0
    rm "$root/log"
}

# After an update that was stopped at any command, systemd's `finish` has run too.
after_update() {
    local state serving
    whole_site "$1"
    [[ ! -e $root/var/lib/sokmo-installer/previous ]] || die "unfinished rollback after $1"
    if [[ $(readlink "$(panel)/current") == *"$(name good)" ]]; then serving=good; else serving=new; fi
    serves "$serving" "$1"
    state=$(field state)
    if [[ $serving == good ]]; then
        no_leftovers "$1"
        # Without a status the run was stopped before it answered the panel.
        [[ -z $state ]] || status_is failed "$(field step)" v1.0.0 "$1"
        grep -q '# old' "$root/etc/systemd/system/sokmo-worker.service" || die "the old unit is not back after $1"
        update_panel new v1.1.0 || die "the next update failed after $1"
        serves new "$1, then another update"
        status_is succeeded health v1.1.0 "$1, then another update"
        no_leftovers "$1, then another update"
    else
        # Only when the new release had been seen healthy.
        [[ $state == succeeded ]] || status_is failed health v1.1.0 "$1"
        # The updater may be half replaced. It still brings the next release.
        update_panel newer v1.2.0 || die "the next update failed after $1"
        [[ $(field state) == succeeded && $(field serving) == v1.2.0 ]] || die "status of the next update after $1"
        serves newer "$1, then a newer release"
        no_leftovers "$1, then a newer release"
    fi
}

# The server lost power while the new release was not proven yet, and again at every command of the
# clean-up that followed.
sweep_boot() {
    local n=${START:-1}
    updatable "$work/template"
    echo '# old' >>"$root/etc/systemd/system/sokmo-worker.service"
    touch "$root/die-at-health"
    if ARCHIVE=new updater run v1.1.0; then die "still alive"; fi
    rm "$root/die-at-health"
    serves new "power cut"
    status_is running health v1.1.0 "power cut"
    [[ -d $root/var/lib/sokmo-installer/previous ]] || die "no record"
    while :; do
        from_template "$work/boot"
        rm -f "$root/commands"
        if STOP_SIGNAL=KILL STOP_AT=$n updater finish; then break; fi
        [[ -e $root/stopped ]] || die "finish failed by itself, before command $n"
        boot || die "boot after KILL at command $n"
        serves good "boot after KILL at command $n"
        status_is failed health v1.0.0 "boot after KILL at command $n"
        grep -q '# old' "$root/etc/systemd/system/sokmo-worker.service" || die "the old unit is not back"
        no_leftovers "boot after KILL at command $n"
        n=$((n + ${STEP:-1}))
    done
    ((n > 50)) || die "finish ended after only $n commands"
    status_is failed health v1.0.0 "boot, not stopped"
    echo "ok: boot after a power cut, KILL from command ${START:-1} to $n, step ${STEP:-1}"
}

# --- Scenarios -------------------------------------------------------------------------------
fresh "$work/refuse"
mkdir -p "$PG/db"
if install_panel good; then die "a database without its .env was accepted"; fi
grep -q 'exists but .* is missing' "$root/log" || die "wrong refusal"
[[ ! -e $(panel)/shared/.env && ! -e $(panel)/shared/.env.installing ]] || die "a key was made for an existing database"
echo "ok: refuses a database whose .env is missing"

fresh "$work/populated"
touch "$root/psql-fails"
if install_panel good; then die "psql failure ignored"; fi
private "$(panel)/shared/.env.installing" "psql failure"
rm "$root/psql-fails"
mkdir -p "$PG/db"
echo base64:other >"$PG/db/key"
before=$(cat "$(panel)/shared/.env.installing")
if install_panel good; then die "an unfinished install took over a database with data"; fi
grep -q 'holds data but' "$root/log" || die "wrong refusal"
[[ $(cat "$(panel)/shared/.env.installing") == "$before" && ! -e $(panel)/shared/.env ]] || die "credentials changed"
rm "$PG/db/key"
DOMAIN=other.example.com install_panel good || die "resume"
[[ $(grep -E '^(APP_KEY|DATABASE_URL)=' "$(panel)/shared/.env") == "$(grep -E '^(APP_KEY|DATABASE_URL)=' <<<"$before")" ]] ||
    die "the resumed install has new credentials"
grep -q '^APP_URL=https://other.example.com$' "$(panel)/shared/.env" || die "the resumed install kept the old domain"
echo "ok: resumes with its own credentials, and never takes over a database with data"

fresh "$work/failures"
install_panel good || die "install"
env=$(cat "$(panel)/shared/.env")
for bad in redirects broken no-start no-migrate; do
    if install_panel "$bad"; then die "$bad was accepted"; fi
    serves good "$bad"
    no_leftovers "$bad"
done
echo 999 >"$root/listener"
if install_panel rebuilt; then die "another program's answer was accepted"; fi
grep -q 'another program, or none, listens' "$root/log" || die "the wrong listener is not named"
rm "$root/listener"
serves good "wrong listener"
if install_panel good && install_panel no-start; then die "no-start was accepted"; fi
serves good "same build again"
site=$root/etc/caddy/sites/sokmo-panel.caddy
[[ $(grep -cE '^https?:// \{$' "$site") == 2 ]] || die "no blocks for the domains of status pages"
[[ $(cat "$root/web-step") == "07-caddy.sh http://127.0.0.1:8000/internal/certificates" ]] || die "the Caddy step was not told where to ask"
# As an installation from before the domains of status pages has it.
printf 'panel.example.com {\n\treverse_proxy 127.0.0.1:8000\n}\n' >"$work/old.caddy"
keeps_site "$work/old.caddy" "$site"
install_panel rebuilt || die "install after a Caddy failure"
cp "$site" "$work/new.caddy"
install_panel rebuilt || die "install twice"
cmp -s "$work/new.caddy" "$site" || die "the Caddy file is not the same after a second run"
[[ $(grep -cE '^https?:// \{$' "$site") == 2 ]] || die "the blocks for the domains of status pages are gone"
echo "ok: redirects, errors, a dead service and another listener all go back to the running build"
echo "ok: a full disk, a rejected site and a killed run keep the web server's old file"

for i in 1 2 3 4 5 6 7; do
    build "build-$i" 200
    before=$(basename "$(readlink "$(panel)/current")")
    install_panel "build-$i" || die "build-$i"
    [[ -d $(panel)/releases/$before ]] || die "the build before build-$i was removed"
done
(($(find "$(panel)/releases" -mindepth 1 -maxdepth 1 | wc -l) == 5)) || die "prune did not keep five releases"
serves build-7 "prune"
[[ $(cat "$(panel)/shared/.env") == "$env" ]] || die ".env changed during upgrades"
echo "ok: keeps five releases and .env"

# --- The web server
record=$root/var/lib/sokmo-installer/web-server
[[ $(cat "$record") == caddy && $(cat "$root/first-step") == "caddy 1" ]] || die "Caddy is not on record"
rm "$root/web-step"
if WEB=nginx install_panel good; then die "a panel behind Caddy took Nginx"; fi
grep -q 'This panel runs behind Caddy' "$root/log" || die "wrong refusal"
[[ ! -e $root/web-step ]] || die "a refused choice still changed the server"
serves build-7 "a refused web server"
# An installation from before there was a choice has no record.
rm "$record"
if WEB=nginx install_panel good; then die "an old panel took Nginx"; fi
install_panel rebuilt || die "an old panel"
[[ $(cat "$record") == caddy ]] || die "an old panel is not on record as Caddy"

fresh "$work/default"
touch "$root/running/caddy.service"
if WEB='' install_panel good; then die "Nginx was installed beside Caddy without a question"; fi
grep -q 'Caddy already runs on this server. Use --web-server caddy' "$root/log" || die "wrong refusal"
rm "$root/running/caddy.service"
touch "$root/running/nginx.service"
if WEB='' install_panel good; then die "Nginx of somebody else was taken over without a question"; fi
grep -q 'Nginx already runs on this server, and its configuration would be replaced' "$root/log" || die "wrong refusal"
[[ ! -e $root/first-step && ! -e $root/web-step ]] || die "a refused install changed the server"
rm "$root/running/nginx.service"
WEB='' install_panel good || die "an install without a choice"
[[ $(cat "$root/var/lib/sokmo-installer/web-server") == nginx && $(cat "$root/first-step") == "nginx 1" ]] || die "the default is not Nginx"

fresh "$work/nginx"
if WEB=apache install_panel good; then die "an unknown web server was accepted"; fi
grep -q -- '--web-server must be caddy or nginx: apache' "$root/log" || die "wrong refusal"
touch "$root/running/caddy.service"
if WEB=nginx install_panel good; then die "Nginx was installed beside Caddy"; fi
grep -q 'Caddy already runs on this server' "$root/log" || die "wrong refusal"
[[ ! -e $root/first-step && ! -e $root/web-step ]] || die "a refused install changed the server"
rm "$root/running/caddy.service"
site=$root/etc/nginx/sites/sokmo-panel.conf
touch "$root/config-fails"
if WEB=nginx install_panel good; then die "a rejected first site was accepted"; fi
rm "$root/config-fails"
[[ ! -e $site ]] || die "a rejected first site stays"
no_leftovers "a rejected first site"
WEB=nginx install_panel good || die "an install with Nginx"
[[ $(cat "$root/web-step") == "07-nginx.sh http://127.0.0.1:8000/internal/certificates" && $(cat "$root/first-step") == "nginx 1" ]] ||
    die "the Nginx steps: $(cat "$root/web-step"), $(cat "$root/first-step")"
# The panel's address has two servers: HTTPS, and port 80 that leads there.
[[ ! -e $root/etc/caddy/sites/sokmo-panel.caddy && $(grep -c '^    server_name panel\.example\.com;$' "$site") == 2 ]] || die "no Nginx site"
[[ $(grep -B3 '^    server_name panel\.example\.com;$' "$site") == *'listen 80;'* ]] || die "the panel's address has nothing on port 80"
if grep -q "$root" <(sed "s#$root/var/lib/sokmo-certificates/www##" "$site"); then die "another path in the Nginx site"; fi
grep -qF 'return 308 https://$host$request_uri;' "$site" || die "a variable of Nginx was filled in by the shell"
printf 'server { listen 443; }\n' >"$work/old.conf"
keeps_site "$work/old.conf" "$site"
if WEB=caddy install_panel rebuilt; then die "a panel behind Nginx took Caddy"; fi
grep -q 'This panel runs behind Nginx' "$root/log" || die "wrong refusal"
rm "$root/web-step"
build new 200 v1.1.0
update_panel new v1.1.0 || die "an update behind Nginx"
status_is succeeded health v1.1.0 "an update behind Nginx"
[[ $(cat "$root/web-step") == 07-nginx.sh* ]] || die "the update forgot Nginx"
grep -q 'server_name panel.example.com;' "$site" || die "the update did not write the Nginx site"

# A first install that stopped can still take the other one.
fresh "$work/changed-mind"
touch "$root/psql-fails"
if WEB=nginx install_panel good; then die "psql failure ignored"; fi
rm "$root/psql-fails" "$root/running/nginx.service"
install_panel good || die "a rerun without the option"
[[ $(cat "$root/web-step") == 07-nginx.sh* ]] || die "the rerun forgot the choice"
fresh "$work/changed-mind-2"
touch "$root/psql-fails"
if WEB=nginx install_panel good; then die "psql failure ignored"; fi
rm "$root/psql-fails" "$root/running/nginx.service"
WEB=caddy install_panel good || die "another web server before the first install was done"
[[ $(cat "$root/var/lib/sokmo-installer/web-server") == caddy && -f $root/etc/caddy/sites/sokmo-panel.caddy ]] || die "not Caddy"
# A PostgreSQL that is somebody's own. Without questions here, and with them below.
fresh "$work/foreign"
everything() { (cd "$root" && find . ! -name log ! -name commands -newer "$work/before-foreign" | sort); }
foreign_cluster() { mkdir -p "$root/etc/postgresql/16/main"; touch "$root/etc/postgresql/16/main/postgresql.conf"; }
foreign_cluster
touch "$work/before-foreign"
sleep 1
status=0
install_panel good || status=$?
[[ $status == 2 ]] || die "a PostgreSQL of somebody else ended with $status"
grep -q 'Sokmo did not install it.*Nothing was changed on this server\.' "$root/log" || die "no reason for the refusal"
[[ $(everything) == . || -z $(everything) ]] || die "changed before the refusal: $(everything)"

echo "ok: Nginx on request, kept by updates, never beside or instead of another web server"

# --- What a person sees on the terminal
if command -v python3 >/dev/null; then
    export TERM=xterm-256color
    unset NO_COLOR
    log=$work/person/var/log/sokmo-install.log
    link='https://panel.example.com/login#setup=0123456789abcdef'
    # person <archive> <exit code> <what for> [<option of the terminal> | <text and answer>]…: one run of the
    # short line, for VERSION. The terminal is wide, because the paths of the test are long. $root/log has
    # them as on a server.
    person() {
        local build=$1 expected=$2 what=$3 status=0
        shift 3
        ARCHIVE=$build python3 scripts/on-a-terminal.py --raw "$root/raw" --size 24x200 "$@" -- \
            bash "$work/ops/install.sh" --version "${VERSION:-v1.0.0}" 2>&1 | sed "s#$root##g" >"$root/log" || status=$?
        [[ $status == "$expected" ]] || die "$what ended with $status"
    }
    shows() {
        local text
        for text in "$@"; do grep -Fq -- "$text" "$root/log" || die "the terminal does not show: $text"; done
    }
    hides() { ! grep -Fq -- "$1" "$root/log" || die "the terminal shows: $1"; }
    answers=('Domain of the panel' 'panel.example.com\r' "Email for Let's Encrypt" 'you@sokmo.io\r' 'Web server ' '\r' 'now?' '\r')

    fresh "$work/person"
    echo 0123456789abcdef >"$root/token"
    build offline 200
    cat >"$root/build/offline/ops/provision/02-packages.sh" <<'STEP'
echo "W: Failed to fetch http://archive.ubuntu.com/ubuntu/dists/resolute/InRelease  Could not connect to archive.ubuntu.com:80"
echo '[err] apt-get update kept failing. Check the network.' >&2
exit 1
STEP
    pack offline v1.0.0
    person offline 1 "a server without a network" "${answers[@]}"
    shows '✗ Ubuntu packages' 'Ubuntu could not reach archive.ubuntu.com.' \
        'The panel is not installed yet.' 'Run the same line again. What is done stays done.' "sudo less "
    private "$log" "a failure"

    # What would be refused again is not worth another run.
    build refused 200
    echo 'echo "[err] PostgreSQL is on this server already." >&2; exit 2' >"$root/build/refused/ops/provision/05-postgresql.sh"
    pack refused v1.0.0
    person refused 2 "a step that refuses the server" 'Enter for panel.example.com' '\r' 'Enter for you@sokmo.io' '\r' 'Web server ' '\r' 'now?' '\r'
    shows '✗ PostgreSQL 18' 'PostgreSQL is on this server already.' 'The panel is not installed yet.'
    hides 'Run the same line again'

    # Ctrl+C in the middle, and the answers again.
    touch "$root/hold"
    person good 130 "Ctrl+C" 'Enter for panel.example.com' '\r' 'Enter for you@sokmo.io' '\r' 'Web server ' '\r' 'now?' '\r' \
        '● Ubuntu packages' '\r\r\x03'
    rm "$root/hold"
    shows '✗ Ubuntu packages' 'Stopped before it was done.' 'The panel is not installed yet.'
    [[ -f $log.1 ]] || die "the log of the run before is gone"
    person good 0 "an install" 'Enter for panel.example.com' '\r' 'Enter for you@sokmo.io' '\r' 'Web server ' '\r' 'now?' '\r'
    shows 'Installing Sokmo 1.0.0' '✓ Sokmo 1.0.0 is ready' "$link" 'sudo cat /root/sokmo-setup-link'
    for name in 'Download and check the signature' 'Ubuntu packages' 'PostgreSQL 18' Firewall Nginx 'The panel and its database' 'Start and check'; do
        [[ $(grep -cE "^  ✓ $name +[0-9]+ s$" "$root/log") == 1 ]] || die "not once on the terminal: $name"
    done
    hides '[info]'
    hides '●'
    hides '○'
    hides 'does not lead here yet'
    ! awk 'length > 80 { found = 1 } END { exit !found }' "$root/log" || die "a line has more than 80 columns"
    serves good "an install with answers"
    grep -q 'Provision step 02-packages' "$log" || die "the log has no steps"
    private "$log" "an install"
    [[ $(cat "$root/root/sokmo-setup-link") == "$link" ]] || die "the file has another link"
    ! grep -Frq 0123456789abcdef "$root/var/log" || die "the link is in the log"
    grep -qx 'email=you@sokmo.io' "$root/var/lib/sokmo-installer/settings" || die "the email is not saved"
    no_leftovers "an install with answers"

    # The short line on a server with a panel asks nothing. Nobody can read a link in a file but root.
    build next 200 v1.1.0
    rm "$root/token"
    touch "$root/no-dns"
    VERSION=v1.1.0 person next 0 "an update"
    shows 'Updating Sokmo 1.0.0 to 1.1.0' 'https://panel.example.com, behind Nginx' '✓ Sokmo 1.1.0 is ready' 'Open https://panel.example.com'
    hides 'Domain of the panel'
    hides 'private link'
    hides 'does not lead here yet'
    grep -qx 'email=you@sokmo.io' "$root/var/lib/sokmo-installer/settings" || die "the update forgot the email"
    echo 0123456789abcdef >"$root/token"
    VERSION=v1.1.0 TERM=dumb person next 0 "a plain terminal"
    shows 'Installing Sokmo 1.1.0 again' "$link" 'panel.example.com does not lead here yet.' 'server is 203.0.113.10.'
    ! grep -q $'\e' "$root/raw" || die "escape codes on a plain terminal"
    grep -qE '^  Ubuntu packages +[0-9]+ s$' "$root/log" || die "no plain line"
    VERSION=v1.1.0 person next 0 "a small terminal" --size 12x50
    ! grep -qE $'\e\\[[0-9]+A' "$root/raw" || die "a small terminal is written again"
    ARCHIVE=next python3 scripts/on-a-terminal.py --none -- bash "$work/ops/install.sh" --version v1.1.0 2>&1 | sed "s#$root##g" >"$root/log" || die "no terminal"
    hides '#setup='
    shows 'sudo cat /root/sokmo-setup-link'

    # A panel whose settings are lost is still a panel.
    rm "$root/no-dns" "$root/var/lib/sokmo-installer/settings"
    person offline 1 "lost settings and no network" 'Enter for panel.example.com' '\r' "Email for Let's Encrypt" '\r' 'now?' '\r'
    shows 'The panel on this server is Sokmo 1.1.0.'
    hides 'not installed yet'
    VERSION=v1.1.0 person next 0 "settings that were lost" 'Enter for panel.example.com' '\r' "Email for Let's Encrypt" '\r' 'now?' '\r'

    # A release that does not start goes back, and the terminal says which one runs.
    rm -rf "$root/build/next"
    cp -a "$root/build/broken" "$root/build/next"
    pack next v1.2.0
    VERSION=v1.2.0 person next 3 "a broken release"
    shows '✗ Start and check' 'The panel did not pass its health check within 30 seconds' 'Database migrations were not' \
        'The panel on this server is Sokmo 1.1.0.'
    hides 'not installed yet'
    # It goes back with its old domain, also when this run had another one.
    rm "$root/var/lib/sokmo-installer/settings"
    VERSION=v1.2.0 person next 3 "a broken release with another domain" 'Enter for panel.example.com' 'right.example.com\r' \
        "Email for Let's Encrypt" '\r' 'now?' '\r'
    grep -qx 'APP_URL=https://panel.example.com' "$(panel)/shared/.env" || die "the panel that came back has another domain"

    # A first install that stopped, and then the domain without the typing error. The link must open.
    for stage in no-migrate broken; do
        fresh "$work/person-$stage"
        echo 0123456789abcdef >"$root/token"
        person "$stage" 3 "a first install that stops ($stage)" "${answers[@]}"
        shows 'The panel is not installed yet.'
        person good 0 "another domain ($stage)" 'Enter for panel.example.com' 'right.example.com\r' 'Enter for you@sokmo.io' '\r' \
            'now?' '\r'
        shows 'https://right.example.com/login#setup='
        hides 'APP_URL'
        [[ $(grep '^APP_URL=' "$(panel)/shared/.env") == APP_URL=https://right.example.com ]] || die "the link leads to a missing page"
        private "$(panel)/shared/.env" "another domain"
        serves good "another domain"
        no_leftovers "another domain"
    done

    # What somebody else did while the questions were open.
    fresh "$work/person-nginx"
    echo 'touch "$ROOT/running/nginx.service"' >"$root/meanwhile"
    person good 2 "a web server that started meanwhile" "${answers[@]}"
    shows 'Nginx already runs on this server, and its configuration would be replaced.'
    [[ ! -e $root/web-step ]] || die "somebody's web server was replaced"
    fresh "$work/person-other"
    echo 'mkdir -p "$ROOT/var/lib/sokmo-installer"; echo domain=first.example.com >"$ROOT/var/lib/sokmo-installer/settings"' >"$root/meanwhile"
    person good 3 "another run meanwhile" "${answers[@]}"
    shows 'Another run installed the panel while the questions were open.'
    [[ $(cat "$root/var/lib/sokmo-installer/settings") == domain=first.example.com && ! -e $(panel) ]] || die "the other run was overwritten"
    echo "ok: questions, progress, a failure and the private link on a terminal"
fi

# --- The updater
updatable "$work/update"
[[ $(stat -c %a "$root/var/lib/sokmo-installer/settings") == 600 ]] || die "the settings are not private"
cp -a "$root/dist/good" "$root/dist/v0.9.0"
for wrong in '' '\n' 'v1.1.0' 'v1.1\n' '1.1.0\n' 'v1.1.0 \n' ' v1.1.0\n' 'V1.1.0\n' 'v1.1.0-rc.1\n' 'v1.1.0;id\n' '$(id)\n' \
    '../v1.1.0\n' 'v1.1.0\r\n' '--help\n' 'v1.1.1111111111111111111111111111\n' "$(printf 'v1.%040000d' 1)"'\n' '\377\376\n' \
    'v0.9.0\n' 'v1.0.0\n' 'v01.0.0\n'; do
    answers new "$wrong" 'refused version'
done
SECONDS=0
[[ $(command sleep 20 | bash "$root/usr/local/lib/sokmo-update/current/update.sh" request 2>/dev/null & wait $!) == 'refused version' ]] ||
    die "a silent client got another answer"
[[ ! -e $root/var/lib/sokmo-update/status.json && ! -e $root/ready ]] || die "a refused request started something"
# The panel's user points `current` at an older release to allow a downgrade.
real=$(readlink "$(panel)/current")
ln -sfn releases/v0.1.0-000000000000 "$(panel)/current"
answers new 'v0.9.0\n' 'refused version'
ln -sfn 'releases/v0.1.0","state":"x-000000000000' "$(panel)/current"
answers new 'v1.1.0\n' 'refused setup'
ln -sfn "$real" "$(panel)/current"
settings=$root/var/lib/sokmo-installer/settings
cp "$settings" "$root/kept"
for damage in 's/^domain=.*/domain=/' 's/^domain=.*/domain=$(id).example.com/' 's/^email=.*/email=a b/' 's/^version=.*/version=latest/' '/^domain/d'; do
    sed "$damage" "$root/kept" >"$settings"
    answers new 'v1.1.0\n' 'refused setup'
done
# An address that an older installer took does not stop an update.
sed 's/^email=.*/email=me@example.com/' "$root/kept" >"$settings"
answers new 'v0.9.0\n' 'refused version'
rm "$settings"
answers new 'v1.1.0\n' 'refused setup'
cp "$root/kept" "$settings"
echo "ok: refuses anything but a newer version, and a panel without its settings"

wait_for_end() { until [[ -e $root/ended ]]; do command sleep 0.05; done; }
touch "$root/hold"
answers new 'v1.1.0\n' accepted
until [[ $(field step) == prepare ]]; do command sleep 0.05; done
status_is running prepare v1.0.0 "held"
answers new 'v1.1.0\n' 'refused busy'
answers new 'v1.2.0\n' 'refused busy'
if install_panel rebuilt; then die "an install over SSH ran next to an update"; fi
grep -q 'Another run of the installer' "$root/log" || die "wrong refusal"
# A run that never got the lock leaves the status of the other one alone.
if update_panel new v1.1.0; then die "two updates at once"; fi
if update_panel new v1.2.0; then die "two updates at once"; fi
[[ $(field state) == running ]] || die "a second run ended the status of the first"
rm "$root/hold"
wait_for_end
serves new "request"
status_is succeeded health v1.1.0 "request"
[[ $(sed 's/.*"state":"\([a-z]*\)","step":"\([a-z]*\)".*/\1 \2/' "$root/statuses" | uniq | tail -n 8 | tr '\n' ,) == \
    'running download,running verify,running prepare,running backup,running migrate,running restart,running health,succeeded health,' ]] ||
    die "steps: $(cat "$root/statuses")"
cmp "$root/statuses" "$root/statuses-on-disk" || die "a power cut could show an older step"
grep -q 'Sokmo v1.1.0 is installed' "$root/var/lib/sokmo-update/log" || die "the log is not complete"
if grep -q 'Download and check the signature' "$root/var/lib/sokmo-update/log"; then die "an update has the look of a terminal"; fi
for secret in "$(sed -n 's/^APP_KEY=//p' "$(panel)/shared/.env")" "$(cat "$PG/password")"; do
    if grep -qF "$secret" "$root/var/lib/sokmo-update/log"; then die "a secret is in the log"; fi
done
answers new 'v1.1.0\n' 'refused version'
no_leftovers "request"
echo "ok: updates on request, one at a time, with every step in order"

updatable "$work/ssh-first"
touch "$root/hold"
install_panel rebuilt &
ssh=$!
until grep -q 'Provision step' "$root/var/log/sokmo-install.log" 2>/dev/null; do command sleep 0.05; done
[[ $(printf 'v1.1.0\n' | bash "$root/usr/local/lib/sokmo-update/current/update.sh" request 2>/dev/null) == 'refused busy' ]] ||
    die "an update started during an install over SSH"
rm "$root/hold"
wait $ssh || die "the install over SSH failed"
[[ ! -e $root/var/lib/sokmo-update/status.json ]] || die "an install over SSH wrote a status"
echo "ok: refuses an update while an install over SSH runs"

# fails_at <step> <what>: the update stops there, and v1.0.0 goes on without a restart when
# nothing was switched yet.
fails_at() {
    local kept
    kept=$(find "$root/usr/local/lib/sokmo-update" "$root/etc/systemd" -type f -exec sha256sum {} + | sort)
    rm -f "$PG/migrations"
    if update_panel new v1.1.0; then die "$2 was accepted"; fi
    serves good "$2"
    status_is failed "$1" v1.0.0 "$2"
    no_leftovers "$2"
    [[ $(find "$root/usr/local/lib/sokmo-update" "$root/etc/systemd" -type f -exec sha256sum {} + | sort) == "$kept" ]] ||
        die "a failed update changed the updater or the units ($2)"
    if [[ $1 == download || $1 == verify ]]; then
        [[ ! -e $(panel)/releases/$(name new) ]] || die "unpacked: $2"
    fi
    [[ $1 == migrate || $1 == restart || $1 == health || ! -e $PG/migrations ]] || die "migrated: $2"
}
updatable "$work/bad"
new=$root/dist/new
rm "$new/$asset"
fails_at download "a release that is not there"
grep -q 'Download failed' "$root/var/lib/sokmo-update/log" || die "the log does not say why"
pack new v1.1.0
rm "$new/SHA256SUMS.sig"
fails_at download "a release without a signature"
pack new v1.1.0
echo changed >>"$new/SHA256SUMS"
fails_at verify "checksums changed after signing"
pack new v1.0.5
fails_at verify "a release signed as another version"
pack new v1.1.0
echo changed >>"$new/$asset"
fails_at verify "an archive changed after signing"
rm "$root/build/new/ops/update.sh"
pack new v1.1.0
fails_at verify "a release without an updater"
cp "$work/ops/update.sh" "$root/build/new/ops/"
pack new v1.1.0
echo "ok: a missing, unsigned, changed or renamed release is refused before it reaches the panel's folder"

echo 200000000 >"$root/free"
fails_at backup "a full disk"
grep -q 'Not enough disk space to save the database .*: 205 MB needed, 200 MB free' "$root/var/lib/sokmo-update/log" || die "unclear message"
rm "$root/free"
touch "$root/dump-fails"
fails_at backup "a failed pg_dump"
rm "$root/dump-fails"
[[ -z $(ls -A "$root/var/backups/sokmo") ]] || die "a broken backup was kept"
for bad in no-migrate:migrate no-start:restart broken:health redirects:health; do
    rm -rf "$root/build/new"
    cp -a "$root/build/${bad%:*}" "$root/build/new"
    pack new v1.1.0
    fails_at "${bad#*:}" "$bad"
done
for backup in "$root"/var/backups/sokmo/*; do
    [[ $(basename "$backup") =~ ^sokmo-[0-9]{8}T[0-9]{6}Z-v1\.0\.0\.dump$ ]] || die "backup name: $backup"
    private "$backup" "backup"
done
[[ $(stat -c %a "$root/var/backups/sokmo") == 700 ]] || die "the backup folder is not private"
rm "$root"/var/backups/sokmo/*
# Two from before the last good install, then five from tries that failed since.
touch -d 2020-01-01 "$root"/var/backups/sokmo/sokmo-2020010{1,2}T000000Z-v0.1.0.dump
touch "$root"/var/backups/sokmo/sokmo-2021010{1,2,3,4,5}T000000Z-v1.0.0.dump
install_panel rebuilt || die "an upgrade over SSH"
[[ $(backups) == "20210101 20210104 20210105 $(date -u +%Y)"* ]] || die "kept after failed tries: $(backups)"
install_panel rebuilt || die "a second upgrade over SSH"
[[ $(backups) != *20210101* && $(backups | wc -w) -eq 3 ]] || die "kept after a good install: $(backups)"
echo "ok: no backup, no migration; a bad release goes back; the last three backups and the clean one stay"

# A panel that moved here has its database and .env, and no settings until its first good upgrade.
updatable "$work/moved"
rm "$root/var/lib/sokmo-installer/settings"
for try in 1 2 3 4 5; do
    if install_panel no-migrate; then die "no-migrate was accepted"; fi
    # The names have seconds in them.
    rename_newest "$try"
done
[[ $(backups) == '20210101 20210103 20210104 20210105' ]] || die "kept without settings: $(backups)"
install_panel rebuilt || die "an upgrade without settings"
[[ ! -e $root/var/lib/sokmo-installer/first-backup ]] || die "the record of the clean backup stays"
install_panel rebuilt || die "a second upgrade"
[[ $(backups) != *20210101* ]] || die "the clean backup stays for ever: $(backups)"
echo "ok: the clean backup of a panel without settings stays until an upgrade worked"

# A restore (scripts/test-restore.sh) that was cut off after it had stopped the panel.
serving=$(readlink "$(panel)/current")
printf 'stage=switching\n' >"$root/var/lib/sokmo-installer/restoring"
if install_panel new; then die "an install during a restore was accepted"; fi
grep -q 'A restore of the panel was cut off. Run this first: .*restore.sh finish' "$root/log" || die "it does not say what to run"
[[ $(readlink "$(panel)/current") == "$serving" ]] || die "an install went on during a restore"
# This one never touched the panel, so an upgrade goes on.
printf 'stage=filling\n' >"$root/var/lib/sokmo-installer/restoring"
install_panel rebuilt || die "an install after a restore that changed nothing"
rm "$root/var/lib/sokmo-installer/restoring"
echo "ok: no install over a restore that was cut off"

# Somebody corrects the domain of a panel that is there.
updatable "$work/domain"
DOMAIN=right.example.com install_panel rebuilt || die "another domain"
[[ $(grep '^APP_URL=' "$(panel)/shared/.env") == APP_URL=https://right.example.com ]] || die "the panel still answers at the old domain"
grep -q '^right.example.com {' "$root/etc/caddy/sites/sokmo-panel.caddy" || die "the web server has the old domain"
grep -qx 'domain=right.example.com' "$root/var/lib/sokmo-installer/settings" || die "the settings have the old domain"
private "$(panel)/shared/.env" "another domain"
no_leftovers "another domain"
# A release that does not start keeps the panel at its old one.
if DOMAIN=wrong.example.com install_panel broken; then die "broken was accepted"; fi
[[ $(grep '^APP_URL=' "$(panel)/shared/.env") == APP_URL=https://right.example.com ]] || die "a failed run changed the domain"
# An update from the panel leaves an address that somebody wrote into .env, and says so.
sed -i 's|^APP_URL=.*|APP_URL=https://own.example.com|' "$(panel)/shared/.env"
build new 200 v1.1.0
update_panel new v1.1.0 || die "an update beside another APP_URL"
[[ $(grep '^APP_URL=' "$(panel)/shared/.env") == APP_URL=https://own.example.com ]] || die "an update changed APP_URL"
grep -q 'Run the installer again with --domain' "$root/var/lib/sokmo-update/log" || die "the update does not say that the domains differ"
echo "ok: --domain on a panel that is there changes the web server, APP_URL and the settings together"

# Cut off between APP_URL and the settings. The next run, over SSH without --domain or from the panel, ends that.
for next in ssh panel; do
    updatable "$work/domain-cut-$next"
    echo right.example.com >"$root/die-at-domain"
    if DOMAIN=right.example.com install_panel rebuilt; then die "the run was not cut off"; fi
    rm "$root/die-at-domain"
    grep -qx 'domain=panel.example.com' "$root/var/lib/sokmo-installer/settings" || die "cut off too late"
    if [[ $next == ssh ]]; then
        NO_DOMAIN=1 install_panel rebuilt || die "a run after the cut"
        grep -q 'changed the domain to right.example.com' "$root/log" || die "it does not say which domain it takes"
    else
        build new 200 v1.1.0
        update_panel new v1.1.0 || die "an update after the cut"
    fi
    [[ $(grep '^APP_URL=' "$(panel)/shared/.env") == APP_URL=https://right.example.com ]] || die "APP_URL has the old domain ($next)"
    grep -q '^right.example.com {' "$root/etc/caddy/sites/sokmo-panel.caddy" || die "the web server has the old domain ($next)"
    grep -qx 'domain=right.example.com' "$root/var/lib/sokmo-installer/settings" || die "the settings have the old domain ($next)"
    [[ ! -e $root/var/lib/sokmo-installer/domain-change ]] || die "the note stays ($next)"
done
echo "ok: a change of the domain that was cut off is finished by the next run"

updatable "$work/no-network"
touch "$root/no-network"
fails_at prepare "a step without a network"
rm "$root/no-network"
update_panel new v1.1.0 || die "the network is back"
echo "ok: a network that is away for a moment ends the update at once"

# The disk is full until the end, so the last good report has to stay.
updatable "$work/no-room"
rm -rf "$root/build/new"
cp -a "$root/build/no-migrate" "$root/build/new"
pack new v1.1.0
touch "$root/no-room-for-report"
ARCHIVE=new updater run v1.1.0 && die "no-migrate was accepted"
EXIT_STATUS=3 updater finish v1.1.0 && die "a report that was not written went unnoticed"
serves good "no room for the report"
status_is running migrate v1.0.0 "no room for the report"
no_leftovers "no room for the report"
rm "$root/no-room-for-report"
boot || die "boot"
status_is failed migrate v1.0.0 "room again"
echo "ok: a full disk keeps the last whole report"

# The databases do not change during an update. $root/packages is what dpkg has, with two holds of the owner.
with_databases() {
    updatable "$1"
    printf '%s\n' 'install installed curl' 'hold installed linux-generic' 'install installed postgresql-18' \
        'install installed postgresql-client-18' 'hold installed postgresql-common' >"$root/packages"
    {
        printf '%s\n' 'set -Eeuo pipefail' 'info() { :; }' 'warn() { echo "[warn] $*"; }' 'fail() { echo "$2"; exit "$1"; }' \
            'update_dir=none' 'source "$SELF" stubs'
        sed -n '/^held_list=/,/^info "Installing /p' ops/provision/02-packages.sh | sed -e '$d' -e 's#/var/lib/sokmo#$ROOT&#'
    } >"$root/build/new/ops/provision/02-packages.sh"
    grep -q 'apt_get -y upgrade' "$root/build/new/ops/provision/02-packages.sh" || die "the step has no upgrade"
    pack new v1.1.0
}
held() { sed -n 's/^hold [a-z]* //p' "$root/packages" | paste -sd' '; }
owner='linux-generic postgresql-common'
all='linux-generic postgresql-18 postgresql-client-18 postgresql-common'
only_owner() {
    [[ $(held) == "$owner" ]] || die "on hold $1: $(held)"
    [[ ! -e $root/var/lib/sokmo-held-packages ]] || die "the list stays $1"
}

with_databases "$work/held"
echo '[[ $(sed -n "s/^hold [a-z]* //p" "$ROOT/packages" | wc -l) == 4 ]] || exit 9' >"$root/at-upgrade"
update_panel new v1.1.0 || die "an update beside a database"
only_owner "after an update"
[[ ! -e $root/later ]] || die "something is left for later"

# The power goes in the middle, and one of the packages is gone since.
with_databases "$work/held-cut"
echo 'kill -KILL 0' >"$root/at-upgrade"
if ARCHIVE=new updater run v1.1.0; then die "still alive"; fi
[[ $(held) == "$all" ]] || die "killed too early: $(held)"
sed -i '/postgresql-client-18/d' "$root/packages"
boot || die "boot with packages on hold"
only_owner "after a power cut"

# Nobody could look which ones are on hold, so the list has to stay.
with_databases "$work/held-filter"
echo 'kill -KILL 0' >"$root/at-upgrade"
if ARCHIVE=new updater run v1.1.0; then die "still alive"; fi
touch "$root/filter-fails"
boot || die "boot without a filter"
[[ $(held) == "$all" && -s $root/var/lib/sokmo-held-packages && -f $root/later ]] || die "an error counts as nothing on hold"
rm "$root/filter-fails" "$root/at-upgrade"
update_panel new v1.1.0 || die "an update after the filter failed"
only_owner "after a filter that failed"

# apt is busy at that moment. A later try waits for an update that needs the hold.
with_databases "$work/held-busy"
echo 'kill -KILL 0' >"$root/at-upgrade"
if ARCHIVE=new updater run v1.1.0; then die "still alive"; fi
echo 1 >"$root/apt-busy"
boot || die "boot while apt is busy"
[[ $(held) == "$all" ]] || die "apt was not busy"
later() { alone bash -c "$(cat "$root/later")" >>"$root/log" 2>&1; }
[[ -f $root/later ]] || die "nothing tries again"
exec 8>"$root/var/lib/sokmo-installer/lock"
flock 8
if later; then die "it did not wait for the update"; fi
[[ $(held) == "$all" ]] || die "an update lost its hold"
exec 8>&-
echo 1 >"$root/apt-busy"
if later; then die "a busy apt went unnoticed"; fi
later || die "the later try"
only_owner "after a later try"
exec 8>"$root/var/lib/sokmo-installer/lock"
flock 8
later || die "without a list it needs the lock"
exec 8>&-
only_owner "after one more try"

# Step 2 can run alone, without the lock. A later try of an earlier run could then take away its new list.
with_databases "$work/held-alone"
echo 'kill -KILL 0' >"$root/at-upgrade"
if ARCHIVE=new updater run v1.1.0; then die "still alive"; fi
echo 1 >"$root/apt-busy"
boot || die "boot while apt is busy"
[[ -f $root/later ]] || die "nothing tries again"
echo '[[ ! -e $ROOT/later ]] || exit 9' >"$root/at-upgrade"
update_panel new v1.1.0 || die "a later try was still there during the upgrade"
only_owner "after a step that found a later try"

# The later try has the lock just when an update that was cut off has to go back.
for holder in retry install; do
    with_databases "$work/held-lock-$holder"
    touch "$root/die-at-health"
    if ARCHIVE=new updater run v1.1.0; then die "still alive"; fi
    rm "$root/die-at-health"
    [[ -d $root/var/lib/sokmo-installer/previous ]] || die "killed too early"
    seconds=2
    [[ $holder == retry ]] || seconds=60
    flock "$root/var/lib/sokmo-installer/lock" sleep "$seconds" &
    pid=$!
    until ! flock -n "$root/var/lib/sokmo-installer/lock" true; do command sleep 0.05; done
    EXIT_STATUS=9 updater finish v1.1.0 || die "finish beside a $holder"
    if [[ $holder == retry ]]; then
        wait "$pid"
        serves good "a retry that had the lock"
        status_is failed health v1.0.0 "a retry that had the lock"
        no_leftovers "a retry that had the lock"
    else
        # A real install takes care of the rollback itself.
        [[ -d $root/var/lib/sokmo-installer/previous && $(field state) == failed ]] || die "finish worked beside an install"
        pkill -P "$pid" || true
        wait "$pid" || true
    fi
done
# An update that began during the wait keeps its status.
flock "$root/var/lib/sokmo-installer/lock" sleep 60 &
pid=$!
until ! flock -n "$root/var/lib/sokmo-installer/lock" true; do command sleep 0.05; done
status=$root/var/lib/sokmo-update/status.json
sed -i 's/"state":"failed"/"state":"running"/' "$status"
EXIT_STATUS=9 updater finish v1.1.0 &
waits=$!
command sleep 3
sed -i 's/"started_at":[0-9]*/"started_at":1700000000/' "$status"
wait "$waits" || die "finish beside a new update"
[[ $(field state) == running ]] || die "finish ended the status of a new update"
# One that ended well during the wait stays so. At a start of the server it can run beside `finish`.
EXIT_STATUS=9 updater finish v1.1.0 &
waits=$!
command sleep 3
sed -i 's/"state":"running"/"state":"succeeded"/' "$status"
wait "$waits" || die "finish beside an update that ended"
[[ $(field state) == succeeded ]] || die "finish wrote over an update that ended well"
pkill -P "$pid" || true
wait "$pid" || true

# A signal and a failed upgrade, while apt goes on without the step and keeps its lock.
for end in 'kill -TERM $$' 'return 100'; do
    with_databases "$work/held-end"
    printf 'echo 50 >"$ROOT/apt-busy"\n%s\n' "$end" >"$root/at-upgrade"
    if update_panel new v1.1.0; then die "accepted: $end"; fi
    [[ $(held) == "$all" && -f $root/later ]] || die "nothing tries again after: $end"
    rm "$root/apt-busy"
    later || die "the later try after: $end"
    only_owner "after: $end"
    rm -rf "$root"
done

# The next update starts before that, and apt is busy only at its first try. There is a new package too.
with_databases "$work/held-next"
echo 'kill -KILL 0' >"$root/at-upgrade"
if ARCHIVE=new updater run v1.1.0; then die "still alive"; fi
rm "$root/at-upgrade"
echo 'install installed postgresql-19' >>"$root/packages"
echo 1 >"$root/apt-busy"
update_panel new v1.1.0 || die "an update after a power cut"
[[ ! -e $root/apt-busy ]] || die "apt was never busy"
only_owner "after the next update"
echo "ok: the database packages lose the hold of an update, however it ends, and the owner's own holds stay"

# One scheduler, wherever a run is cut off: cron leaves out names with a dot.
one_scheduler() {
    local found
    found=$(find "$root/etc/cron.d" -type f ! -name '*.*' -printf '%f ')
    [[ $found == 'sokmo-panel ' ]] || die "cron runs $found($1)"
}
updatable "$work/cron"
echo schedule:run >"$root/die-at-cron"
if install_panel rebuilt; then die "still alive"; fi
one_scheduler "a new file"
rm "$root/die-at-cron"
boot || die "boot after a new cron file"
one_scheduler "boot"
no_leftovers "a new cron file"
echo '# old' >>"$root/etc/cron.d/sokmo-panel"
echo '# old' >"$root/die-at-cron"
if install_panel broken; then die "still alive"; fi
one_scheduler "an old file that comes back"
rm "$root/die-at-cron"
# An installer from before this one left its file.
cp "$root/etc/cron.d/sokmo-panel" "$root/etc/cron.d/sokmo-panel-new"
boot || die "boot after an old cron file"
one_scheduler "boot with two files"
no_leftovers "an old cron file"
cp "$root/etc/cron.d/sokmo-panel" "$root/etc/cron.d/sokmo-panel-new"
install_panel rebuilt || die "an install beside two cron files"
one_scheduler "an install with two files"
echo "ok: the scheduler has one file, wherever a run is cut off"

# A lost connection or a second Ctrl+C sends more than one signal, and one can come just when a step fails. The
# clean-up still runs to its end.
for late in HUP INT TERM; do
    for first in 'TERM while files change' 'a step that fails'; do
        updatable "$work/late"
        echo '# old' >>"$root/etc/systemd/system/sokmo-worker.service"
        status=0
        if [[ $first == TERM* ]]; then
            touch "$root/term-at-restart"
            LATE=$late install_panel rebuilt || status=$?
            [[ $status == 143 && ! -e $root/term-at-restart ]] || die "$first, then $late: ended with $status"
        else
            LATE=$late install_panel broken || status=$?
            [[ $status == 3 ]] || die "$first, then $late: ended with $status"
        fi
        [[ -e $root/late ]] || die "$first: no $late"
        serves good "$first, then $late"
        grep -q '# old' "$root/etc/systemd/system/sokmo-worker.service" || die "the old unit is not back after $first, then $late"
        no_leftovers "$first, then $late"
        rm -rf "$root"
    done
done
echo "ok: a signal that comes during the clean-up does not end it"

# The panel's user plants symlinks. Root must not write through them.
updatable "$work/links"
mkdir "$root/outside"
for planted in shared/storage/logs shared/.env releases shared; do
    mv "$(panel)/$planted" "$root/moved"
    ln -s "$root/outside" "$(panel)/$planted"
    if update_panel new v1.1.0; then die "followed $planted"; fi
    [[ $(field state) == failed && $(field step) == prepare && -z $(ls -A "$root/outside") ]] || die "planted $planted: $(field step)"
    rm "$(panel)/$planted"
    mv "$root/moved" "$(panel)/$planted"
done
fresh "$work/guard"
build new 200 v1.1.0
export GUARD=1
install_panel good || die "guarded install"
update_panel new v1.1.0 || die "guarded update"
if install_panel broken; then die "guarded rollback"; fi
serves new "guarded rollback"
unset GUARD
[[ ! -e $root/root-writes ]] || die "root writes in the panel's home: $(sort -u "$root/root-writes")"
echo "ok: root writes nothing in the panel's home and follows no symlink"

# The release brings another installer and updater, which replace the running ones.
updatable "$work/differs"
sed -i '/^    step prepare/i\    info "This is the new installer"' "$root/build/new/ops/install.sh"
echo '# newer' >>"$root/build/new/ops/update.sh"
pack new v1.1.0
update_panel new v1.1.0 || die "an update with another installer"
grep -q 'This is the new installer' "$root/var/lib/sokmo-update/log" || die "the old installer did the work"
status_is succeeded health v1.1.0 "another installer"
for file in install.sh update.sh; do
    cmp "$root/build/new/ops/$file" "$root/usr/local/lib/sokmo-update/current/$file" || die "the updater was not replaced"
done
(($(find "$root/usr/local/lib/sokmo-update" -type d -mindepth 1 | wc -l) == 1)) || die "an old updater stays"
echo "ok: the new release's own installer does the work and replaces the updater"
source scripts/test-installer-restore.sh

# From a prerelease to its release, which is newer. The other way round is not.
fresh "$work/prerelease"
rm -rf "$root/dist/good"
build good 200 v1.1.0-rc.1
VERSION=v1.1.0-rc.1 install_panel good || die "prerelease"
build new 200 v1.1.0
answers new 'v1.0.9\n' 'refused version'
update_panel new v1.1.0 || die "from a prerelease"
serves new "from a prerelease"
[[ $(field from) == v1.1.0-rc.1 && $(field state) == succeeded ]] || die "prerelease status"
echo "ok: updates from a prerelease to its release"

# An upgrade over SSH that lost power. The boot unit goes back and writes no status.
updatable "$work/ssh-boot"
touch "$root/die-at-health"
if install_panel rebuilt; then die "still alive"; fi
rm "$root/die-at-health"
serves rebuilt "power cut"
boot || die "boot"
serves good "boot after an SSH upgrade"
no_leftovers "boot after an SSH upgrade"
[[ ! -e $root/var/lib/sokmo-update/status.json ]] || die "boot wrote a status for an SSH upgrade"
echo "ok: a restart in the middle of an upgrade over SSH goes back too"

# The server has the updater of a release that does not know the note about the site. The power goes when
# the new site is there and not loaded.
updatable "$work/first-with-note"
sed -i '/^    put_site_back$/d' "$root/usr/local/lib/sokmo-update/current/install.sh"
site=$root/etc/caddy/sites/sokmo-panel.caddy
cp "$work/old.caddy" "$site"
touch "$root/die-at-reload"
if install_panel rebuilt; then die "still alive"; fi
rm "$root/die-at-reload"
if cmp -s "$work/old.caddy" "$site"; then die "killed too early"; fi
boot || die "boot"
cmp -s "$work/old.caddy" "$site" || die "the updater of the release before did not bring the old site back"
no_leftovers "boot after the first upgrade with a note"
echo "ok: the first upgrade that keeps a note already goes back after a power cut"

# The real ss and /proc, with python as the panel.
if [[ $(uname) == Linux ]] && command -v python3 >/dev/null; then
    (
        # shellcheck source=/dev/null
        source ops/install.sh
        trap - ERR
        problem=
        # Another run of this test can be going on.
        port=$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
        app_dir=$work/linux
        mkdir -p "$app_dir"/releases/{one,two} "$work/www"
        touch "$work/www/up"
        ln -s "$(readlink -f "$(command -v python3)")" "$app_dir/releases/one/sokmo"
        ln -s /bin/true "$app_dir/releases/two/sokmo"
        "$(readlink -f "$(command -v python3)")" -m http.server --bind 127.0.0.1 --directory "$work/www" "$port" >/dev/null 2>&1 &
        web=$!
        trap 'kill $web' EXIT
        main_pid=$web
        systemctl() { if [[ $1 == show ]]; then echo "$main_pid"; fi; }
        wait_until_up one || die "real check: $problem"
        if is_up two; then die "real check: accepted another release"; fi
        rm "$work/www/up"
        mkdir "$work/www/up"
        if is_up one; then die "real check: accepted a redirect"; fi
        [[ $problem == *301* ]] || die "real check: $problem"
        main_pid=$$
        ln -sfn "$(readlink -f "/proc/$$/exe")" "$app_dir/releases/two/sokmo"
        if is_up two; then die "real check: accepted another program's port"; fi
        [[ $problem == *listens* ]] || die "real check: $problem"
    )
    echo "ok: the health check works with the real ss and /proc"
fi

# Each sweep has its own folder, so they can run side by side.
pids=()
for scenario in install upgrade update; do
    for signal in KILL TERM; do
        (
            work=$work/$scenario.$signal
            mkdir "$work"
            ln -s ../ops "$work/ops"
            sweep "$scenario" "$signal"
        ) &
        pids+=($!)
    done
done
(
    work=$work/power-cut
    mkdir "$work"
    ln -s ../ops "$work/ops"
    sweep_boot
) &
pids+=($!)
for pid in "${pids[@]}"; do wait "$pid"; done
