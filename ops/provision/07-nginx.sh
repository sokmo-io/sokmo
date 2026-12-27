#!/usr/bin/env bash
# Sokmo provision step 7/8 on a server with Nginx.
# Installs Nginx and its njs module from nginx.org's stable repository (checking the
# signing key's fingerprint) and certbot from Ubuntu, and writes the main nginx.conf,
# which includes /etc/nginx/sites/*.conf, where Sokmo writes one file per site.
# sokmo-certificates gets a certificate for each name in them. Safe to rerun.
#
# Input:  SOKMO_ACME_EMAIL      optional; the contact address for Let's Encrypt
#         SOKMO_ACME_NO_EMAIL   optional; when set, a saved address goes away
#         SOKMO_ACME_DIRECTORY  optional; another certificate authority, such as one for tests.
#         SOKMO_TLS_ASK         optional; on the panel's server, the URL that lists the other names
#                               that may have a certificate: the domains of status pages.
#                               All three are kept when they are not given
# Run as root: ssh root@<ip> "SOKMO_ACME_EMAIL=<your address> bash -s" < 07-nginx.sh
# Exit codes: 0 ok · 1 unexpected failure · 2 bad input or server not supported
#             3 check failed (an nginx.conf that was replaced is restored)
set -Eeuo pipefail
umask 022

info() { printf '[info] %s\n' "$*"; }
ok() { printf '[ok] %s\n' "$*"; }
warn() { printf '[warn] %s\n' "$*"; }
fail() {
    local code=$1
    shift
    printf '[err] %s\n' "$*" >&2
    exit "$code"
}
on_error() { printf '[err] 07-nginx: line %s: "%s" exited with %s\n' "$1" "$2" "$3" >&2; }
trap 'on_error "$LINENO" "$BASH_COMMAND" "$?"' ERR

# BEGIN UBUNTU CHECK
check_ubuntu() {
    unset ID VERSION_ID VERSION_CODENAME PRETTY_NAME
    if [ -r /etc/os-release ]; then
        # shellcheck source=/dev/null
        . /etc/os-release
    fi
    os_name=${PRETTY_NAME:-${ID:-an unknown OS}${VERSION_ID:+ $VERSION_ID}}
    case "${ID:-}:${VERSION_ID:-}" in
        ubuntu:24.04|ubuntu:26.04) return 0 ;;
    esac
    printf '[err] Sokmo supports Ubuntu 24.04 and 26.04 LTS. This server runs %s.\n' "$os_name" >&2
    return 2
}
# END UBUNTU CHECK

config=/etc/nginx/nginx.conf
sites_dir=/etc/nginx/sites
certificates=/etc/nginx/certificates
marker='# Managed by Sokmo.'
key_url=https://nginx.org/keys/nginx_signing.key
# The file has three keys. This is the one that signs the repository.
key_fingerprint=8540A6F18833A80E9C1653A42FD21310B49F6B46
keyring=/usr/share/keyrings/nginx-archive-keyring.gpg
source_list=/etc/apt/sources.list.d/nginx.list
certbot_config=/etc/letsencrypt/sokmo.ini
state=/var/lib/sokmo-certificates
webroot=$state/www

[[ $EUID -eq 0 ]] || fail 2 "This step must run as root."
check_ubuntu || exit 2

email=${SOKMO_ACME_EMAIL:-}
directory=${SOKMO_ACME_DIRECTORY:-}
if [[ -f $certbot_config ]]; then
    [[ -n $email ]] || email=$(awk '$1 == "email" { print $3; exit }' "$certbot_config")
    [[ -n $directory ]] || directory=$(awk '$1 == "server" { print $3; exit }' "$certbot_config")
