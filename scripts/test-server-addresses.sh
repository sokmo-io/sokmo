#!/usr/bin/env bash
# Proves on a real server what the unit tests cannot about its two addresses: that a site answers over
# IPv4 alone and over IPv6 alone, each with a certificate that browsers trust, and that the domain has
# the records Sokmo asks for. It only reads. Run it from a machine that has IPv6 itself, not from the
# server, and give a site that is deployed and whose health page is /up.
#
#   test-server-addresses.sh <domain> <ipv4> <ipv6>
#
# For the certificate over IPv6 alone, add a new domain to the site with only the AAAA record, wait until
# Sokmo calls it live, and run this with "-" as <ipv4>.
set -Eeuo pipefail

[[ $# == 3 ]] || { echo "Usage: $0 <domain> <ipv4|-> <ipv6|->" >&2; exit 1; }
domain=$1 ipv4=$2 ipv6=$3
failures=0

expect() { # <what> <wanted> <found>
    if [[ $3 == "$2" ]]; then
        echo "[ok]   $1"
    else
        echo "[fail] $1 (wanted: ${2:-none}, found: ${3:-none})"
        failures=$((failures + 1))
    fi
}

# --resolve goes to this address whatever the DNS says, and curl refuses a certificate it cannot trust.
status() { # <4 or 6> <address> <port> <url>
    local host=$2
    [[ $1 == 4 ]] || host="[$2]"
    curl "-$1" -sS -o /dev/null -w '%{http_code}' --max-time 15 --resolve "$domain:$3:$host" "$4" || true
}

one_family() { # <4 or 6> <address> <record type>
    local family=$1 address=$2 type=$3 found
    found=$(dig +short "$domain" "$type" | grep -v '\.$' || true)
    if [[ $address == - ]]; then
        expect "no $type record" "" "$found"
        return
    fi
    expect "$type record" "$address" "$found"
    expect "https://$domain/up over IPv$family" 200 "$(status "$family" "$address" 443 "https://$domain/up")"
    expect "http://$domain leads to HTTPS over IPv$family" 308 "$(status "$family" "$address" 80 "http://$domain/")"
}

one_family 4 "$ipv4" A
one_family 6 "$ipv6" AAAA
echo "$failures failed"
[[ $failures == 0 ]]
