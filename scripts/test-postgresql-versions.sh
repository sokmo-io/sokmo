#!/usr/bin/env bash
# Runs the tests that need a real PostgreSQL with each version that Sokmo offers: logins for people,
# backups that are restored, also those of another version, and a certificate setup that is cut off after
# each step. It installs all versions and makes and removes clusters on port 5432, so run
# it only on a throwaway Ubuntu server or in CI, as a user who may use sudo.
#
#   scripts/test-postgresql-versions.sh --throwaway [version...]
set -euo pipefail
cd "$(dirname "$0")/.."

# Some tools set CI on a normal computer, so that alone is no yes.
[ "${1:-}" = --throwaway ] || {
    echo "This removes every PostgreSQL of this machine with its data. Say --throwaway first." >&2
    exit 1
}
shift
versions=("$@")
[ ${#versions[@]} -gt 0 ] || versions=(15 16 17 18 19)

# The packages would each start a cluster of their own.
sudo apt-get install -y -q postgresql-common >/dev/null
sudo mkdir -p /etc/postgresql-common/createcluster.d
echo 'create_main_cluster = false' | sudo tee /etc/postgresql-common/createcluster.d/sokmo.conf >/dev/null
sudo /usr/share/postgresql-common/pgdg/apt.postgresql.org.sh -y >/dev/null
sudo apt-get install -y -q "${versions[@]/#/postgresql-}" >/dev/null
while read -r version name _; do
    sudo pg_dropcluster --stop "$version" "$name"
done < <(pg_lsclusters --no-header)

# Built once, before the first server is there.
cargo test --locked -p sokmo-engine --test database_logins --test database_encoding --no-run
cargo test --locked -p sokmo-agent --no-run
cargo test --locked --test backups --no-run

me=$(id -un)
failed=()
SOKMO_TEST_DUMPS=$(mktemp -d)
export SOKMO_TEST_DUMPS

start() {
    sudo pg_createcluster "$1" main --port 5432 --start >/dev/null
    sudo -u postgres psql -qX -d postgres -c "CREATE ROLE \"$me\" SUPERUSER LOGIN PASSWORD 'password'"
    psql -XAt -d postgres -c 'SELECT version()'
}

for version in "${versions[@]}"; do
    echo "== PostgreSQL $version"
    start "$version"
    DATABASE_URL="postgres://$me:password@127.0.0.1:5432/postgres" \
        cargo test --locked -p sokmo-engine --test database_logins || failed+=("$version logins")
    # On clusters of their own, in several encodings.
    SOKMO_TEST_PG_BIN=/usr/lib/postgresql/$version/bin \
        cargo test --locked -p sokmo-engine --test database_encoding -- --ignored || failed+=("$version encoding")
    SOKMO_TEST_PG_BIN=/usr/lib/postgresql/$version/bin \
        cargo test --locked -p sokmo-agent jobs::restore:: -- --ignored --nocapture || failed+=("$version restore")
    # On clusters of their own, with another certificate in their settings, as Ubuntu has one.
    SOKMO_TEST_PG_BIN=/usr/lib/postgresql/$version/bin \
        cargo test --locked -p sokmo-agent remote_db:: -- --ignored --skip mysql || failed+=("$version certificate")
    # The panel's own database, from a copy and the recovery file to one where every secret opens. The panel
    # itself needs version 16.
    if [ "$version" -ge 16 ]; then
        DATABASE_URL="postgres://$me:password@127.0.0.1:5432/postgres" SOKMO_TEST_PG_BIN=/usr/lib/postgresql/$version/bin \
            cargo test --locked --test backups panel_way_back:: -- --ignored || failed+=("$version way back")
    fi
    sudo pg_dropcluster --stop "$version" main
done

# Each version had the backups of the ones before it. Now the first one gets those of all others.
oldest=${versions[0]}
echo "== PostgreSQL $oldest with the backups of ${versions[*]}"
start "$oldest"
SOKMO_TEST_PG_BIN=/usr/lib/postgresql/$oldest/bin \
    cargo test --locked -p sokmo-agent jobs::restore::tests::a_backup_of_an_older_version -- --ignored --nocapture || failed+=("$oldest with other backups")
sudo pg_dropcluster --stop "$oldest" main

if [ ${#failed[@]} -gt 0 ]; then
    printf 'Failed with PostgreSQL %s\n' "${failed[@]}" >&2
    exit 1
fi
echo "Every check passed with PostgreSQL ${versions[*]}."