fi
# An address from an example is refused by Let's Encrypt, and then no site would
# get a certificate.
is_nobodys() {
    local host=${1##*@}
    host=${host,,}
    [[ .${host%.} =~ \.(example\.(com|net|org)|example|test|invalid|localhost)$ ]]
}
if [[ -n ${SOKMO_ACME_NO_EMAIL:-} ]]; then
    email=
elif is_nobodys "$email"; then
    info "Going on without $email: Let's Encrypt refuses an example address"
    email=
fi
directory=${directory:-https://acme-v02.api.letsencrypt.org/directory}
email_re='^[^[:space:]@=#"]+@[^[:space:]@=#"]+\.[^[:space:]@=#"]+$'
if [[ -n $email && ! $email =~ $email_re ]]; then
    fail 2 "SOKMO_ACME_EMAIL is not an email address: $email"
fi
[[ $directory =~ ^https://[A-Za-z0-9.:/_-]+$ ]] || fail 2 "SOKMO_ACME_DIRECTORY is not an HTTPS address: $directory"
# Only this machine may decide about certificates.
ask=${SOKMO_TLS_ASK:-}
ask_re='^http://127\.0\.0\.1:[0-9]{1,5}/[A-Za-z0-9/_-]*$'
if [[ -n $ask && ! $ask =~ $ask_re ]]; then
    fail 2 "SOKMO_TLS_ASK is not a URL on this machine: $ask"
fi

if other=$(ss -Htlnp '( sport = :80 or sport = :443 )' | grep -v '"nginx"') && [[ -n $other ]]; then
    fail 3 "Another program already listens on port 80 or 443: $(grep -oE '"[^"]+"' <<<"$other" | sort -u | xargs)"
fi

export DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=l UCF_FORCE_CONFFOLD=1
apt_get() {
    apt-get -q -o DPkg::Lock::Timeout=600 \
        -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold "$@"
}
# A run killed while dpkg unpacked leaves a package that `dpkg --configure` cannot finish and apt
# may refuse to repair. Unpacking it again clears that; apt then fixes what depends on it.
unpack_again() {
    local packages dir
    mapfile -t packages < <(dpkg-query -W -f='${db:Status-Eflag} ${binary:Package}\n' | sed -n 's/^reinstreq //p')
    ((${#packages[@]} > 0)) || return 0
    info "Reinstalling what was cut off: ${packages[*]}"
    apt_update
    dir=$(mktemp -d)
    (cd "$dir" && apt_get download "${packages[@]}")
    dpkg --force-confdef --force-confold --force-depends --unpack "$dir"/*.deb
    rm -rf "$dir"
}

# A run that was cut off (the engine stops a step after 20 minutes, or the SSH
# connection dropped) can leave packages half-configured; finish that first.
# dpkg does not wait for its lock by itself, so retry while another apt holds it.
recover_dpkg() {
    local i out
    for ((i = 0; i < 30; i++)); do
        # Not just "lock": Ubuntu has packages such as libblockdev3.
        if out=$(dpkg --force-confdef --force-confold --configure -a 2>&1) || [[ $out != *' lock was locked by '* ]]; then
            if [[ -n $out ]]; then printf '%s\n' "$out"; fi
            unpack_again
            apt_get -y -f install || fail 1 "apt could not repair the packages an earlier run left. See: dpkg --audit"
            return 0
        fi
        ((i > 0)) || info "Waiting for another package manager to release the dpkg lock"
        sleep 10
    done
    fail 1 "Another program kept Ubuntu's package manager busy for 5 minutes. Wait until it is done, then try again. See: ps aux | grep -E 'apt|dpkg|unattended'"
}
apt_update() {
    local attempt
    for attempt in 1 2 3; do
        if apt_get update; then return 0; fi
        warn "apt-get update failed (attempt $attempt of 3)."
        ((attempt == 3)) || sleep 15
    done
    fail 1 "apt-get update kept failing. Check the server's network and /etc/apt/sources.list.d/."
}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# apt trusts every key in a Signed-By file, so the file must hold exactly one
# primary key, and it must be the published one.
check_key() {
    local file=$1 expected=$2 name=$3 listing primaries fingerprint
    listing=$(GNUPGHOME=$work/gnupg gpg --batch --show-keys --with-colons "$file" 2>/dev/null) ||
        fail 3 "The $name repository key could not be read. Not trusting it."
    primaries=$(grep -c '^pub:' <<<"$listing" || true)
    fingerprint=$(awk -F: '$1 == "pub" { p = 1; next } p && $1 == "fpr" { print $10; exit }' <<<"$listing")
    [[ $primaries == 1 && $fingerprint == "$expected" ]] ||
        fail 3 "The $name repository key has $primaries primary key(s), fingerprint '$fingerprint'; expected one, $expected. Not trusting it."
}

write() { # <file> <mode>: the new contents come on standard input. True when the file changed.
    # Where the answer is asked for, `set -e` does not end this function.
    cat >"$work/new" || fail 1 "Could not write $work/new"
    if cmp -s "$work/new" "$1" && [[ $(stat -c %a "$1") == "$2" ]]; then return 1; fi
    { install -m "$2" "$work/new" "$1.sokmo-new" && mv -f "$1.sokmo-new" "$1"; } || fail 1 "Could not write $1"
    info "Wrote $1"
}

recover_dpkg
apt_get -y install ca-certificates curl gpg
if [[ ! -s $keyring ]]; then
    info "Adding the nginx.org apt repository"
    install -d -m 700 "$work/gnupg"
    curl -fsSL --retry 3 -o "$work/nginx.key" "$key_url"
    # apt trusts every key in the file, so only the pinned one goes in.
    GNUPGHOME=$work/gnupg gpg --batch --quiet --import "$work/nginx.key"
    GNUPGHOME=$work/gnupg gpg --batch --yes -o "$work/nginx.gpg" --export "$key_fingerprint"
    check_key "$work/nginx.gpg" "$key_fingerprint" Nginx
    install -m 644 "$work/nginx.gpg" "$keyring"
fi
# shellcheck disable=SC2154 # check_ubuntu read it from /etc/os-release
write "$source_list" 644 <<EOF || true
$marker The stable branch.
deb [signed-by=$keyring] https://nginx.org/packages/ubuntu $VERSION_CODENAME nginx
EOF
write /etc/apt/preferences.d/sokmo-nginx 644 <<'EOF' || true
Package: nginx nginx-module-njs
Pin: origin nginx.org
Pin-Priority: 900

Package: *
Pin: origin nginx.org
Pin-Priority: -1
EOF
# shellcheck disable=SC2016 # apt fills in the codename
write /etc/apt/apt.conf.d/52sokmo-nginx 644 <<'EOF' || true
// Sokmo: security updates of Nginx. The package changes to the new version without closing a connection.
Unattended-Upgrade::Origins-Pattern { "origin=nginx,codename=${distro_codename},suite=stable"; };
EOF
if ! dpkg-query -W -f='${db:Status-Status}\n' nginx nginx-module-njs certbot 2>/dev/null |
    awk '$1 == "installed" { n++ } END { exit n != 3 }'; then
    apt_update
    info "Installing Nginx and certbot"
    # Its own welcome page must not be online until Sokmo's configuration is there.
    systemctl mask --runtime --quiet nginx.service
    apt_get -y install nginx nginx-module-njs
    apt_get -y install --no-install-recommends certbot
else
    info "Nginx is installed"
fi
# Also after a run that was cut off in between.
systemctl unmask --runtime --quiet nginx.service
info "$(nginx -v 2>&1), $(certbot --version 2>&1)"

install -d -m 755 "$sites_dir" "$state" "$webroot"
# Only root writes here, and only Nginx reads: these files have the private keys.
install -d -m 750 -g nginx "$certificates"

previous=
changed=
restore_config() {
    if [[ -n $changed && -n $previous ]]; then mv -f "$previous" "$config"; fi
    rm -rf "$work"
}
trap restore_config EXIT
if ! grep -qF "$marker" "$config" && [[ ! -e $config.before-sokmo ]]; then
    cp -p "$config" "$config.before-sokmo"
    info "Saved the previous nginx.conf as $config.before-sokmo"
fi

write /etc/nginx/sokmo.js 644 <<'EOF' && changed=1
// Nginx has no setting that leaves its name out of the answers, and an empty value brings it back.
function quiet(r) {
    r.headersOut.Server = '-';
}

export default { quiet };
EOF

previous=$config.sokmo-prev
cp -p "$config" "$previous"
# BEGIN NGINX CONFIG
write "$config" 644 <<'EOF' && changed=1
# Managed by Sokmo. Edits are overwritten on the next provision and by updates of the agent.
load_module modules/ngx_http_js_module.so;
user nginx;
pid /run/nginx.pid;
error_log syslog:server=unix:/dev/log,nohostname,tag=nginx error;

worker_processes auto;
worker_rlimit_nofile 65536;
# A reload leaves the old processes to finish their requests, but not forever.
worker_shutdown_timeout 2m;

events {
    worker_connections 4096;
}

http {
    include mime.types;
    types {
        text/javascript mjs;
        application/manifest+json webmanifest;
    }
    default_type application/octet-stream;
    access_log off;
    server_tokens off;
    js_import sokmo.js;

    # Room for hundreds of sites, each with several long names.
    server_names_hash_max_size 16384;
    server_names_hash_bucket_size 512;

    client_header_timeout 10s;
    keepalive_timeout 2m;
    large_client_header_buffers 4 32k;

    # sokmo-certificates writes one file for each name, read at the handshake. So a name
    # without one has no HTTPS yet, and everything else goes on.
    http2 on;
    ssl_certificate /etc/nginx/certificates/$ssl_server_name.pem;
    ssl_certificate_key /etc/nginx/certificates/$ssl_server_name.pem;
    ssl_certificate_cache max=2000 inactive=1h valid=1m;
    ssl_protocols TLSv1.2 TLSv1.3;
    ssl_session_cache shared:sokmo:10m;
    ssl_session_timeout 1d;

    gzip on;
    gzip_proxied any;
    gzip_vary on;
    gzip_min_length 512;
    gzip_types text/plain text/css text/xml text/javascript application/javascript application/json
        application/ld+json application/manifest+json application/xml application/rss+xml
        application/atom+xml application/wasm image/svg+xml font/ttf font/otf;

    # The app's own value wins: then these are empty, and Nginx leaves an empty header out.
    map $sent_http_strict_transport_security $sokmo_hsts { "" "max-age=31536000"; }
    map $sent_http_referrer_policy $sokmo_referrer { "" "strict-origin-when-cross-origin"; }
    map $sent_http_x_content_type_options $sokmo_nosniff { "" "nosniff"; }
    map $sent_http_x_frame_options $sokmo_frame { "" "SAMEORIGIN"; }
    map $uri $sokmo_expires {
        default off;
        "~^/build/assets/.+-[A-Za-z0-9_-]{8}\.[a-z0-9]+(\.map)?$" 1y;
    }

    # What an app on a port gets. It must trust 127.0.0.1 as a proxy to see the visitor's
    # address and the https scheme. A visitor's own values are replaced.
    map $http_upgrade $sokmo_upgrade { "~*^websocket$" websocket; default ""; }
    map $sokmo_upgrade $sokmo_connection { websocket upgrade; default ""; }
    proxy_http_version 1.1;
    proxy_set_header Host $host;
    proxy_set_header X-Forwarded-For $remote_addr;
    proxy_set_header X-Forwarded-Proto $scheme;
    proxy_set_header X-Forwarded-Host $host;
    proxy_set_header Upgrade $sokmo_upgrade;
    proxy_set_header Connection $sokmo_connection;
    proxy_redirect off;
    # Answers and uploads flow through as they come, and the app sets its own limits.
    client_max_body_size 0;
    proxy_buffering off;
    proxy_request_buffering off;
    proxy_buffer_size 32k;
    proxy_buffers 8 32k;
    proxy_read_timeout 1h;
    proxy_send_timeout 1h;
    proxy_next_upstream error;

    # PHP answers few requests at once, so Nginx takes the slow part: it reads the whole
    # request first and holds the answer for a slow visitor.
    fastcgi_buffer_size 32k;
    fastcgi_buffers 16 32k;
    fastcgi_read_timeout 1h;
    fastcgi_send_timeout 1h;

    # Without this, Nginx's own pages show its name.
    error_page 400 403 404 405 408 411 412 413 414 415 416 421 429 494 495 496 497 500 501 502 503 504 505 507
        /.sokmo-error;

    server {
        listen 80 default_server;
        listen [::]:80 default_server;

        location ^~ /.well-known/acme-challenge/ {
            js_header_filter sokmo.quiet;
            default_type text/plain;
            root /var/lib/sokmo-certificates/www;
        }
        location / {
            js_header_filter sokmo.quiet;
            return 301 https://$host$request_uri;
        }
        location = /.sokmo-error {
            internal;
            js_header_filter sokmo.quiet;
            default_type text/html;
            return 200 "";
        }
    }

    # A name that no site has.
    server {
        listen 443 ssl default_server;
        listen [::]:443 ssl default_server;
        ssl_reject_handshake on;

        location / {
            return 421;
        }
        location = /.sokmo-error {
            internal;
            js_header_filter sokmo.quiet;
            default_type text/html;
            return 200 "";
        }
    }

    include /etc/nginx/sites/*.conf;
}
EOF
# END NGINX CONFIG

if ! check=$(nginx -t 2>&1); then
    changed=1
    fail 3 "Nginx rejects the config. Check $sites_dir. $(grep -m1 emerg <<<"$check" || true)"
fi

install -d -m 755 /etc/systemd/system/nginx.service.d
# The package leaves Nginx down after a crash. The agent writes the same file on servers from before.
# Before the other file, which had the first `Restart=` until now.
write /etc/systemd/system/nginx.service.d/50-sokmo-restart.conf 644 <<'EOF' || true
# Managed by Sokmo. It starts again by itself after a crash, never after a stop by a person.
[Unit]
StartLimitIntervalSec=0

[Service]
Restart=on-failure
RestartSec=2
RestartSteps=5
RestartMaxDelaySec=60
# systemd keeps the longer pause for as long as it runs. Once it has started, the next crash waits 2 seconds.
ExecStartPost=-+/usr/bin/systemctl reset-failed %n
EOF
# `systemctl reload` must end only when the new configuration serves, and fail when it does not.
write /etc/systemd/system/nginx.service.d/10-sokmo.conf 644 <<'EOF' || true
# Managed by Sokmo.
[Service]
ExecReload=
ExecReload=/usr/bin/bash -c 'last=$$(pgrep -n -P $$MAINPID); kill -HUP $$MAINPID; for i in {1..300}; do [[ $$(pgrep -n -P $$MAINPID) != "$$last" ]] && exit; sleep 0.1; done; exit 1'
EOF
# Always: a run that was cut off can have written them without this.
systemctl daemon-reload
# After an update of a library such as OpenSSL, needrestart would close every connection.
if [[ -d /etc/needrestart/restart.d ]]; then
    write /etc/needrestart/restart.d/nginx.service 755 <<'EOF' || true
#!/bin/sh
# Managed by Sokmo. The new process takes over the open ports of the old one.
exec /etc/init.d/nginx upgrade
EOF
fi

systemctl enable --quiet nginx.service
if ! systemctl is-active --quiet nginx.service; then
    # Exit 1: systemd does not know it yet. And between two tries, a start would wait for the next one.
    systemctl reset-failed nginx.service 2>/dev/null || true
    systemctl restart nginx.service
elif [[ -n $changed ]]; then
    systemctl reload nginx.service || fail 3 "Nginx did not load the config. See: journalctl -u nginx -n 50"
fi
systemctl is-active --quiet nginx.service || fail 3 "Nginx is not running. See: journalctl -u nginx -n 50"
changed=
rm -f "$previous"

# Certificates

write "$certbot_config" 644 <<EOF || true
$marker Edits are overwritten on the next provision.
non-interactive = true
agree-tos = true
$(if [[ -n $email ]]; then echo "email = $email"; else echo "register-unsafely-without-email = true"; fi)
server = $directory
authenticator = webroot
webroot-path = $webroot
deploy-hook = /usr/local/sbin/sokmo-certificates install
EOF

if [[ -n $ask ]]; then write "$state/ask" 644 <<<"$ask" || true; fi

write /usr/local/sbin/sokmo-certificates 755 <<'EOF' || true
#!/usr/bin/env bash
# Managed by Sokmo. Gets a certificate for every name in /etc/nginx/sites that has none or an expired
# one, and removes those of names that no site has any more. On the panel's server it also asks the panel
# for the domains of status pages. Each name has its own, so one that fails or comes later changes nothing
# for the others. certbot.timer renews them in time. For each name that has to wait,
# /var/lib/sokmo-certificates/why has a file that says why, which the panel shows.
#   sokmo-certificates           what sokmo-certificates.service runs
#   sokmo-certificates install   what certbot runs after each new certificate
set -Eeuo pipefail
umask 077

sites=/etc/nginx/sites
certificates=/etc/nginx/certificates
state=/var/lib/sokmo-certificates

if [[ ${1:-} == install ]]; then
    # One file with both, so Nginx never reads a certificate with another one's key.
    new=$(mktemp "$certificates/.new.XXXXXX")
    cat "$RENEWED_LINEAGE/fullchain.pem" "$RENEWED_LINEAGE/privkey.pem" >"$new"
    chgrp nginx "$new"
    chmod 640 "$new"
    exec mv -fT "$new" "$certificates/${RENEWED_LINEAGE##*/}.pem"
fi

minutes_since() { echo $((($(date +%s) - $(stat -c %Y "$1")) / 60)); }

# Whether the name has a certificate that has not expired. openssl is asked once for each file, because somebody
# can put an older one back. When it cannot say anything, the file counts. Nothing depends on the kept dates.
is_valid() { # <name>
    local until=0 of='' file=$certificates/$1.pem this
    [[ -s $file ]] || return 1
    this=$(stat -c '%Y %s' "$file") || this=unknown
    { read -r until of <"$state/until/$1"; } 2>/dev/null || until=0
    [[ $until =~ ^[1-9][0-9]{0,10}$ && $of == "$this" ]] || until=0
    ((until <= now)) || return 0
    until=$(openssl x509 -noout -enddate -in "$file" 2>/dev/null) || return 0
    until=$(date -d "${until#notAfter=}" +%s 2>/dev/null) || return 0
    { echo "$until $this" >"$state/until/$1"; } 2>/dev/null || true
    ((until > now))
}

# Prints the name when it leads here, and with a status behind it when Cloudflare answers in place of
# this server. A failed order counts against the limits of the certificate authority, and this question
# does not.
leads_here() {
    local answer
    answer=$(curl -fsLk --max-redirs 3 --max-time 5 --max-filesize 64 -w '\n%{http_code} %{url_effective} %header{server}' \
        "http://$1/.well-known/acme-challenge/$token" 2>/dev/null | tr -d '\0') || true
    if [[ $answer == "$token"$'\n'* ]]; then
        echo "$1"
    elif [[ $answer =~ $'\n'([1-5][0-9][0-9])" "https?"://$1/"[^\ ]*" "cloudflare$ ]]; then
        echo "$1 ${BASH_REMATCH[1]}"
    fi
}

reason() { # from certbot's output, the authority's word for the problem and the one line that says why
    awk '/^ *Type: / { type = $2 }
        /^ *Detail: / { detail = $0; sub(/^ *Detail: */, "", detail) }
        /unexpected error occurred:$/ { getline; error = $0 }
        !/^(Ask for help |Saving debug log |$)/ { last = $0 }
        END { $0 = detail ? detail : error ? error : last; $1 = $1
            print "type=" (detail ? type : ""); print "said=" substr($0, 1, 600) }'
}

# What the panel shows. Everybody may read it, and it has nothing secret. The next try is this many
# minutes after the last one, or sooner when the name leads here again. No certificate waits for this:
# what fails here is only told.
tell() { # <name> <what the server sees now> <minutes> [what the last order gave]
    save_reason "$@" || echo "The reason for $1 could not be saved in $state/why, so the panel does not show it"
}

save_reason() { # as `tell`. After `||` bash stops at no error by itself, so each step says it.
    local file=$state/why/$1 last=${4:-} tried new
    tried=$(stat -c %Y "$state/tried/$1") || return 1
    if [[ -n $last ]]; then
        last=tried=$tried$'\n'$last
    elif grep -qxF "tried=$tried" "$file" 2>/dev/null; then
        # Only what belongs to the last try. One that was cut off has left no reason.
        last=$(grep -E '^(tried|by|type|said)=' "$file") || return 1
    fi
    new=$(printf '%s\nnext=%s\n%s' "$2" $((tried + $3 * 60)) "$last")
    if [[ -f $file && $(<"$file") == "$new" ]]; then return 0; fi
    (umask 022 && printf '%s\n' "$new" >"$state/why/.new") || return 1
    mv -fT "$state/why/.new" "$file"
}

forget() { # <name>
    rm -f "$state/why/$1" || echo "The old reason for $1 could not be removed from $state/why"
}

get() { certbot certonly --config /etc/letsencrypt/sokmo.ini --cert-name "$1" -d "$1" 2>&1; }

# The authority wants no address, and it sends no emails. So one that it refuses never costs a certificate.
without_email() { # <certbot's output>
    local config=/etc/letsencrypt/sokmo.ini address
    address=$(sed -n 's/^email = //p' "$config") || return 1
    # Only the one that was refused: somebody can have written a better one meanwhile.
    [[ -n $address && $1 == *"$address is an invalid email address"* ]] || return 1
    awk -v refused="email = $address" '$0 == refused { $0 = "register-unsafely-without-email = true" } 1' "$config" >"$config.new" &&
        chmod 644 "$config.new" && mv -fT "$config.new" "$config" || return 1
    echo "The certificate authority refuses the email address, so it goes on without one"
}

order() { # <name>
    local name=$1 tried=$state/tried/$1 times=0 wait=0 here_now=no seen=here=no output why
    local through='does not lead to this server yet'
    if [[ -e $tried ]]; then times=$(<"$tried"); fi
    if [[ $'\n'$here$'\n' == *$'\n'"$name"$'\n'* ]]; then
        here_now=yes
        seen=here=yes
        wait=$((times * 15))
    elif [[ $'\n'$here$'\n' =~ $'\n'"$name "([0-9]+)$'\n' ]]; then
        seen+=$'\n'cloudflare=${BASH_REMATCH[1]}
        through="does not lead to this server: Cloudflare answers (${BASH_REMATCH[1]})"
    fi
    if [[ -s $certificates/$name.pem ]]; then seen+=$'\n'expired=yes; fi
    if [[ $here_now == no && -e $tried ]]; then
        # A server that cannot reach itself by its own names still gets there, only slowly.
        wait=360
        # What failed before says little about the time when the name leads here again. Then it orders at once, but
        # never within 15 minutes of an order that failed while it led here: a name can come and go.
        if ((times > 1)); then
            { echo 1 >"$state/tried/.new" && touch -r "$tried" "$state/tried/.new" && mv -fT "$state/tried/.new" "$tried"; } || true
        fi
    elif [[ $here_now == no ]]; then
        echo "$name $through"
        echo 0 >"$tried"
        tell "$name" "$seen" 360
        return 0
    fi
    if ((wait > 360)); then wait=360; fi
    if ((wait > 0)) && (($(minutes_since "$tried") < wait)); then
        tell "$name" "$seen" "$wait"
        return 0
    fi
    if output=$(get "$name") || { without_email "$output" && output=$(get "$name"); }; then
        # certbot runs the hook only for a new one. This one can be left from a site of before.
        is_valid "$name" || RENEWED_LINEAGE=/etc/letsencrypt/live/$name "$0" install
        echo "$name has its certificate"
        rm -f "$tried"
        forget "$name"
    elif [[ $output != *'Another instance of Certbot'* ]]; then
        why=$(reason <<<"$output") || why='said=its output could not be read'
        output=${why#*said=}
        echo "$name has no certificate: ${output:0:300}"
        # First the old reason: it does not belong to this try.
        forget "$name"
        wait=360
        if [[ $here_now == no ]]; then
            # So it does not wait once the name leads here.
            times=0
        elif ((++times < 24)); then
            wait=$((times * 15))
        fi
        echo "$times" >"$tried"
        tell "$name" "$seen" "$wait" "by=$(awk '$1 == "server" { print $3; exit }' /etc/letsencrypt/sokmo.ini)
$why"
    fi
}

# systemd does not tell about a change of the folder while this runs. A file is written under another
# name first, so the change that started this may come before the site.
sleep 0.3
before=$(stat -c %y "$sites")

mkdir -p "$state/tried" "$state/gone"
mkdir -p "$state/until" 2>/dev/null || true
now=$(date +%s)
(umask 022 && mkdir -p "$state/why") || echo "The panel cannot show why a name has no certificate"
# While the panel does not answer, the names of the last time stay.
if [[ -s $state/ask ]] && curl -fsS --max-time 10 -o "$state/asked.new" "$(<"$state/ask")?all=1" 2>/dev/null; then
    mv -f "$state/asked.new" "$state/asked"
fi
declare -A wanted=()
missing=()
while read -r name; do
    [[ $name =~ ^[a-z0-9-]+(\.[a-z0-9-]+)+$ && -z ${wanted[$name]:-} ]] || continue
    wanted[$name]=1
    rm -f "$state/gone/$name"
    if is_valid "$name"; then
        forget "$name"
    else
        missing+=("$name")
    fi
done < <(
    find "$sites" -maxdepth 1 -name '*.conf' -exec awk '$1 == "server_name" { gsub(/;/, ""); for (i = 2; i <= NF; i++) print $i }' {} +
    if [[ -s $state/asked ]]; then cat "$state/asked" && echo; fi
)

if ((${#missing[@]})); then
    token=$(head -c 16 /dev/urandom | od -An -tx1 | tr -d ' \n')
    probe=$state/www/.well-known/acme-challenge/$token
    trap 'rm -f "$probe"' EXIT
    (umask 022 && mkdir -p "${probe%/*}" && printf %s "$token" >"$probe")
    here=$(
        count=0
        for name in "${missing[@]}"; do
            leads_here "$name" &
            ((++count % 20)) || wait
        done
        wait
    )
    for name in "${missing[@]}"; do order "$name"; done
    rm -f "$probe"
fi

# Not at once: a change of a site that fails takes its names away for a moment.
for file in "$certificates"/*.pem "$state"/tried/*; do
    [[ -e $file ]] || continue
    name=${file##*/}
    name=${name%.pem}
    [[ -z ${wanted[$name]:-} ]] || continue
    if [[ ! -e $state/gone/$name ]]; then
        : >"$state/gone/$name"
    elif (($(minutes_since "$state/gone/$name") >= 60)); then
        rm -f "$certificates/$name.pem" "$state/tried/$name"
        rm -f "$state/until/$name" 2>/dev/null || true
        forget "$name"
        if [[ -e /etc/letsencrypt/renewal/$name.conf ]]; then
            certbot delete --quiet --non-interactive --cert-name "$name"
        fi
        rm -f "$state/gone/$name"
        echo "$name has no site any more, so its certificate is gone"
    fi
done
[[ $(stat -c %y "$sites") == "$before" ]] || exec "$0"
EOF

write /etc/systemd/system/sokmo-certificates.service 644 <<'EOF' && units=1
# Managed by Sokmo.
[Unit]
Description=Certificates for the names of the sites (Sokmo)
After=network-online.target nginx.service
Wants=network-online.target
# Many sites may change at once. At a limit, systemd would stop watching the folder too.
StartLimitIntervalSec=0

[Service]
Type=oneshot
ExecStart=/usr/local/sbin/sokmo-certificates
TimeoutStartSec=1h
Nice=10
# Its own words, without a "Starting" and "Finished" of systemd every minute.
SyslogLevel=notice
LogLevelMax=notice
NoNewPrivileges=yes
ProtectHome=yes
PrivateTmp=yes
EOF
write /etc/systemd/system/sokmo-certificates.path 644 <<'EOF' && units=1
# Managed by Sokmo. A new site gets its certificates at once.
[Path]
PathChanged=/etc/nginx/sites

[Install]
WantedBy=multi-user.target
EOF
write /etc/systemd/system/sokmo-certificates.timer 644 <<'EOF' && units=1
# Managed by Sokmo. For names whose DNS did not lead here yet.
[Timer]
OnBootSec=1min
OnUnitInactiveSec=1min
AccuracySec=5s

[Install]
WantedBy=timers.target
EOF
if [[ -n ${units:-} ]]; then systemctl daemon-reload; fi
systemctl enable --quiet --now sokmo-certificates.path sokmo-certificates.timer certbot.timer
systemctl start sokmo-certificates.service

site_count=$(find "$sites_dir" -maxdepth 1 -name '*.conf' | wc -l)
ok "Nginx ready ($site_count site file(s) in $sites_dir)"
