#!/usr/bin/env bash
# Runs the tests that need a real MySQL or MariaDB with each version that Sokmo offers: a backup is made
# and read back by the code of the agent, also one of another version. Nothing of them is installed: the
# programs are unpacked in a folder of their own. But the server uses the usual socket, and it runs as root,
# so run this only on a throwaway Ubuntu server or in CI, as a user who may use sudo.
#
#   scripts/test-mysql-versions.sh --throwaway [version...]
#
# 8.4 and 9.7 are MySQL, 11.8 and 12.3 are MariaDB. MySQL needs a processor of the kind amd64.
#
# Where the sources of the packages cannot be reached, SOKMO_TEST_MYSQL_UNPACKED names a folder that has the
# unpacked packages of each version, such as <folder>/9.7/usr/sbin/mysqld. Then nothing is installed.
set -euo pipefail
cd "$(dirname "$0")/.."

[ "${1:-}" = --throwaway ] || {
    echo "This starts database servers on this machine. Say --throwaway first." >&2
    exit 1
}
shift
mysql=() mariadb=()
[ $# -gt 0 ] || set -- 8.4 9.7 11.8 12.3
for version in "$@"; do
    case $version in
    8.4 | 9.7) mysql+=("$version") ;;
    11.8 | 12.3) mariadb+=("$version") ;;
    *)
        echo "Sokmo does not offer $version." >&2
        exit 1
        ;;
    esac
done

folder=/run/mysqld
socket=$folder/mysqld.sock
if sudo test -e "$socket" || pgrep -x 'mysqld|mariadbd' >/dev/null; then
    echo "A MySQL or MariaDB runs on this machine already." >&2
    exit 1
fi
# shellcheck source=/dev/null
suite=$(. /etc/os-release && echo "$VERSION_CODENAME")
work=$(mktemp -d)
data=$work/data
pid=
stop() {
    [ -n "$pid" ] || return 0
    touch "$work/stopped"
    sudo "$admin" --no-defaults --protocol=socket "--socket=$socket" shutdown || sudo pkill -x 'mysqld|mariadbd' || true
    wait "$pid" || true
    pid=
}
sources=/etc/apt/sources.list.d/sokmo-test
keys=/usr/share/keyrings/sokmo-test
trap 'stop; sudo rm -f "$sources"-{mysql,mariadb}.sources "$keys"-{mysql,mariadb}.asc; sudo rm -rf "$work"' EXIT

