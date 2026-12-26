#!/usr/bin/env bash
# The keys of package sources that the agent brings. A server learns a new key only from a newer agent, so
# a key that ends or changes has to be in a release long before: 180 days, or the number given here.
# ops/README.md says how to renew one.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
days=${1:-180}
problems=0
problem() { echo "::error::$1"; problems=1; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# Fingerprint and end of each primary key. Whoever has subkeys for signing signs with the last of them.
keys() { # <file>
    gpg --batch --quiet --trust-model direct --homedir "$work" --no-keyring --show-keys --with-colons "$1" | awk -F: '
        function put() { if (id != "") print id, (signs == "" || (end != "never" && end + 0 < signs + 0) ? end : signs) }
        function later(a, b) { return a == "" || (a != "never" && (b == "never" || b + 0 > a + 0)) ? b : a }
        $1 == "pub" { put(); id = signs = ""; end = $7 == "" ? "never" : $7 }
        $1 == "fpr" && id == "" { id = $10 }
        $1 == "sub" && $12 ~ /s/ && $2 != "r" { signs = later(signs, $7 == "" ? "never" : $7) }
        END { put() }'
}

check() { # <file> [where its maker has it]
    local file=$1 url=${2:-} ours end left theirs
    ours=$(keys "$file")
    [[ -n $ours ]] || { problem "$file has no key."; return; }
    # While a maker changes its key, the file has both, and the last one counts.
    end=$(awk '{ print ($2 == "never" ? 1000000000000 : $2) }' <<<"$ours" | sort -n | tail -n 1)
    if ((end >= 1000000000000)); then
        echo "$file: no end"
    else
        left=$(((end - $(date +%s)) / 86400))
        echo "$file: $left more days"
        ((left >= days)) || problem "$file ends in $left days. $next"
    fi
    [[ -n $url ]] || return 0
    if ! curl -fsSL --retry 3 --max-time 30 -o "$work/theirs" "$url" || ! theirs=$(keys "$work/theirs"); then
        problem "Cannot read $url, so nobody knows whether $file is still the current key."
    elif ! grep -qxFf <(echo "$ours") <<<"$theirs"; then
        # It can publish more keys than the one that signs this source, as Nginx does.
        problem "$url no longer has the key of $file, or its end is another one. Find out whether its maker announced that, then bring it."
    fi
}

next="Bring the next one in an agent release."
agent=crates/sokmo-agent/src
check "$agent/php/deb.sury.org.asc" https://packages.sury.org/php/apt.gpg
check "$agent/database/mysql.asc" https://repo.mysql.com/RPM-GPG-KEY-mysql-2025
check "$agent/database/mariadb.asc" https://mariadb.org/mariadb_release_signing_key.pgp
check "$agent/updates/keys/nginx.asc" https://nginx.org/keys/nginx_signing.key
check "$agent/updates/keys/caddy.asc" https://dl.cloudsmith.io/public/caddy/stable/gpg.key
check "$agent/updates/keys/postgresql.asc" https://www.postgresql.org/media/keys/ACCC4CF8.asc
# Our own, so there is no other place to compare them with.
check ops/provision/sokmo-archive-keyring.asc
next="Bring the next one in a panel release, as SECURITY.md says."
check ops/sokmo-release-key.asc
[[ $problems -eq 0 ]] || exit 1
