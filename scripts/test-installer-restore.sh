#!/usr/bin/env bash
# Continues the update to v1.1.0 in test-installer-recovery.sh. test-restore.sh covers PostgreSQL
# and the services. Here only the installed scripts and the files they share matter.
# shellcheck disable=SC2317,SC2329 # The installed restore.sh calls these stubs.
if [[ ${1:-} == stubs ]]; then
    id_of() { if [[ $1 == sokmo ]]; then echo 1; fi; }
    psql_admin() { :; }
    pg_restore() { grep -q '^dump of base64'; }
    in_database() { echo t; }
    carry_numbers() { :; }
    close_panel() { :; }
    start_check() { :; }
    stop_check() { :; }
    open_panel() { :; }
    wait_until_up() { :; }
    # Only the updater records each report as it reaches disk.
    unset -f sync
    return 0
fi

installed=${ROOT:?}/usr/local/lib/sokmo-update/current
bash "$installed/restore.sh" "$ROOT"/var/backups/sokmo/*-v1.0.0.dump >"$ROOT/log" 2>&1 || die "restore after an update"
grep -qx 'version=v1.0.0' "$ROOT/var/lib/sokmo-installer/settings" || die "the installer forgot the restored version"
cmp "$ROOT/build/new/ops/update.sh" "$installed/update.sh" || die "the trusted updater changed"
answers new 'v1.0.0\n' 'refused version'
[[ ! -e $ROOT/var/lib/sokmo-update/status.json ]] || die "the restored panel still has the report of the newer release"
answers new 'v1.1.0\n' accepted
wait_for_end
status_is succeeded health v1.1.0 "an update after a restore"
echo "ok: after a restore the panel can install the same update again"
