#!/usr/bin/env bash
# A certificate authority for the tests of a web server that gets its certificates with certbot, so a
# test needs no public domain and asks no public authority. It is Pebble from Ubuntu, on this server
# only, and this server trusts it until `stop`. The other test scripts call it. Needs root and the web
# server from ops/provision/07-nginx.sh.
#
#   test-authority.sh start <name…>   the names lead to this server, and new certificates come from Pebble
#   test-authority.sh stop            as before: Let's Encrypt, and nothing from Pebble left
set -Eeuo pipefail

work=/var/lib/sokmo-test-authority
config=/etc/letsencrypt/sokmo.ini
trusted=/usr/local/share/ca-certificates/sokmo-test
unit=sokmo-test-authority
address=localhost:14000

[[ $EUID == 0 ]] || { echo "Run as root." >&2; exit 1; }

start() {
    local n
    stop
    command -v pebble >/dev/null || DEBIAN_FRONTEND=noninteractive apt-get install -yq pebble >/dev/null
    install -d -m 700 "$work"
    cp -p "$config" "$work/before.ini"
    printf '%s\n' "$@" >"$work/names"
    openssl req -x509 -newkey rsa:2048 -nodes -days 7 -subj "/CN=Sokmo test $RANDOM" -addext subjectAltName=DNS:localhost \
        -keyout "$work/key.pem" -out "$work/certificate.pem" 2>/dev/null
    cat >"$work/config.json" <<EOF
{"pebble": {
  "listenAddress": "127.0.0.1:14000", "managementListenAddress": "127.0.0.1:15000",
  "certificate": "$work/certificate.pem", "privateKey": "$work/key.pem",
  "httpPort": 80, "tlsPort": 443, "ocspResponderURL": "", "externalAccountBindingRequired": false
}}
EOF
    echo "127.0.0.1 $* # $unit" >>/etc/hosts
    systemd-run --quiet --collect --unit "$unit" -E PEBBLE_VA_NOSLEEP=1 -E PEBBLE_WFE_NONCEREJECT=0 "$(command -v pebble)" -config "$work/config.json"
    for n in {1..40}; do
        if curl -fs --cacert "$work/certificate.pem" https://localhost:15000/roots/0 -o "$work/root.pem"; then break; fi
        ((n < 40)) || { echo "Pebble does not answer." >&2; exit 1; }
        sleep 0.25
    done
    install -m 644 "$work/certificate.pem" "$trusted-server.crt"
    install -m 644 "$work/root.pem" "$trusted-root.crt"
    update-ca-certificates >/dev/null 2>&1
    sed -i "s|^server = .*|server = https://$address/dir|" "$config"
}

stop() {
    local file name
    sed -i "/# $unit\$/d" /etc/hosts
    if [[ -e $work/before.ini ]]; then cp -p "$work/before.ini" "$config"; fi
    for file in $(grep -lsF "$address" /etc/letsencrypt/renewal/*.conf || true); do
        name=$(basename "$file" .conf)
        certbot delete --non-interactive --cert-name "$name" >/dev/null 2>&1
        rm -f "/etc/nginx/certificates/$name.pem" /var/lib/sokmo-certificates/{tried,gone,why,until}/"$name"
    done
    # The names that got no certificate have no such file, and their next order would wait.
    if [[ -e $work/names ]]; then
        while read -r name; do rm -f /var/lib/sokmo-certificates/{tried,gone,why,until}/"$name"; done <"$work/names"
    fi
    rm -rf "/etc/letsencrypt/accounts/${address/:/_}" "/etc/letsencrypt/accounts/$address"
    systemctl stop "$unit" 2>/dev/null || true
    rm -f "$trusted-server.crt" "$trusted-root.crt"
    update-ca-certificates --fresh >/dev/null 2>&1
    rm -rf "$work"
}

case ${1:-} in
start)
    shift
    start "$@"
    ;;
stop) stop ;;
*)
    sed -n '2,/^set/{/^#/s/^# \{0,1\}//p;}' "$0"
    exit 2
    ;;
esac
