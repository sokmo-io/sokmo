#!/usr/bin/env bash
# Takes the panel back to a backup that an upgrade made, with the version in the name of that backup.
# install.sh puts this file beside a copy of itself in /usr/local/lib/sokmo-update:
#
#   sudo bash /usr/local/lib/sokmo-update/current/restore.sh            lists the backups
#   sudo bash /usr/local/lib/sokmo-update/current/restore.sh <backup>   goes back to one
#   sudo bash /usr/local/lib/sokmo-update/current/restore.sh finish     ends a restore that was cut off; the
#                                                                       server does this itself when it starts
#
# The backup is restored into a new database while the panel goes on. Only a whole one takes the place of
# the panel's database, which stays under another name. When something fails, the panel runs as before.
#
# Exit codes: 0 ok · 1 unexpected failure · 2 bad input · 3 a check failed · 128+n stopped by signal n
set -Eeuo pipefail
# The real path, so that both files are from one release.
# shellcheck source=/dev/null
source "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/install.sh"
# install.sh sets these.
: "${user:?}" "${app_dir:?}" "${db:?}" "${binary:?}" "${state_dir:?}" "${backup_dir:?}" "${restore_note:?}" "${settings:?}" "${port:?}"
: "${update_dir:?}" "${problem=}"

cron_file=/etc/cron.d/sokmo-panel
# cron skips files whose names contain a dot.
cron_aside=$cron_file.restoring
# The panel's web server on a port that nobody else reaches, for the look at a restored database. Gone after a
# restart of the server.
check_unit=/run/systemd/system/sokmo-restore.service
again="sudo bash /usr/local/lib/sokmo-update/current/restore.sh finish"

# What a restore does, on disk before it is done. A run that was cut off is finished or undone from this:
#   filling    the panel runs, and only `incoming` has to go
#   switching  the panel is off, and `panel_id`, `from` and `version` have to come back. Nobody has used the
#              restored database yet
#   opening    the backup stays, so the update report from before it must go
#   reopening  the panel only has to start. The update report is that of its own database, or of a newer update
stage='' incoming='' kept='' panel_id='' from='' release='' version=''

save_note() {
    local name
    stage=$1
    for name in stage incoming kept panel_id from release version; do printf '%s=%s\n' "$name" "${!name}"; done >"$restore_note.new" &&
        sync "$restore_note.new" && mv -fT "$restore_note.new" "$restore_note" && sync "$state_dir"
}

read_note() {
    local name
    for name in stage incoming kept panel_id from release version; do printf -v "$name" %s "$(saved "$name" "$restore_note")"; done
    [[ $incoming == "${db}_restoring_"* ]] || fail 3 "$restore_note is damaged. Nothing was changed."
}

forget_note() {
    rm "$restore_note"
    sync "$state_dir"
    stage=
}

in_database() { psql_admin -At --dbname="$1" "${@:2}"; }
# A database keeps this number under another name.
id_of() { psql_admin -At -v name="$1" <<<"SELECT oid FROM pg_database WHERE datname = :'name';"; }

list_backups() {
    local file found=
    for file in "$backup_dir/$db"-*.dump; do
        [[ -f $file ]] || continue
        found=1
        printf '%s\n' "${file##*/}"
    done
    [[ -n $found ]] || fail 2 "There is no backup in $backup_dir."
    info "The name has the time in UTC and the version that ran. Run this again with one of these names."
}

