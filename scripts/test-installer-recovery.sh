#!/usr/bin/env bash
# Runs the installer's main() against a temporary directory with stubbed system commands, and stops
# it at every single command. A rerun must finish the job with the same credentials, and a failed
# upgrade must leave the previous build running. Needs bash 5 and GNU tools, but no root.
#
#   scripts/test-installer-recovery.sh          every scenario
#   STEP=7 START=3 scripts/test-installer-recovery.sh   stop at commands 3, 10, 17 … only (quicker)
# The stubs below are called by the installer, which ShellCheck cannot see.
# shellcheck disable=SC2317,SC2329
set -Eeuo pipefail
cd "$(dirname "$0")/.."

# --- One installer run -----------------------------------------------------------------------
# run <root> <archive> [signal] [n]: installs dist/<archive>, and sends the signal at command n.
if [[ ${1:-} == run ]]; then
    root=$2 archive=$3 stop_signal=${4:-} stop_at=${5:-0}
    pg=$root/pg
    # The same script with its absolute paths moved under $root.
    sed -E -e '/^main "\$@"$/d' \
        -e "s#/(etc/systemd|etc/cron\.d|etc/caddy|var/lib/sokmo-installer|home/|proc/\\$)#$root/\1#g" \
        -e "s#/root/#$root/root/#g" ops/install.sh >"$root/installer.$$"
    # shellcheck source=/dev/null
    source "$root/installer.$$"
    rm "$root/installer.$$"

    check_server() { :; }
    run_provision_steps() { :; }
    download_release() {
        cp -a "$root/dist/$archive" "$1/release"
        printf '%s' "$archive" | sha256sum | cut -d' ' -f1 >"$1/checksum"
    }
    id() { if [[ $1 == -nG ]]; then echo sokmo-panel; else [[ -f $root/user ]]; fi; }
    useradd() { touch "$root/user"; }
    chown() { :; }
    flock() { :; }
    sleep() { :; }
    caddy() { [[ ! -f $root/caddy-fails ]] || { echo bad; return 1; }; }
    install() {
        local args=()
        while (($# > 0)); do
            case $1 in -o | -g) shift 2 ;; *) args+=("$1"); shift ;; esac
        done
        command install "${args[@]}"
    }
    runuser() { shift 3; "$@"; }
    # Keeps what PostgreSQL would: a role password and a database, each committed on its own.
    psql() {
        local sql
        case "$*" in
            *pg_database*) if [[ -d $pg/db ]]; then echo 1; else echo 0; fi ;;
            *pg_tables*) if [[ -f $pg/db/key ]]; then echo 9; else echo 0; fi ;;
            *)
                sql=$(cat)
                [[ $sql =~ \\set\ pw\ \'([0-9a-f]+)\' ]]
                printf '%s' "${BASH_REMATCH[1]}" >"$pg/password"
                [[ ! -f $root/psql-fails ]] || return 1
                mkdir -p "$pg/db"
                ;;
        esac
    }
    # A restarted service runs what `current` points at. The web server gets process 4242.
    systemctl() {
        local unit
        [[ $1 != --no-block ]] || shift
        case $1 in
            restart)
                for unit in "${@:2}"; do
                    rm -f "$root/running/$unit"
                    [[ $unit != sokmo-web.service ]] || rm -f "$root/proc/4242/exe"
                    [[ -f $root/etc/systemd/system/$unit ]] || return 1
                    [[ ! -f $app_dir/current/no-start ]] || return 1
                    basename "$(readlink "$app_dir/current")" >"$root/running/$unit"
                    [[ $unit != sokmo-web.service ]] ||
                        ln -s "$(readlink -f "$app_dir/current/sokmo")" "$root/proc/4242/exe"
                done
                ;;
            is-active) [[ -f $root/running/sokmo-web.service ]] ;;
            show) echo 4242 ;;
            *) ;;
        esac
    }
    ss() {
        [[ $* == "-Hltnp src 127.0.0.1:8000" ]]
        printf 'LISTEN 0 1024 127.0.0.1:8000 0.0.0.0:* users:(("sokmo",pid=%s,fd=9))\n' \
            "$(cat "$root/listener" 2>/dev/null || echo 4242)"
    }
    curl() {
        [[ $* != *" -L"* && $* == *http://127.0.0.1:8000/up ]]
        cat "$root/proc/4242/exe.status" 2>/dev/null || cat "$(dirname "$(readlink "$root/proc/4242/exe")")/status"
    }

    # One dot per command, in a file: subshells and both ends of a pipe count too.
    if [[ -n $stop_signal ]]; then
        rm -f "$root/stopped"
        : >"$root/commands"
        stop() {
            local dots=
            [[ ! -e $root/stopped ]] || return 0
            printf . >>"$root/commands"
            read -r dots <"$root/commands" || true
            if ((${#dots} >= stop_at)); then
                : >"$root/stopped"
                kill "-$stop_signal" $$ "$BASHPID"
            fi
        }
        set -T
        trap stop DEBUG
    fi
    main --version v1.0.0 --domain "${DOMAIN:-panel.example.com}"
    exit
fi

# --- Checks ----------------------------------------------------------------------------------
if ((BASH_VERSINFO[0] < 5)) || ! mv --version >/dev/null 2>&1; then
    echo "This test needs bash 5 and GNU coreutils; CI runs it on Ubuntu." >&2
    exit 1
fi
work=$(mktemp -d)
work=$(readlink -f "$work")
trap 'rm -rf "$work"' EXIT
self=$PWD/scripts/test-installer-recovery.sh

die() {
    printf 'FAILED: %s\n' "$*" >&2
    [[ ! -f $root/log ]] || tail -n 25 "$root/log" >&2
    exit 1
}
# build <name> <status>: a release whose /up answers with that status.
build() {
    local dir=$root/dist/$1
    mkdir -p "$dir"/{public,resources/views}
    echo "$2" >"$dir/status"
    cat >"$dir/sokmo" <<'BIN'
#!/bin/sh
case "$1" in
    key:generate) printf 'base64:%s=\n' "$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')" ;;
    # Data is written with the key of the first migration; another key or password cannot read it.
    migrate)
        [ ! -f migrate-fails ] || exit 1
        key=$(sed -n 's/^APP_KEY=//p' .env)
        password=$(sed -n 's|.*postgres://sokmo:\(.*\)@.*|\1|p' .env)
        [ "$password" = "$(cat "$PG/password")" ] || exit 1
        [ -f "$PG/db/key" ] || printf '%s' "$key" >"$PG/db/key"
        [ "$key" = "$(cat "$PG/db/key")" ] ;;
esac
BIN
    chmod 755 "$dir/sokmo"
}
fresh() {
    root=$1
    export PG=$root/pg
    mkdir -p "$root"/{dist,root,home,running,pg,var/lib,proc/4242,etc/{systemd/system,cron.d,caddy/sites}}
    build good 200
    build rebuilt 200
    build redirects 302
    build broken 500
    build no-start 200
    touch "$root/dist/no-start/no-start"
    build no-migrate 200
    touch "$root/dist/no-migrate/migrate-fails"
}
# The outer redirection hides bash's own "Killed" lines.
install_panel() { bash "$self" run "$root" "$@" >"$root/log" 2>&1; } 2>/dev/null
panel() { printf '%s/home/sokmo-panel/panel' "$root"; }
name() { printf 'v1.0.0-%s' "$(printf '%s' "$1" | sha256sum | cut -c1-12)"; }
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
    found=$(find "$(panel)" "$root/var/lib/sokmo-installer" "$root/root" \( -name '*.tmp.*' -o -name '.env.*' \
        -o -name 'previous*' -o -name 'sokmo-release.*' \) 2>/dev/null || true)
    [[ -z $found ]] || die "left behind ($1): $found"
}
private() { [[ $(stat -c %a "$1") == 600 ]] || die "$1 is not mode 600 ($2)"; }

# sweep <scenario> <signal>: stops the scenario at command 1, 2, 3 … until it runs to its end.
sweep() {
    local scenario=$1 signal=$2 n=${START:-1} file
    root=$work/$scenario-$signal
    rm -rf "$work/template"
    fresh "$work/template"
    if [[ $scenario == upgrade ]]; then
        install_panel good || die "first install"
        # Units of the old release, which a rollback has to bring back.
        echo '# old' >>"$root/etc/systemd/system/sokmo-worker.service"
        echo '# old' >>"$root/etc/cron.d/sokmo-panel"
        # It is from before the maintenance worker.
        rm "$root/etc/systemd/system/sokmo-maintenance.service" "$root/running/sokmo-maintenance.service"
    fi
    while :; do
        root=$work/$scenario-$signal
        rm -rf "$root"
        mkdir "$root"
        cp -a "$work/template/." "$root/"
        # The template's absolute links point into the template.
        while IFS= read -r file; do
            ln -sfn "$(readlink "$file" | sed "s#^$work/template#$root#")" "$file"
        done < <(find "$root" -type l)
        export PG=$root/pg
        if install_panel rebuilt "$signal" "$n"; then break; fi
        [[ -e $root/stopped ]] || die "$scenario failed by itself, before command $n"
        "after_$scenario" "$signal at command $n"
        n=$((n + ${STEP:-1}))
    done
    ((n > 100)) || die "$scenario ended after only $n commands"
    serves rebuilt "$scenario, not stopped"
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
touch "$root/caddy-fails"
if install_panel rebuilt; then die "a Caddy failure was ignored"; fi
serves rebuilt "Caddy failure after a healthy start"
rm "$root/caddy-fails"
echo "ok: redirects, errors, a dead service and another listener all go back to the running build"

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

# The real ss and /proc, with python as the panel.
if [[ $(uname) == Linux ]] && command -v python3 >/dev/null; then
    (
        sed '/^main "\$@"$/d' ops/install.sh >"$work/installer"
        # shellcheck source=/dev/null
        source "$work/installer"
        trap - ERR
        problem=
        app_dir=$work/linux port=8765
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
for scenario in install upgrade; do
    for signal in KILL TERM; do
        (
            work=$work/$scenario.$signal
            mkdir "$work"
            sweep "$scenario" "$signal"
        ) &
        pids+=($!)
    done
done
for pid in "${pids[@]}"; do wait "$pid"; done