add_source() { # <program> <address> <suite> <components>
    sudo install -m 0644 "crates/sokmo-agent/src/database/$1.asc" "$keys-$1.asc"
    printf 'Types: deb\nURIs: %s\nSuites: %s\nComponents: %s\nSigned-By: %s\n\n' "$2" "$3" "$4" "$keys-$1.asc" |
        sudo tee -a "$sources-$1.sources" >/dev/null
}
unpack() { # <version> <what its line of the source says> <package…>
    local version=$1 of=$2 name full package
    shift 2
    mkdir -p "$work/$version" "$work/packages-$version"
    for name in "$@"; do
        full=$(apt-cache madison "$name" | awk -v of="$of" 'index($0, of) { print $3; exit }')
        [ -n "$full" ] || {
            echo "There is no $name of $version." >&2
            exit 1
        }
        (cd "$work/packages-$version" && apt-get download -q "$name=$full" >/dev/null)
    done
    for package in "$work/packages-$version"/*.deb; do
        dpkg-deb -x "$package" "$work/$version"
    done
}

# Starts the server again when a test stopped it, as systemd does.
serve() { # <command…>
    rm -f "$work/stopped"
    while [ ! -e "$work/stopped" ]; do
        sudo "$@" 2>>"$work/log" || true
        sleep 0.2
    done
}

get_packages() {
    local version
    for version in ${mysql[@]+"${mysql[@]}"}; do
        add_source mysql https://repo.mysql.com/apt/ubuntu/ "$suite" "mysql-$version-lts"
    done
    for version in ${mariadb[@]+"${mariadb[@]}"}; do
        add_source mariadb "https://deb.mariadb.org/$version/ubuntu/" "$suite" main
    done
    sudo apt-get update -q >/dev/null
    # What the programs need of Ubuntu.
    sudo apt-get install -y -q libaio1t64 libmecab2 libnuma1 liburing2 >/dev/null
    for version in ${mysql[@]+"${mysql[@]}"}; do
        unpack "$version" "/mysql-$version-lts" mysql-community-{client,client-core,client-plugins,server-core}
    done
    for version in ${mariadb[@]+"${mariadb[@]}"}; do
        unpack "$version" "deb.mariadb.org/$version/" libmariadb3 mariadb-{client,client-core,server,server-core}
    done
}
if [ -n "${SOKMO_TEST_MYSQL_UNPACKED:-}" ]; then
    for version in "$@"; do
        ln -s "$(realpath "$SOKMO_TEST_MYSQL_UNPACKED")/$version" "$work/$version"
    done
else
    get_packages
fi

# Built once, and run as root: the accounts of a job let in only root of the server.
export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER="sudo -E" CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER="sudo -E"
cargo test --locked -p sokmo-agent --bins --no-run

start_mysql() { # <version>
    local root=$work/$1
    programs=$root/usr/bin client=$programs/mysql admin=$programs/mysqladmin
    # Without the binary log, as Sokmo sets it: with it, only an administrator may make a function.
    local options=(--no-defaults --user=root "--datadir=$data" "--plugin-dir=$root/usr/lib/mysql/plugin"
        "--lc-messages-dir=$root/usr/share/mysql-$1" "--character-sets-dir=$root/usr/share/mysql-$1/charsets"
        --skip-networking --disable-log-bin --mysqlx=OFF --secure-file-priv=NULL "--socket=$socket" "--pid-file=$folder/mysqld.pid")
    # As the agent sets it up: root of the database is root of the server.
    printf '%s\n' "INSTALL PLUGIN auth_socket SONAME 'auth_socket.so';" \
        "ALTER USER 'root'@'localhost' IDENTIFIED WITH auth_socket;" >"$work/first.sql"
    sudo "$root/usr/sbin/mysqld" "${options[@]}" --initialize-insecure 2>"$work/log"
    serve "$root/usr/sbin/mysqld" "${options[@]}" "--init-file=$work/first.sql" &
    pid=$!
}
start_mariadb() { # <version>
    local root=$work/$1
    programs=$root/usr/bin client=$programs/mariadb admin=$programs/mariadb-admin
    # Its package makes the first data this way too.
    sudo "$programs/mariadb-install-db" --no-defaults --user=root "--basedir=$root/usr" "--datadir=$data" \
        --auth-root-authentication-method=socket --auth-root-socket-user=root --skip-test-db 2>&1 | tee "$work/log" >/dev/null
    serve "$root/usr/sbin/mariadbd" --no-defaults --user=root "--basedir=$root/usr" "--datadir=$data" \
        "--plugin-dir=$root/usr/lib/mysql/plugin" "--lc-messages-dir=$root/usr/share/mysql" \
        --skip-networking --skip-log-bin "--socket=$socket" "--pid-file=$folder/mysqld.pid" &
    pid=$!
}
start() { # <program> <version>
    sudo rm -rf "$data"
    sudo mkdir -p "$folder"
    "start_$1" "$2"
    for _ in $(seq 60); do
        if sudo "$client" --no-defaults --protocol=socket "--socket=$socket" -NBe 'SELECT VERSION()' 2>/dev/null; then
            return 0
        fi
        sleep 1
    done
    cat "$work/log" >&2
    return 1
}

failed=()
# Each version has the backups of the ones before it. At the end the first one gets those of all others.
test_with() { # <program> <version…>
    local version program=$1 skip
    shift
    [ $# -gt 0 ] || return 0
    # A backup of one program is not for the other.
    export SOKMO_TEST_DUMPS=$work/dumps-$program
    mkdir "$SOKMO_TEST_DUMPS"
    for version in "$@" again; do
        skip=()
        # The second time is only about the backups of the others.
        if [ "$version" = again ]; then
            version=$1 skip=(--skip real::beside)
        fi
        echo "== $program $version"
        start "$program" "$version"
        SOKMO_TEST_MYSQL_BIN=$programs SOKMO_TEST_MYSQL_DATA=$data \
            cargo test --locked -p sokmo-agent --bins -- jobs::mysql::real remote_db::tests::reuse::every_mysql \
            --ignored --nocapture --test-threads=1 ${skip[@]+"${skip[@]}"} ||
            failed+=("$program $version")
        stop
    done
}
test_with mysql ${mysql[@]+"${mysql[@]}"}
test_with mariadb ${mariadb[@]+"${mariadb[@]}"}

if [ ${#failed[@]} -gt 0 ]; then
    printf 'Failed with %s\n' "${failed[@]}" >&2
    exit 1
fi
echo "Every check passed with ${mysql[*]:-} ${mariadb[*]:-}."