# The newest build of version $1 that is still here.
release_of() {
    local name
    while IFS= read -r name; do
        [[ $name == "$1"-* && ${name#"$1"-} =~ ^[0-9a-f]{12}$ ]] || continue
        printf '%s' "$name"
        return
    done < <(find "$app_dir/releases" -mindepth 1 -maxdepth 1 -type d -printf '%T@ %f\n' | sort -rn | cut -d' ' -f2-)
}

# units <verb> <name>…: only the ones that this server has.
units() {
    local unit units=()
    for unit in "${@:2}"; do [[ ! -f /etc/systemd/system/$unit.service ]] || units+=("$unit.service"); done
    systemctl --quiet "$1" "${units[@]}"
}

# The unit of the panel, with everything that it may and may not do, on the first free port from 18000.
start_check() {
    local web_unit=sokmo-restore from_port=$port port
    for port in {18000..18020}; do [[ -n $(ss -Hltn "sport = :$port") ]] || break; done
    sed -e "s/ SERVER_PORT=$from_port / SERVER_PORT=$port /" -e "s/^SyslogIdentifier=.*/SyslogIdentifier=$web_unit/" \
        /etc/systemd/system/sokmo-web.service >"$check_unit"
    grep -q " SERVER_PORT=$port " "$check_unit" || fail 3 "sokmo-web.service is not the one of the installer."
    systemctl daemon-reload
    systemctl start "$web_unit.service"
    wait_until_up "$1"
}

stop_check() {
    [[ -f $check_unit ]] || return 0
    systemctl stop sokmo-restore.service && rm "$check_unit" && systemctl daemon-reload
}

# Off, also after a restart of the server, until open_panel. Every step has to work before anything changes.
close_panel() {
    local _
    stop_check && units disable sokmo-{web,worker,maintenance,background} &&
        { [[ ! -f $cron_file ]] || mv -fT "$cron_file" "$cron_aside"; } &&
        sync -f /etc/systemd/system && sync -f "${cron_file%/*}" &&
        units stop sokmo-{web,worker,maintenance,background} || return 1
    # cron has started the scheduler of this minute already.
    for _ in $(seq 1 60); do
        pgrep -u "$user" -f 'schedule:run' >/dev/null || return 0
        sleep 1
    done
    return 1
}

open_panel() {
    { [[ ! -f $cron_aside ]] || mv -fT "$cron_aside" "$cron_file"; } &&
        units enable sokmo-{web,worker,maintenance,background} &&
        sync -f /etc/systemd/system && sync -f "${cron_file%/*}" &&
        units start sokmo-{web,worker,maintenance,background}
}

# Somebody who replaced the file as root leaves one that only root can read. The commands are those of write_env.
settings_are_readable() {
    local env_file=$app_dir/shared/.env link=$app_dir/releases/$1/.env
    [[ -f $env_file ]] || fail 3 "There is no $env_file. Nothing was changed. Put the panel's settings back there, then run this again."
    as_sokmo test -r "$env_file" ||
        fail 3 "The panel cannot read its settings in $env_file. Nothing was changed. Run this command, then try again: sudo chown -h $user:$user $env_file && sudo -u $user chmod 600 $env_file"
    # The installer's direct link still works after current moves to this release.
    if [[ ! -L $link || $(readlink "$link") != "$env_file" ]] || ! as_sokmo test -r "$link"; then
        fail 3 "The panel cannot read $env_file through $link. Nothing was changed. Run the installer again for this version, then try again."
    fi
    # Listing routes loads .env without opening the database. A parse error can include a value.
    (cd "$app_dir/releases/$1" && as_sokmo timeout --foreground 10 "./$binary" route:list) >/dev/null 2>&1 ||
        fail 3 "The panel cannot start with its settings and nothing was changed."
}

# exchange <the panel's database becomes> <this one becomes the panel's>. Both or none.
exchange() {
    psql_admin -v panel="$db" -v away="$1" -v here="$2" <<'SQL' >/dev/null
SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname IN (:'panel', :'here') AND pid <> pg_backend_pid();
BEGIN;
ALTER DATABASE :"panel" RENAME TO :"away";
ALTER DATABASE :"here" RENAME TO :"panel";
COMMIT;
SQL
}

# Only the one in the note.
drop_incoming() { psql_admin -v name="$incoming" <<<'DROP DATABASE IF EXISTS :"name" WITH (FORCE);' >/dev/null 2>&1; }

# The servers keep what was made after the backup, under its number. A new site must not get such a number.
carry_numbers() {
    in_database "$db" <<'SQL' | in_database "$incoming" >/dev/null
SELECT format('SELECT setval(to_regclass(%1$L), greatest(%2$s, (SELECT last_value FROM pg_sequences WHERE schemaname = %3$L AND sequencename = %4$L))) WHERE to_regclass(%1$L) IS NOT NULL;',
    format('%I.%I', schemaname, sequencename), last_value, schemaname, sequencename)
FROM pg_sequences WHERE last_value IS NOT NULL;
SQL
}

saved_version() { if [[ -f $settings ]]; then saved version "$settings"; fi; }

# The updater installs only what is newer than the version in the settings.
save_version() {
    [[ -f $settings && -n $1 && $1 != "$(saved_version)" ]] || return 0
    (umask 077 && sed "s/^version=.*/version=$1/" "$settings" >"$settings.restore") && sync "$settings.restore" &&
        mv -fT "$settings.restore" "$settings" && sync "$state_dir"
}

# Points `current` at release $1 and looks whether it does.
use_release() {
    (switch_current "$1") && sync -f "$app_dir" && [[ $(current_release) == "$1" ]]
}

# The old database and release come back, or `problem` says why not. The panel stays off then.
undo() {
    local _ now=
    problem="PostgreSQL does not answer (see: pg_lsclusters)"
    for _ in $(seq 1 30); do
        now=$(id_of "$db" 2>/dev/null) && break
        sleep 1
    done
    [[ -n $now ]] || return 1
    problem="the database from before could not take its place again (its name is $kept)"
    if [[ $now != "$panel_id" ]]; then exchange "$incoming" "$kept" || return 1; fi
    [[ $(id_of "$db") == "$panel_id" ]] || return 1
    problem="$app_dir/current could not lead to $from again"
    use_release "$from" || return 1
    problem="the note of the restore could not be saved (see: df -h)"
    release=$from
    save_note reopening
}

# Ends what the note says. Nothing starts before the database and the release belong together.
settle() {
    read_note
    if [[ $stage == switching ]]; then
        warn "Going back to the panel as it was"
        # Before PostgreSQL has to answer: it can come back at any moment.
        if ! close_panel; then
            warn "A service of the panel does not stop. See: systemctl status 'sokmo-*'. When it has stopped, run: $again"
            return 1
        fi
        if ! undo; then
            warn "The panel is off, because $problem. When that works again, run: $again"
            return 1
        fi
    fi
    if [[ $stage == opening ]]; then
        if [[ -d $update_dir ]] && ! { rm -f "$update_dir/status.json" && sync "$update_dir"; }; then
            warn "Could not clear the old update report. Check $update_dir, then run: $again"
            return 1
        fi
        # Once the panel runs, a new update can write its own report. Going on after a stop must leave that one.
        save_note reopening || true
    fi
    if [[ $stage == reopening ]]; then
        if ! save_version "$version" || ! stop_check || ! open_panel; then
            warn "The panel did not start. Look for the reason with: systemctl status sokmo-web. Then run: $again"
            return 1
        fi
        if wait_until_up "$release"; then
            ok "The panel runs $release"
        else
            warn "The panel is on $release, but it is not healthy: $problem. See: journalctl -u sokmo-web -n 100"
        fi
    fi
    if ! drop_incoming; then
        warn "The database $incoming of this restore is still there. To remove it, run: $again"
        return 1
    fi
    forget_note
}

# After signal $1 - 128. An `exit` while go_back runs would end it, so a second signal must not come to one.
stopped() {
    trap '' HUP INT TERM PIPE
    [[ " ${FUNCNAME[*]} " == *' go_back '* ]] || exit "$1"
}

go_back() {
    local status=$?
    trap '' HUP INT TERM PIPE
    set +e
    [[ $status == 0 || ! -f $restore_note ]] || settle
    rm -f "$restore_note.new" "$settings.restore"
    exit "$status"
}

finish_previous() {
    rm -f "$restore_note.new" "$settings.restore"
    if [[ -f $restore_note ]]; then
        trap '' HUP INT TERM PIPE
        settle || exit 3
    elif [[ $1 == finish ]]; then
        info "No restore was cut off."
    fi
}

restore() {
    local file=${1##*/} wanted new_version status stamp commands unfinished=''
    [[ $1 == "$file" || $1 == "$backup_dir/$file" ]] || fail 2 "Give the name of a backup in $backup_dir."
    [[ $file =~ ^$db-[0-9]{8}T[0-9]{6}Z-(v[0-9]+\.[0-9]+\.[0-9]+([-+][0-9A-Za-z.-]+)?)\.dump$ ]] ||
        fail 2 "$file does not have the name of a backup with a version."
    new_version=${BASH_REMATCH[1]}
    [[ -f $backup_dir/$file ]] || fail 2 "There is no backup $file. Run this without a name to see the ones that are here."
    wanted=$(release_of "$new_version")
    [[ -n $wanted && -x $app_dir/releases/$wanted/$binary ]] ||
        fail 3 "Sokmo $new_version is not on this server any more. Keep a copy of $file in another folder, because an install can remove old backups. Then install with --version $new_version, put the copy back and run this again."
    settings_are_readable "$wanted"

    finish_previous "$1"
    trap 'stopped 129' HUP
    trap 'stopped 130' INT
    trap 'stopped 141' PIPE
    trap 'stopped 143' TERM
    trap go_back EXIT
    from=$(current_release)
    [[ -n $from ]] || fail 3 "$app_dir/current does not lead to a release. Run the installer first."
    database_exists || fail 3 "There is no $db database. Run the installer first."

    # A name for this try alone, on record before the database is there.
    stamp=$(date -u +%Y%m%dt%H%M%Sz)
    incoming=${db}_restoring_$stamp kept=${db}_before_$stamp
    [[ -z $(id_of "$incoming")$(id_of "$kept") ]] || fail 3 "There is a database with the name $incoming or $kept already. Run this again."
    panel_id=$(id_of "$db") release=$wanted version=$(saved_version)
    save_note filling
    info "Restoring $file into a new database. The panel goes on meanwhile."
    # It takes the place of the panel's database, so it has the same encoding and locale (LIKE_THIS_ONE in
    # crates/sokmo-agent/src/jobs/restore.rs).
    psql_admin -v name="$incoming" -v owner="$db" <<'SQL' >/dev/null
SELECT format('CREATE DATABASE %I OWNER %I', :'name', :'owner')
    || format(' TEMPLATE template0 ENCODING %L LC_COLLATE %L LC_CTYPE %L', pg_encoding_to_char(encoding), datcollate, datctype)
    || CASE datlocprovider
        WHEN 'i' THEN ' LOCALE_PROVIDER icu ICU_LOCALE ' || quote_literal(coalesce(to_jsonb(d)->>'datlocale', to_jsonb(d)->>'daticulocale'))
            || coalesce(' ICU_RULES ' || quote_literal(to_jsonb(d)->>'daticurules'), '')
        WHEN 'b' THEN ' LOCALE_PROVIDER builtin BUILTIN_LOCALE ' || quote_literal(to_jsonb(d)->>'datlocale')
        ELSE ' LOCALE_PROVIDER libc' END
FROM pg_database d WHERE datname = :'owner' \gexec
SQL
    # Root opens the file, so the postgres user needs no access to the folder.
    runuser -u postgres -- pg_restore --exit-on-error --dbname="$incoming" <"$backup_dir/$file" ||
        fail 3 "The backup could not be restored, for the reason above. The panel was not touched. If the disk is full, free some space. If the file is damaged, use another backup."
    [[ $(in_database "$incoming" -c "SELECT to_regclass('public.migrations') IS NOT NULL") == t ]] ||
        fail 3 "$file is not a backup of the panel. The panel was not touched."

    info "Stopping the panel. This waits until its jobs are done."
    save_note switching
    close_panel || fail 3 "The panel did not stop. See: systemctl status 'sokmo-*'"
    carry_numbers
    exchange "$kept" "$incoming"
    use_release "$wanted"
    # Its own answer says whether the version and the database belong together. No worker runs before it.
    status=$(cd "$app_dir/releases/$wanted" && as_sokmo "./$binary" migrate:status) ||
        fail 3 "Sokmo $new_version could not read the restored database."
    ! grep -Eq '[[:space:]]pending(, out of order)?[[:space:]]*$' <<<"$status" ||
        fail 3 "The backup has not all that Sokmo $new_version needs."
    # In the backup, work still waits or runs that ended long ago. No worker may find it. A version from
    # before this command goes on with it, but only its own whole list says that it is one.
    commands=$(cd "$app_dir/releases/$wanted" && as_sokmo "./$binary" list) || commands=
    grep -Eq '^[[:space:]]*migrate:status([[:space:]]|$)' <<<"$commands" ||
        fail 3 "Sokmo $new_version did not say which commands it has."
    if grep -Eq '^[[:space:]]*sokmo:after-restore([[:space:]]|$)' <<<"$commands"; then
        unfinished=$(cd "$app_dir/releases/$wanted" && as_sokmo "./$binary" sokmo:after-restore) ||
            fail 3 "Sokmo $new_version could not take over the backup, for the reason above. The panel goes on as before."
        [[ -z $unfinished ]] ||
            unfinished="Work that was unfinished in the backup does not go on (${unfinished//$'\n'/, }). Look at the server before you start it again."
    else
        unfinished="Sokmo $new_version goes on with work that was unfinished in the backup, such as a deploy or a backup. Look at the Diary for what it does."
    fi
    start_check "$wanted" || fail 3 "The panel did not start with the backup: $problem. See: journalctl -u sokmo-restore -n 100"
    # From here on the restore holds. A run that is cut off now is finished, not undone.
    [[ -z $version ]] || version=$new_version
    save_note opening
    settle
    ok "The panel runs $new_version with the backup $file"
    info "Sites and servers that were added after the backup still run, and the panel does not know them. Settings that changed since then are the old ones in the panel. Check them before you save or deploy."
    info "For each team that uses GitHub, check Connections > GitHub. Choose Send pushes here only if this panel replaces the old one. Leave it alone when testing a backup. When the page has no such button, update the panel first."
    [[ -z $unfinished ]] || info "$unfinished"
    info "The database from before is kept as $kept. When all is well, remove it: sudo -u postgres dropdb $kept"
}

main() {
    if (($# > 1)) || [[ ${1:-} == -* ]]; then fail 2 "Usage: restore.sh [<backup> | finish]"; fi
    [[ $EUID -eq 0 ]] || fail 2 "Run this as root (with sudo)."
    if (($# == 0)); then
        list_backups
        return
    fi
    # The panel's user and postgres cannot read root's home.
    cd /
    exec 9>"$state_dir/lock"
    flock -n 9 || fail 3 "An install, an update or a restore runs now. Wait for it to finish, then try again."
    [[ ! -d ${rollback_dir:?} ]] || fail 3 "An upgrade was cut off here. Run the installer once, then try again."
    if [[ $1 == finish ]]; then
        finish_previous "$1"
        return
    fi
    restore "$1"
}

main "$@"
