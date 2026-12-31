#!/usr/bin/env bash
# Takes a panel back to a backup with ops/restore.sh: a real PostgreSQL of its own in a temporary directory,
# and a small panel that reads its database. Needs bash 5, flock, GNU tools and PostgreSQL, but no root.
# The scripts call the stubs, which ShellCheck cannot see.
# shellcheck disable=SC2016,SC2034,SC2154,SC2317,SC2329
set -Eeuo pipefail

if [[ ${1:-} == stubs ]]; then
    runuser() {
        if [[ $2 == sokmo-panel && $4 == timeout && ${!#} == route:list ]]; then
            echo "$PWD" >>"$ROOT/settings-check"
        fi
        shift 3
        [[ $1 != psql || ! -f $ROOT/down ]] || return 2
        "$@"
    }
    pgrep() { return 1; }
    ss() { [[ $* != *:18000 ]] || echo 'LISTEN 0 128 127.0.0.1:18000'; }
    # The panel starts with the release that `current` leads to, which has to belong to the database.
    systemctl() {
        local unit release sites
        [[ $1 != --quiet ]] || shift
        [[ $1 == daemon-reload ]] || echo "$*" >>"$ROOT/systemctl"
        for unit in "${@:2}"; do
            case $1 in
                stop) rm -f "$ROOT/running/$unit" ;;
                disable) rm -f "$ROOT/enabled/$unit" ;;
                enable) touch "$ROOT/enabled/$unit" ;;
                start)
                    release=$(basename "$(readlink "$app_dir/current")")
                    sites=$(psql -XAtd sokmo -c 'SELECT count(*) FROM sites')
                    [[ $release-$sites == v0.1.0-*-1 || $release-$sites == v0.2.0-*-3 ]] || echo "$unit $release $sites" >>"$ROOT/mixed"
                    # The web server sends people to port 8000.
                    if [[ $unit == sokmo-restore.service ]]; then
                        grep -q 'SERVER_PORT=18[0-9]* ' "$ROOT/run/systemd/system/$unit" || echo "$unit is open to people" >>"$ROOT/mixed"
                    # With the restored database only when nothing takes it away again.
                    elif ((sites == 1)) && grep -qs '^stage=switching' "$ROOT/var/lib/sokmo-installer/restoring"; then
                        echo "$unit is open to people, and what they do can still be undone" >>"$ROOT/mixed"
                    # A new update could write its report now, and going on after a stop would clear it.
                    elif ((sites == 1)) && grep -qs '^stage=opening' "$ROOT/var/lib/sokmo-installer/restoring"; then
                        echo "$unit starts while the update report can still go" >>"$ROOT/mixed"
                    fi
                    # Nothing starts with work of then.
                    if ((sites == 1)) && [[ ! -f $app_dir/current/from-before && $(psql -XAtd sokmo -c 'SELECT count(*) FROM waiting') != 0 ]]; then
                        echo "$unit finds work that ended long ago" >>"$ROOT/mixed"
                    fi
                    echo "$release" >"$ROOT/running/$unit"
                    ;;
                *) ;;
            esac
        done
    }
    # Healthy, as the real check says, although the database may be anything.
    is_up() {
        problem="$web_unit does not run"
        [[ -e $ROOT/running/$web_unit.service ]] || return 1
        problem="/up answered with status 500, not 200"
        [[ ! -f $app_dir/releases/$1/broken ]] && return
        [[ ! -f $ROOT/then-down ]] || touch "$ROOT/down"
        return 1
    }
    sleep() { :; }
    # This signal comes just when the clean-up begins, before it can ignore any.
    if [[ -n ${LATE:-} ]]; then
        trap() {
            if [[ ${FUNCNAME[1]:-} == go_back ]]; then
                : >"$ROOT/late"
                kill "-$LATE" $$
            fi
            # shellcheck disable=SC2064
            builtin trap "$@"
        }
    fi
    # Gets a signal at command STOP_AT. One dot per command, in a file: subshells and pipes count too.
    if [[ -n ${STOP_AT:-} ]]; then
        : >"$ROOT/commands"
        stop() {
            local dots=
            [[ ! -e $ROOT/stopped ]] || return 0
            printf . >>"$ROOT/commands"
            read -r dots <"$ROOT/commands" || true
            ((${#dots} >= STOP_AT)) || return 0
            : >"$ROOT/stopped"
            # Both halves of a pipe can come here at once, and then the script gets two.
            kill "-$STOP_WITH" $$
            (($$ == BASHPID)) || kill "-$STOP_WITH" "$BASHPID"
        }
        set -T
        trap stop DEBUG
    fi
    return 0
fi

if ((BASH_VERSINFO[0] < 5)) || ! mv --version >/dev/null 2>&1 || ! command -v flock >/dev/null; then
    echo "This test needs bash 5, flock and GNU coreutils; CI runs it on Ubuntu." >&2
    exit 1
fi
if ! command -v initdb >/dev/null; then
    for folder in /usr/lib/postgresql/*/bin; do PATH=$folder:$PATH; done
fi
cd "$(dirname "$0")/.."
# The path of a socket has a limit of about 100 bytes.
work=$(readlink -f "$(mktemp -d /tmp/sokmo.XXXXXX)")
trap 'pg_ctl -D "$work/cluster" -m immediate stop >/dev/null 2>&1 || true; rm -rf "$work"' EXIT
export SELF=$PWD/scripts/test-restore.sh ROOT=$work/root PGHOST=$work PGPORT=54329 PGUSER=postgres
unset PGDATABASE PGPASSWORD DATABASE_URL
die() {
    printf 'FAILED: %s\n' "$*" >&2
    tail -n 25 "$work/log" >&2
    exit 1
}
# As the package of Ubuntu makes one with LANG=C. The panel's database is in UTF-8 on it, and stays so.
initdb -D "$work/cluster" -U postgres -A trust --locale=C >/dev/null
pg_ctl -D "$work/cluster" -w -l "$work/postgresql.log" -o "-c listen_addresses='' -k $work -p $PGPORT -c fsync=off" start >/dev/null

mkdir -p "$work/ops" "$ROOT"/{etc/systemd/system,etc/cron.d,run/systemd/system,var/lib/sokmo-installer,var/lib/sokmo-update,var/backups/sokmo,running,enabled} \
    "$ROOT/home/sokmo-panel/panel/releases" "$ROOT/home/sokmo-panel/panel/shared"
sed -E -e 's|^# ops/update\.sh and ops/restore\.sh read this file.*|source "$SELF" stubs|' \
    -e 's#/(etc/systemd|etc/cron.d|var/lib/sokmo|var/backups|home/)#$ROOT/\1#g' ops/install.sh >"$work/ops/install.sh"
grep -q '^source "$SELF" stubs$' "$work/ops/install.sh"
sed -E -e 's#/(etc/systemd|etc/cron.d|run/systemd)#$ROOT/\1#g' -e 's/\$EUID -eq 0/0 -eq 0/' ops/restore.sh >"$work/ops/restore.sh"
cp ops/update.sh "$work/ops/"
settings=$ROOT/var/lib/sokmo-installer/settings
report=$ROOT/var/lib/sokmo-update/status.json
success='{"state":"succeeded","serving":"v0.2.0"}'
echo "$success" >"$report"
printf 'domain=panel.example.com\nemail=\nversion=v0.2.0\n' >"$settings"
touch "$ROOT/etc/cron.d/sokmo-panel"
echo 'APP_NAME=Sokmo' >"$ROOT/home/sokmo-panel/panel/shared/.env"
panel=$ROOT/home/sokmo-panel/panel backups=$ROOT/var/backups/sokmo
for unit in web worker maintenance background; do touch "$ROOT/etc/systemd/system/sokmo-$unit.service"; done
printf '[Service]\nExecStart=/usr/bin/env SERVER_HOST=127.0.0.1 SERVER_PORT=8000 %s\n\n[Install]\nWantedBy=multi-user.target\n' \
    "$panel/current/sokmo" >"$ROOT/etc/systemd/system/sokmo-web.service"

# build <release>: a panel that knows two migrations, as `migrate:status` prints them.
build() {
    mkdir -p "$panel/releases/$1"
    ln -s "$panel/shared/.env" "$panel/releases/$1/.env"
    cat >"$panel/releases/$1/sokmo" <<'BIN'
#!/bin/sh
case "$*" in
    route:list)
        if grep -q '^APP_NAME="unfinished$' .env; then
            echo unfinished
            echo unfinished >&2
            exit 1
        fi
        exit 0 ;;
    list)
        [ ! -f "${0%/*}/cannot-list" ] || exit 1
        [ ! -f "${0%/*}/lists-nothing" ] || exit 0
        printf '  migrate:status        Show which migrations ran\n'
        [ -f "${0%/*}/from-before" ] || printf '  sokmo:after-restore   End what was unfinished\n'
        exit ;;
    help*) [ ! -f "${0%/*}/cannot-list" ]; exit ;;
    sokmo:after-restore)
        [ ! -f "${0%/*}/cannot-end" ] || exit 1
        psql -XqAtd sokmo -c "DELETE FROM waiting RETURNING kind || ': 1'"
        exit ;;
esac
[ "$1" = migrate:status ] || exit 1
for name in one two three; do
    found=$(psql -XAtd sokmo -c "SELECT count(*) FROM migrations WHERE migration = '$name'") || exit 1
    if [ "$found" = 1 ]; then echo "$name   1   ran"; elif [ "$name" = three ]; then echo "$name       pending"; else echo "$name       pending, out of order"; fi
done
BIN
    chmod 755 "$panel/releases/$1/sokmo"
}
old=v0.1.0-0123456789ab new=v0.2.0-ba9876543210
build v0.1.0-111111111111
touch -d 2020-01-01 "$panel/releases/v0.1.0-111111111111"
build $old
build $new
ln -s "releases/$new" "$panel/current"

sql() { psql -XqAtd "$1" -v ON_ERROR_STOP=1 -c "$2"; }
# The installer's own function makes the panel's database.
bash -c 'set -Eeuo pipefail; source "$SELF" stubs; db=sokmo; source <(sed -n "/^psql_admin() {/p; /^create_database() {/,/^}/p" ops/install.sh); create_database 0123456789abcdef'
like() { sql postgres "SELECT pg_encoding_to_char(encoding), datcollate, datlocprovider, coalesce(to_jsonb(d)->>'datlocale', to_jsonb(d)->>'daticulocale') FROM pg_database d WHERE datname = 'sokmo'"; }
[[ $(like) == 'UTF8|C.UTF-8|c|' ]] || die "the installer made another database: $(like)"
# A restore has to follow this one, whatever the cluster has: here a person moved the panel to a locale of ICU.
sql postgres 'DROP DATABASE sokmo'
sql postgres "CREATE DATABASE sokmo OWNER sokmo TEMPLATE template0 ENCODING 'UTF8' LOCALE_PROVIDER icu ICU_LOCALE 'sv-SE'"
was=$(like)
sql sokmo "CREATE TABLE migrations (migration text); INSERT INTO migrations VALUES ('one'), ('two'), ('three');
    CREATE TABLE sites (id bigserial PRIMARY KEY, name text); INSERT INTO sites (name) VALUES ('shop');
    CREATE TABLE waiting (kind text); INSERT INTO waiting VALUES ('backups'), ('deploys');
    ALTER TABLE migrations OWNER TO sokmo; ALTER TABLE sites OWNER TO sokmo"
backup=sokmo-20261222T081500Z-v0.1.0.dump
pg_dump --format=custom sokmo >"$backups/$backup"
# After the backup: another site, a new table and a newer version.
sql sokmo "INSERT INTO sites (name) VALUES ('docs'), ('blog'); CREATE TABLE later (id serial); INSERT INTO later DEFAULT VALUES"

restore() { bash "$work/ops/restore.sh" "$@" >"$work/log" 2>&1; }
databases() { sql postgres "SELECT datname FROM pg_database WHERE datname LIKE 'sokmo%' ORDER BY 1" | paste -sd' '; }
runs() {
    local unit
    [[ $(readlink "$panel/current") == "releases/$1" ]] || die "current is not $1 ($2)"
    for unit in sokmo-{web,worker,maintenance,background}.service; do
        [[ $(cat "$ROOT/running/$unit" 2>/dev/null) == "$1" ]] || die "$unit does not run $1 ($2)"
        [[ -e $ROOT/enabled/$unit ]] || die "$unit does not start with the server ($2)"
    done
    [[ $(ls "$ROOT/etc/cron.d") == sokmo-panel ]] || die "the scheduler is off ($2)"
    grep -qx "version=${1%-*}" "$settings" || die "the updater does not know of $1 ($2)"
    if [[ $1 == "$old" ]]; then
        [[ ! -e $report ]] || die "the report from before the restore stays ($2)"
    else
        [[ $(cat "$report") == "$success" ]] || die "an undone restore changed the report ($2)"
    fi
    ! compgen -G "$ROOT/var/lib/sokmo-installer/*restor*" >/dev/null || die "a note is left ($2)"
    [[ ! -e $ROOT/mixed ]] || die "a service ran at the wrong time ($2): $(cat "$ROOT/mixed")"
    [[ ! -e $ROOT/running/sokmo-restore.service && ! -e $ROOT/run/systemd/system/sokmo-restore.service ]] || die "the check goes on ($2)"
}
settings_from=$(date -d 2026-01-01 +%s)
start_new() { touch -d "@$settings_from" "$settings"; for unit in sokmo-{web,worker,maintenance,background}.service; do echo $new | tee "$ROOT/running/$unit" >"$ROOT/enabled/$unit"; done; }
# The server starts again after a power cut: what is on starts, and then the updater's unit for the boot.
boot() {
    local unit
    rm -f "$ROOT/running"/* "$ROOT/run/systemd/system"/*
    for unit in "$ROOT/enabled"/*; do
        # shellcheck source=/dev/null
        [[ ! -e $unit ]] || (app_dir=$panel && source "$SELF" stubs && systemctl start "${unit##*/}")
    done
    bash "$work/ops/update.sh" finish >"$work/log" 2>&1
}
untouched() {
    [[ $(databases) == sokmo && $(sql sokmo 'SELECT count(*) FROM sites') == 3 ]] || die "$1 changed the databases: $(databases)"
    runs $new "$1"
    # A newer file says that an upgrade worked, and then the last clean backup can go.
    [[ $(stat -c %Y "$settings") == "$settings_from" ]] || die "$1 made the settings look new"
}
# refuses <text> <what for> [<argument>…]
refuses() {
    local text=$1 what=$2
    shift 2
    if restore "$@"; then die "$what was accepted"; fi
    grep -Fq -- "$text" "$work/log" || die "$what: no '$text'"
    untouched "$what"
}
start_new

restore || die "the list"
[[ $(head -n 1 "$work/log") == "$backup" ]] || die "the backup is not in the list"
refuses 'There is no backup' "a name that is not there" sokmo-20261222T081501Z-v0.1.0.dump
refuses 'does not have the name of a backup' "another name" 'x.dump'
refuses 'Give the name of a backup' "another folder" /tmp/$backup
refuses 'does not have the name of a backup' "a backup of an unfinished install" sokmo-20261222T081500Z-unfinished.dump
cp "$backups/$backup" "$backups/sokmo-20261222T081500Z-v0.0.9.dump"
refuses 'Sokmo v0.0.9 is not on this server any more.' "a version that is gone" sokmo-20261222T081500Z-v0.0.9.dump
mkdir "$ROOT/var/lib/sokmo-installer/previous"
refuses 'An upgrade was cut off here.' "an upgrade that was cut off" $backup
rmdir "$ROOT/var/lib/sokmo-installer/previous"
(
    flock 8
    refuses 'An install, an update or a restore runs now.' "a run beside another one" $backup
) 8>"$ROOT/var/lib/sokmo-installer/lock"
# As after somebody replaced the file as root.
chmod 000 "$panel/shared/.env"
[[ ! -r $panel/shared/.env ]] || die "run this test without root, which can read every file"
refuses "sudo chown -h sokmo-panel:sokmo-panel $panel/shared/.env && sudo -u sokmo-panel chmod 600 $panel/shared/.env" "settings that the panel cannot read" $backup
! grep -q Restoring "$work/log" || die "it began although the panel cannot read its settings"
mv "$panel/shared/.env" "$panel/shared/.env.away"
refuses "There is no $panel/shared/.env." "a panel without settings" $backup
mv "$panel/shared/.env.away" "$panel/shared/.env"
chmod 600 "$panel/shared/.env"
link=$panel/releases/$old/.env
rm "$link"
refuses "$link" "a release without its settings link" $backup
cp "$panel/shared/.env" "$panel/shared/other"
ln -s "$panel/shared/other" "$link"
refuses "$link" "a release linked to other settings" $backup
ln -sfn "$panel/current/.env" "$link"
refuses "$link" "a link that loops once current moves" $backup
ln -sfn "$panel/shared/.env" "$link"
echo 'APP_NAME="unfinished' >"$panel/shared/.env"
refuses "The panel cannot start with its settings" "an unclosed quote" $backup
[[ $(cat "$ROOT/settings-check") == "$panel/releases/$old" ]] || die "the chosen release did not check its settings once"
! grep -Eq 'unfinished|Restoring' "$work/log" || die "the check showed a value or began the restore"
grep -Fq 'nothing was changed' "$work/log" || die "no word about what changed"
echo 'APP_NAME=Sokmo' >"$panel/shared/.env"

# A new try must check its settings before it clears an earlier try. Only finish can still clear it.
note=$ROOT/var/lib/sokmo-installer/restoring
sql postgres 'CREATE DATABASE sokmo_restoring_earlier'
printf 'stage=filling\nincoming=sokmo_restoring_earlier\n' >"$note"
chmod 000 "$panel/shared/.env"
if restore $backup; then die "a new try began without readable settings"; fi
grep -Fq 'Nothing was changed' "$work/log" || die "no word about the settings"
[[ -f $note && $(databases) == 'sokmo sokmo_restoring_earlier' ]] || die "the earlier try was touched"
restore finish || die "finish needed the settings"
chmod 600 "$panel/shared/.env"
untouched "finish after a refusal"
[[ ! -e $ROOT/systemctl ]] || die "a refusal stopped something"
echo "ok: refuses what cannot work before anything stops"

# Cut off inside a row, the archive has its tables and not all of their rows, keys and indexes. The last bytes
# are no good place for that: PostgreSQL 16 of Ubuntu can end the file with a second table of contents.
half=sokmo-20261223T081500Z-v0.1.0.dump
pg_dump --format=custom --compress=0 sokmo --exclude-table=later >"$work/plain"
row=$(grep -abo docs "$work/plain" | tail -n 1)
head -c $((${row%%:*} + 2)) "$work/plain" >"$backups/$half"
refuses 'The backup could not be restored, for the reason above. The panel was not touched.' "half a backup" $half
[[ ! -e $ROOT/systemctl ]] || die "half a backup stopped the panel"
# The same with one that fails late, at a function that this server does not have.
sql postgres 'CREATE DATABASE other'
sql other "CREATE FUNCTION f(bigint) RETURNS bigint LANGUAGE sql IMMUTABLE AS 'SELECT 1::bigint';
    CREATE TABLE migrations (id bigint); INSERT INTO migrations VALUES (1); CREATE ROLE gone; CREATE TABLE z (id int); ALTER TABLE z OWNER TO gone"
pg_dump --format=custom other >"$backups/$half"
sql other 'DROP TABLE z; DROP ROLE gone'
refuses 'The backup could not be restored,' "a backup that fails late" $half
sql other 'DROP TABLE migrations'
pg_dump --format=custom other >"$backups/$half"
refuses 'is not a backup of the panel.' "a backup of something else" $half
sql postgres 'DROP DATABASE other'
[[ ! -e $ROOT/systemctl ]] || die "a bad backup stopped the panel"
echo "ok: a backup that is not whole never reaches the panel"

# From here on the panel stops, and has to come back.
for missing in two three; do
    sql sokmo "DELETE FROM migrations WHERE migration = '$missing'; DELETE FROM sites WHERE id > 1"
    pg_dump --format=custom sokmo >"$backups/$half"
    sql sokmo "INSERT INTO migrations VALUES ('$missing'); INSERT INTO sites VALUES (2, 'docs'), (3, 'blog')"
    refuses 'has not all that Sokmo v0.1.0 needs' "a backup without migration $missing" $half
done
: >"$ROOT/systemctl"
touch "$panel/releases/$old/broken"
refuses 'The panel did not start with the backup' "a version that does not start" $backup
# Off, a look, off, and back. No worker before the look.
[[ $(sed -E 's/(sokmo-web).service .*/\1 and workers/; s/\.service//' "$ROOT/systemctl" | paste -sd,) == \
    'disable sokmo-web and workers,stop sokmo-web and workers,start sokmo-restore,stop sokmo-restore,disable sokmo-web and workers,stop sokmo-web and workers,enable sokmo-web and workers,start sokmo-web and workers' ]] ||
    die "the order: $(cat "$ROOT/systemctl")"
echo "ok: when the version does not work with the backup, the panel is back as it was"

rm "$panel/releases/$old/broken"
touch "$panel/releases/$old/cannot-end"
refuses 'could not take over the backup, for the reason above' "work that does not end" $backup
rm "$panel/releases/$old/cannot-end"
# A version that does not say which commands it has is not one from before that command.
for how in cannot-list lists-nothing; do
    touch "$panel/releases/$old/$how"
    refuses 'did not say which commands it has' "a version that $how" $backup
    rm "$panel/releases/$old/$how"
done
touch "$panel/releases/$old/broken"
echo "ok: the panel does not go on with work that ended long ago, and goes back when it cannot end that"

# PostgreSQL ends just then, so nobody can say which database the panel has.
touch "$ROOT/then-down"
if restore $backup; then die "a broken version was accepted"; fi
grep -Fq 'The panel is off, because PostgreSQL does not answer (see: pg_lsclusters). When that works again, run: sudo bash /usr/local/lib/sokmo-update/current/restore.sh finish' "$work/log" ||
    die "it does not say that the panel is off"
! compgen -G "$ROOT/running/*" >/dev/null || die "something runs although nobody knows with which database"
! compgen -G "$ROOT/enabled/*" >/dev/null || die "the panel would start with the server"
if restore finish; then die "finished without PostgreSQL"; fi
rm "$ROOT/then-down" "$ROOT/down"
restore finish || die "could not finish"
untouched "PostgreSQL that was away"
restore finish || die "nothing to finish"
grep -q 'No restore was cut off' "$work/log" || die "it does not say that nothing is left"
rm "$panel/releases/$old/broken"
echo "ok: without PostgreSQL the panel stays off, and one command brings it back"

# back_to_new: the same start for what comes now.
back_to_new() {
    local kept
    kept=$(sql postgres "SELECT datname FROM pg_database WHERE datname LIKE 'sokmo_before_%'")
    sql postgres 'DROP DATABASE sokmo'
    sql postgres "ALTER DATABASE $kept RENAME TO sokmo"
    ln -sfn "releases/$new" "$panel/current"
    sed -i 's/^version=.*/version=v0.2.0/' "$settings"
    echo "$success" >"$report"
    start_new
}
# Stopped at any command, the panel runs one version with its own database. After KILL the server starts again,
# as after a power cut, or somebody runs `finish` while everything that was started still runs.
for signal in TERM KILL; do
    n=1 held=0
    while :; do
        rm -f "$ROOT/stopped"
        if STOP_AT=$n STOP_WITH=$signal restore $backup; then break; fi
        [[ -e $ROOT/stopped ]] || die "failed by itself, before command $n"
        if [[ $signal == KILL ]]; then
            # A command that the restore had started can live a moment longer, and has the lock until then.
            flock -w 10 "$ROOT/var/lib/sokmo-installer/lock" true || die "the lock stays after KILL at command $n"
            if ((n % 2)); then boot; else restore finish; fi || die "nothing finished after KILL at command $n"
        fi
        if [[ $(readlink "$panel/current") == "releases/$new" ]]; then
            ((held == 0)) || die "$signal at command $n undid what an earlier one had finished"
            untouched "$signal at command $n"
        else
            # The check was over, so the restore was finished.
            [[ $(databases) == 'sokmo sokmo_before_'* && $(sql sokmo 'SELECT count(*) FROM sites') == 1 ]] || die "$signal at command $n: $(databases)"
            runs $old "$signal at command $n"
            held=$((held + 1))
            back_to_new
        fi
        n=$((n + ${STEP:-9}))
    done
    back_to_new
    ((n > 60 && held > 0)) || die "$signal: ended after $n commands, $held held"
    echo "ok: $signal from command 1 to $n leaves the panel as it was, or with the backup"
done

# A lost connection or a second Ctrl+C sends more than one signal, and one can come just when a restore fails. The
# clean-up still runs to its end.
touch "$panel/releases/$old/broken"
: >"$work/log"
for LATE in HUP INT TERM; do
    export LATE
    n=1
    # While the new database is filled, and then with the panel off.
    until grep -q 'Going back' "$work/log"; do
        n=$((n + 20))
        rm -f "$ROOT/stopped" "$ROOT/late"
        if STOP_AT=$n STOP_WITH=TERM restore $backup; then die "TERM at command $n was ignored"; fi
        ! grep -q 'Restoring' "$work/log" || [[ -e $ROOT/late ]] || die "TERM at command $n: no second signal"
        untouched "TERM at command $n, and then $LATE"
    done
    refuses 'The panel did not start with the backup' "a version that does not start, and $LATE" $backup
    : >"$work/log"
done
unset LATE
rm "$panel/releases/$old/broken"
echo "ok: a signal that comes during the clean-up does not end it"

# Databases that somebody made by hand stay, whatever their name is.
sql postgres 'CREATE DATABASE sokmo_before_restore'
sql postgres 'CREATE DATABASE sokmo_restoring'
psql -XqAtd sokmo -c 'SELECT pg_sleep(60)' >/dev/null 2>&1 &
restore $backup || die "a good backup"
runs $old "a good backup"
[[ $(like) == "$was" ]] || die "the restored database has another encoding or locale: $(like), not $was"
[[ $(sql sokmo "SELECT string_agg(name, ' ') FROM sites") == shop ]] || die "not the sites of the backup"
kept=$(databases)
[[ $kept =~ ^sokmo\ (sokmo_before_[0-9]{8}t[0-9]{6}z)\ sokmo_before_restore\ sokmo_restoring$ ]] || die "the databases: $kept"
kept=${BASH_REMATCH[1]}
[[ $(sql "$kept" 'SELECT count(*) FROM sites') == 3 ]] || die "the database from before is not whole"
grep -Fq "dropdb $kept" "$work/log" || die "it does not say what to remove"
grep -Fq 'does not go on (backups: 1, deploys: 1).' "$work/log" || die "it does not say what was unfinished"
grep -Fq "Connections > GitHub" "$work/log" || die "it does not say where to check pushes"
# The servers still have the sites 2 and 3.
[[ $(sql sokmo "INSERT INTO sites (name) VALUES ('new') RETURNING id") == 4 ]] || die "a new site got the number of another one"
[[ $(sql sokmo "SELECT tableowner FROM pg_tables WHERE tablename = 'sites'") == sokmo ]] || die "the panel does not own its tables"
[[ $(sql postgres "SELECT pg_get_userbyid(datdba) FROM pg_database WHERE datname = 'sokmo'") == sokmo ]] || die "the panel does not own its database"
echo "ok: goes back to a backup, keeps the database from before, and gives no number twice"

# A version from before the command says that it goes on.
sql postgres 'DROP DATABASE sokmo_before_restore'
back_to_new
touch "$panel/releases/$old/from-before"
# There may never have been an update from the panel on this server.
rm "$report"
rmdir "${report%/*}"
restore $backup || die "a version from before the command"
runs $old "a version from before the command"
grep -Fq 'Sokmo v0.1.0 goes on with work that was unfinished in the backup' "$work/log" || die "it does not say that work goes on"
echo "ok: says when an old version goes on with its work"
