#!/bin/sh
# Invoked by the root site setup after the PostgreSQL ownership check.
set -eu
user=$1
owner=$2
home=/home/$user
state=/var/lib/sokmo
case "$user" in
    site_*) marker=$state/$user ;;
    *) marker=$state/account.$user ;;
esac
fail() { echo "$*" >&2; exit 3; }
record() {
    tmp=$(mktemp "$state/.account.XXXXXX")
    printf '%s:%s\n' "$owner" "$1" > "$tmp"
    mv -fT "$tmp" "$marker"
}

umask 077
exec 9>/run/sokmo-agent.lock
flock 9
if [ "$user" != "$3" ]; then
    if getent passwd "$3" >/dev/null; then fail "Database role $3 matches another Unix account"; fi
    if getent group "$3" >/dev/null; then fail "Database role $3 matches an existing Unix group"; fi
fi
[ ! -L "$state" ] || fail "Unsafe registry directory $state"
if [ ! -e "$state" ]; then mkdir "$state"; fi
if ! { [ -d "$state" ] && [ "$(stat -c '%u:%a' "$state")" = 0:700 ]; }; then fail "Unsafe registry directory $state"; fi
if ! { [ ! -L /home ] && [ "$(stat -c '%u:%a' /home)" = 0:755 ]; }; then fail "Unsafe directory /home"; fi
[ ! -L "$home" ] || fail "Unsafe home $home"
[ ! -L "$marker" ] || fail "Unmanaged user $user"
mark=
if [ -e "$marker" ]; then
    if ! { [ -f "$marker" ] && [ "$(stat -c '%u:%a:%h' "$marker")" = 0:600:1 ]; }; then fail "Unmanaged user $user"; fi
    mark=$(cat "$marker")
fi
if ! getent passwd "$user" >/dev/null; then
    [ ! -e "$home" ] || fail "Unmanaged home $home"
    [ -z "$mark" ] || [ "$mark" = "$owner:pending" ] ||
        fail "Missing registered account or unmanaged home $home"
    if getent group "$user" >/dev/null; then fail "Unix group $user already exists"; fi
    record pending
    mark=$owner:pending
    useradd -M -U -d "$home" -s /usr/sbin/nologin -p '*' -c "sokmo-$owner" "$user"
fi
entry=$(getent passwd "$user")
IFS=: read -r name _ uid gid comment dir shell <<EOF
$entry
EOF
# bash only while developer keys are granted.
if ! { [ "$name" = "$user" ] && [ "$dir" = "$home" ]; }; then fail "Unsafe account $user"; fi
case "$shell" in /usr/sbin/nologin|/bin/bash) ;; *) fail "Unsafe account $user" ;; esac
if ! { [ "$uid" -gt 0 ] && [ "$gid" -gt 0 ]; }; then fail "UID mismatch for $user"; fi
[ "$mark" = "$owner:$uid" ] || { [ "$mark" = "$owner:pending" ] && [ "$comment" = "sokmo-$owner" ]; } ||
    fail "Unmanaged user $user"
group=$(getent group "$gid")
case "$group" in
    "$user":*:"$gid":|"$user":*:"$gid":"$user") ;;
    *) fail "Expected a private group for $user" ;;
esac
accounts=$(getent passwd)
printf '%s\n' "$accounts" | awk -F: -v u="$user" -v id="$uid" -v g="$gid" '
    $1 != u && ($3 == id || $4 == g) { exit 1 }
' || fail "Shared UID or group for $user"
case "$(id -nG "$user")" in
    "$user"|"$user sokmo-sites"|"sokmo-sites $user") ;;
    *) fail "Unexpected group memberships for $user" ;;
esac
if [ "$mark" = "$owner:pending" ]; then
    if [ ! -e "$home" ]; then mkdir -m 750 "$home"; fi
    if [ "$(stat -c '%u:%g:%a' "$home")" = 0:0:750 ]; then chown "$uid:$gid" "$home"; fi
fi
if ! { [ -d "$home" ] && [ "$(stat -c '%u:%g:%a' "$home")" = "$uid:$gid:750" ]; }; then fail "Unsafe home $home"; fi
record "$uid"
