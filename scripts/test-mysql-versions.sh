#!/usr/bin/env bash
# Runs the tests that need a real MySQL with each version that Sokmo offers: a backup is made and read
# back by the code of the agent, also one of another version. Nothing of MySQL is installed: the programs
# are unpacked in a folder of their own. But the server uses the usual socket, and it runs as root, so run
# this only on a throwaway Ubuntu server or in CI, as a user who may use sudo.
#
#   scripts/test-mysql-versions.sh --throwaway [version...]
set -euo pipefail
cd "$(dirname "$0")/.."

[ "${1:-}" = --throwaway ] || {
    echo "This starts MySQL servers on this machine. Say --throwaway first." >&2
    exit 1
}
shift
versions=("$@")
[ ${#versions[@]} -gt 0 ] || versions=(8.4 9.7)

folder=/run/mysqld
socket=$folder/mysqld.sock
if sudo test -e "$socket" || pgrep -x mysqld >/dev/null; then
    echo "A MySQL runs on this machine already." >&2
    exit 1
fi
# shellcheck source=/dev/null
suite=$(. /etc/os-release && echo "$VERSION_CODENAME")
work=$(mktemp -d)
data=$work/data
pid=
stop() {
    [ -n "$pid" ] || return 0
    sudo "$programs/mysqladmin" --no-defaults --protocol=socket shutdown || sudo pkill -x mysqld || true
    wait "$pid" || true
    pid=
}
source=/etc/apt/sources.list.d/sokmo-test-mysql.sources
key=/usr/share/keyrings/sokmo-test-mysql.asc
trap 'stop; sudo rm -f "$source" "$key"; sudo rm -rf "$work"' EXIT

sudo install -m 0644 crates/sokmo-agent/src/database/mysql.asc "$key"
printf 'Types: deb\nURIs: https://repo.mysql.com/apt/ubuntu/\nSuites: %s\nComponents:%s\nSigned-By: %s\n' \
    "$suite" "$(printf ' mysql-%s-lts' "${versions[@]}")" "$key" | sudo tee "$source" >/dev/null
sudo apt-get update -q >/dev/null
# What the programs need of Ubuntu.
sudo apt-get install -y -q libaio1t64 libmecab2 libnuma1 >/dev/null

for version in "${versions[@]}"; do
    mkdir -p "$work/$version" "$work/packages-$version"
    for package in client client-core client-plugins server-core; do
        name=mysql-community-$package
        full=$(apt-cache madison "$name" | awk -v of="/mysql-$version-lts" 'index($0, of) { print $3; exit }')
        [ -n "$full" ] || {
            echo "There is no $name for MySQL $version." >&2
            exit 1
        }
        (cd "$work/packages-$version" && apt-get download -q "$name=$full" >/dev/null)
    done
    for package in "$work/packages-$version"/*.deb; do
        dpkg-deb -x "$package" "$work/$version"
    done
done

# Built once, and run as root: the accounts of a job let in only root of the server.
export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER="sudo -E" CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER="sudo -E"
cargo test --locked -p sokmo-agent --bins --no-run

SOKMO_TEST_DUMPS=$work/dumps
export SOKMO_TEST_DUMPS
mkdir "$SOKMO_TEST_DUMPS"

start() {
    local root=$work/$1
    programs=$root/usr/bin
    # Without the binary log, as Sokmo sets it: with it, only an administrator may make a function.
    local options=(--no-defaults --user=root "--datadir=$data" "--plugin-dir=$root/usr/lib/mysql/plugin"
        "--lc-messages-dir=$root/usr/share/mysql-$1" "--character-sets-dir=$root/usr/share/mysql-$1/charsets"
        --skip-networking --disable-log-bin --mysqlx=OFF "--socket=$socket" "--pid-file=$folder/mysqld.pid")
    sudo rm -rf "$data"
    sudo mkdir -p "$folder"
    # As the agent sets it up: root of the database is root of the server.
    printf '%s\n' "INSTALL PLUGIN auth_socket SONAME 'auth_socket.so';" \
        "ALTER USER 'root'@'localhost' IDENTIFIED WITH auth_socket;" >"$work/first.sql"
    sudo "$root/usr/sbin/mysqld" "${options[@]}" --initialize-insecure 2>"$work/log"
    sudo "$root/usr/sbin/mysqld" "${options[@]}" "--init-file=$work/first.sql" 2>>"$work/log" &
    pid=$!
    for _ in $(seq 60); do
        if sudo "$programs/mysql" --no-defaults --protocol=socket -NBe 'SELECT VERSION()' 2>/dev/null; then
            return 0
        fi
        sleep 1
    done
    cat "$work/log" >&2
    return 1
}

failed=()
# Each version has the backups of the ones before it. At the end the first one gets those of all others.
for version in "${versions[@]}" "${versions[0]}"; do
    echo "== MySQL $version"
    start "$version"
    SOKMO_TEST_MYSQL_BIN=$programs \
        cargo test --locked -p sokmo-agent --bins jobs::mysql::real -- --ignored --nocapture --test-threads=1 ||
        failed+=("$version")
    stop
done

if [ ${#failed[@]} -gt 0 ]; then
    printf 'Failed with MySQL %s\n' "${failed[@]}" >&2
    exit 1
fi
echo "Every check passed with MySQL ${versions[*]}."
