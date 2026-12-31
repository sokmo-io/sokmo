#!/bin/sh
# Inspect the host, authorize one temporary key, then let the panel take over.
set -eu
export LC_ALL=C
umask 077
panel_url='@PANEL@'
server_url='@PANEL@/servers/@SERVER@'
endpoint="$panel_url/connect/@TOKEN@"
source_ip='@SOURCE@'
# The same address when it is a public one.
seen_ip='@SEEN@'
key='@KEY@'
web_server='@WEB_SERVER@'
server_name='@NAME@'
server_role='@ROLE@'
keys=/root/.ssh/authorized_keys

check() {
    if "$1"; then
        printf '[ok] %s\n' "$2"
    else
        printf '[fail] %s. %s\n' "$2" "$3"
        passed=false
    fi
}

# Read token-bearing URLs from stdin so they stay out of the process list.
panel_wget() {
    wget --no-config -q -t 1 --max-redirect=0 -i - "$@"
}

reachable() {
    if command -v curl >/dev/null; then
        printf 'url = "%s"\n' "$1" | curl -q -fs --max-time 15 --proto '=https' -o /dev/null -K -
    else
        printf '%s\n' "$1" | panel_wget -T 15 -O /dev/null
    fi
}

# Prints the answer, and a line with its status: "HTTP 200" from curl, "HTTP/1.1 200 OK" from wget.
send_report() {
    if command -v curl >/dev/null; then
        curl -q -fs --max-time 30 --proto '=https' -w '\nHTTP %{http_code}\n' -H 'Content-Type: application/json' --data-binary @- -K /dev/fd/3 3<<CONFIG
url = "$endpoint/report"
CONFIG
    else
        # wget requires a regular file for the request body.
        report=$(mktemp) || return 1
        trap 'rm -f "$report"' EXIT
        cat > "$report" || return 1
        printf '%s\n' "$endpoint/report" | panel_wget -S -T 30 -O - --header='Content-Type: application/json' --post-file="$report" 2>&1
    fi
}

# @CONNECT_CHECKS@

detect_provider() {
    for field in sys_vendor product_name bios_vendor; do
        case $(cat "/sys/class/dmi/id/$field" 2>/dev/null | tr '[:upper:]' '[:lower:]') in
            *digitalocean*) echo digitalocean; return ;;
            *hetzner*) echo hetzner; return ;;
            *amazon*) echo aws; return ;;
            *vultr*) echo vultr; return ;;
            *linode*|*akamai*) echo akamai; return ;;
            *google*) echo google; return ;;
            *upcloud*) echo upcloud; return ;;
            *alibaba*) echo alibaba; return ;;
        esac
    done
    echo custom
}

# Prefer the address seen by the panel only if it belongs to this machine.
# Temporary and deprecated ones go away by themselves, so only the panel's own view brings one in.
addresses() {
    ip -o address show scope global 2>/dev/null | awk -v src="$source_ip" '
        {split($4,a,"/")}
        a[1]==src || !/ (temporary|deprecated|tentative|dadfailed)( |$)/ {print a[1]}'
    if command -v cloud-init >/dev/null; then
        cloud-init query ds.meta_data.public_ipv4 2>/dev/null || :
    fi
}

# Ignore addresses on the default route, including private addresses behind NAT.
private_address() {
    {
        ip -o -4 route show default 2>/dev/null
        ip -o -4 address show up scope global 2>/dev/null
    } | awk '
        $1 == "default" {
            for (i=1; i<NF; i++) if ($i=="dev") {primary[$(i+1)]=1; found=1}
            next
        }
        $3=="inet" && !ip {
            split($2,dev,"@")
            split($4,a,"/")
            if (!(dev[1] in primary) && a[1] ~ /^(10\.|172\.(1[6-9]|2[0-9]|3[01])\.|192\.168\.)/) ip=a[1]
        }
        END {if (ip && found) print "\"" ip "\""; else print "null"}'
}

plain_root_keys() {
    awk -v blob="$blob" '
        $1 ~ /^(ssh-ed25519|ssh-rsa|ecdsa-sha2-nistp[0-9]+)$/ && $2 != blob {print}
    ' "$keys" 2>/dev/null
}

root_public_keys() {
    # Leave room for the fingerprints and other checks in the 32 KiB report.
    plain_root_keys | awk -v budget="$((30000 - ${#fingerprints} - ${#signed_in} - ${#addresses}))" '
        $2 ~ /^[A-Za-z0-9+\/=]+$/ && length($2) <= 2048 && !seen[$2]++ {
            line = $1 " " $2
            sub(/^[ \t]*[^ \t]+[ \t]+[^ \t]+[ \t]*/, "")
            gsub(/[[:cntrl:]]/, "")
            comment = substr($0, 1, 400)
            gsub(/["\\]/, "\\\\&", comment)
            if (comment != "") line = line " " comment
            if (length(line) + 3 > budget) next
            budget -= length(line) + 3
            printf "%s\"%s\"", sep, line
            sep = ","
            if (++count == 20) exit
        }
    ' | iconv -c -f UTF-8 -t UTF-8
}

install_key() {
    [ ! -L /root/.ssh ] && [ ! -L "$keys" ] || return 1
    mkdir -p /root/.ssh && touch "$keys" &&
        chown root:root /root/.ssh "$keys" &&
        chmod 700 /root/.ssh && chmod 600 "$keys" || return 1
    if ! awk -v blob="$blob" '$1=="ssh-ed25519" && $2==blob {seen=1} END {exit !seen}' "$keys"; then
        printf '\n%s\n' "$key" >> "$keys" || return 1
    fi
}

main() {
    if [ "$(id -u)" != 0 ]; then
        echo '[fail] Run this command as root or use sudo bash.' >&2
        exit 1
    fi
    printf 'This command connects this server to Sokmo%s as %s.\n' "${server_name:+ with the name $server_name,}" "$server_role"
    echo 'Is it another one? Press Ctrl+C. Nothing changes before the checks pass.'
    passed=true
    ubuntu=false
    if check_ubuntu; then ubuntu=true; fi
    check "$ubuntu" 'Ubuntu 24.04 or 26.04' 'Use a supported Ubuntu LTS image.'
    os_name=$(printf '%s' "$os_name" | tr -cd 'a-zA-Z0-9 ._()-' | cut -c1-128)
    arch=false
    if [ "$(uname -m)" = x86_64 ]; then arch=true; fi
    check "$arch" 'x86-64' 'Choose an x86-64 machine.'
    systemd=false
    if [ "$(cat /proc/1/comm)" = systemd ]; then systemd=true; fi
    check "$systemd" 'systemd is PID 1' 'Use a server that starts Ubuntu with systemd.'
    container=false
    if systemd-detect-virt --container --quiet 2>/dev/null || [ -d /proc/vz ] || [ -e /.dockerenv ]; then
        container=true
    fi
    check "$(if "$container"; then echo false; else echo true; fi)" 'Outside a container' 'Use a VM instead of OpenVZ or LXC.'
    ram=$(awk '/^MemTotal:/ {print int($2/1024)}' /proc/meminfo)
    cpus=$(nproc)
    disk=$(df -Pm / | awk 'NR==2 {print $2}')
    free=$(df -Pm / | awk 'NR==2 {print $4}')
    if [ "$ram" -ge 900 ]; then
        printf '[ok] %s MiB RAM\n' "$ram"
    else
        printf '[fail] Needs at least 1 GB of RAM (found %s MiB)\n' "$ram"
        passed=false
    fi
    enough=false
    if [ "$free" -ge 2048 ]; then enough=true; fi
    check "$enough" "Disk space: $((free / 1024)) GB free" 'Free up at least 2 GB of disk space.'
    panel=false
    if reachable "$panel_url/up"; then panel=true; fi
    check "$panel" 'Panel HTTPS' 'Allow outbound HTTPS to the panel.'
    if check_apt_mirrors; then
        mirrors=true
        echo '[ok] Ubuntu mirrors'
    else
        mirrors=false
        passed=false
    fi
    agent=null
    if [ "$web_server" != caddy ]; then
        agent_ok=false
        agent_offer=
        if check_agent_offer; then agent_ok=true; fi
        agent="\"$agent_offer\""
        if [ "$agent_offer" = unreachable ]; then hint='Allow outbound HTTPS to apt.sokmo.io.'; else
            hint='The one this web server needs is not released yet. Pick Caddy in the panel, or try again later.'; fi
        check "$agent_ok" 'Sokmo agent for this web server' "$hint"
    fi
    looked=true
    found=$(find_programs) || looked=false
    if "$looked"; then
        printf '%s\n' "$found" | awk 'NF >= 4 {
            printf "[found] %s %s here already", $1, ($3 == "running" ? "runs" : "is")
            if ($4 != "-") printf ", on port %s", $4
            if (NF == 5) printf "%s port %s for this server only", ($4 == "-" ? ", on" : ", and on"), $5
            print "."
        }'
        programs=$(printf '%s\n' "$found" | awk 'NF >= 4 {
            printf "%s{\"name\":\"%s\",\"kind\":\"%s\",\"running\":%s,\"ports\":[%s]", sep, $1, $2,
                ($3 == "running" ? "true" : "false"), ($4 == "-" ? "" : $4)
            if (NF == 5) printf ",\"local_ports\":[%s]", $5
            printf "}"
            sep = ","
        }')
    else
        check false 'Programs on this server' "$found"
        programs=
    fi

    before=null
    if old_agent=$(find_old_agent); then
        if [ -n "$old_agent" ]; then
            echo '[found] This server was in Sokmo before.'
            before=$(printf '%s\n' "$old_agent" | awk '
                function text(value) { return value == "-" ? "null" : "\"" value "\"" }
                {printf "{\"key\":%s,\"id\":%s,\"role\":%s,\"web_server\":%s,\"sites\":%s}",
                    text($1), text($2), text($3), text($4), ($5 == "-" ? "null" : $5)}')
        fi
    else
        check false 'Sokmo on this server' "$old_agent."
    fi
    host=$(hostname | tr -cd 'a-zA-Z0-9._-')
    provider=$(detect_provider)
    ips=$(addresses)
    private_ipv4=$(private_address)
    ipv4=$(printf '%s\n' "$ips" | awk -F. -v src="$source_ip" '
        NF==4 && /^[0-9.]+$/ && $1>0 && $1<224 && $1!=10 && $1!=127 &&
        !($1==192 && $2==168) && !($1==172 && $2>=16 && $2<32) &&
        !($1==169 && $2==254) && !($1==100 && $2>=64 && $2<128) {
            if (!ip || $0==src) ip=$0
        } END {if(ip) print "\"" ip "\""; else print "null"}')
    ipv6=$(printf '%s\n' "$ips" | awk -v src="$source_ip" '/^[23][0-9a-fA-F:]*:/ && /^[0-9a-fA-F:]+$/ {
        if (!ip || $0==src) ip=$0
    } END {if(ip) print "\"" ip "\""; else print "null"}')
    known=$(printf '%s\n' "$ips" | awk '/^[0-9a-fA-F:.]+$/ && /[.:]/ && !seen[$0]++ && ++count <= 8')
    addresses=$(printf '%s\n' "$known" | awk 'NF {printf "%s\"%s\"", sep, $0; sep=","}')
    known=$(printf '%s\n' "$known" | awk 'NF {printf "%s%s", sep, $0; sep=", "}')
    if [ "$ipv4$ipv6" != nullnull ]; then
        check true 'Public IP' ''
    elif [ -n "$seen_ip" ]; then
        # Some clouds translate it outside the machine. An owner confirms in the panel that it is this server's.
        check true "Public IP: Sokmo sees this server at $seen_ip. The server itself has only ${known:-none}" ''
    else
        check false 'Public IP' "Found only ${known:-none}. Assign a public IP, or enter the server details by hand in the panel: $server_url"
    fi

    config=$(/usr/sbin/sshd -T -C user=root,host=localhost,addr=127.0.0.1 2>/dev/null || :)
    ports=$(printf '%s\n' "$config" | awk '$1=="port" && $2~/^[0-9]+$/ {printf "%s%d",sep,$2;sep=","}')
    ssh=false
    if [ -n "$ports" ]; then ssh=true; fi
    check "$ssh" "SSH ports $ports" 'Start OpenSSH and check sshd -T.'
    host_key=$(awk '$1=="ssh-ed25519" && $2~/^[A-Za-z0-9+\/=]+$/ {print $1,$2; exit}' /etc/ssh/ssh_host_ed25519_key.pub 2>/dev/null || :)
    has_key=false
    if [ -n "$host_key" ]; then has_key=true; fi
    check "$has_key" 'Ed25519 host key' 'Run ssh-keygen -A.'
    root_login=false
    if printf '%s\n' "$config" | grep -Eq '^permitrootlogin (yes|prohibit-password|without-password)$' &&
        printf '%s\n' "$config" | grep -qx 'pubkeyauthentication yes'; then root_login=true; fi
    check "$root_login" 'Root key login' 'Sokmo needs root key login during setup. Set PermitRootLogin prohibit-password and PubkeyAuthentication yes, then reload SSH.'

    blob=$(printf '%s\n' "$key" | awk '{print $2}')
    fingerprints=$(plain_root_keys | awk '{print $1,$2}' |
        ssh-keygen -lf - -E sha256 2>/dev/null |
        awk '$2~/^SHA256:/ {printf "%s\"%s\"",sep,$2;sep=","}')
    signed_in=$(signed_in_keys | awk '{printf "%s\"%s\"",sep,$1;sep=","}')
    public_keys=$(root_public_keys)
    installed=false
    asks=false
    if "$passed"; then
        # The panel says whether this is the right server before anything changes on it. A saved copy of an
        # expired script ends here, and never puts the retired key back.
        asks=true
        report_to_panel
        asks=false
        case "$reply" in
            *'"add_key":true'*) ;;
            *) finish ;;
        esac
        if install_key; then installed=true; fi
        check "$installed" 'Sokmo key added' 'Check permissions on /root/.ssh.'
    fi
    report_to_panel
    finish
}

report_to_panel() {
    reply=$(send_report <<REPORT
{"hostname":"$host","provider":"$provider","ipv4":$ipv4,"private_ipv4":$private_ipv4,"ipv6":$ipv6,"addresses":[$addresses],"ports":[$ports],"host_key":"$host_key","root_keys":[$fingerprints],
"root_public_keys":[$public_keys],"signed_in_keys":[$signed_in],
"ram_mb":$ram,"cpus":$cpus,"disk_mb":$disk,"free_mb":$free,"ubuntu":$ubuntu,"os_name":"$os_name","x86_64":$arch,"systemd":$systemd,
"container":$container,"panel":$panel,"mirrors":$mirrors,"failed_mirrors":[${failed_mirrors:-}],"agent":$agent,"root_login":$root_login,"installed":$installed,
"programs":[$programs],"looked":$looked,"before":$before,"asks":$asks}
REPORT
    ) && return
    # Without an answer, or with one of a gateway, the report may have arrived all the same.
    case $(printf '%s\n' "$reply" | awk '$1 ~ /^HTTP/ {status=$2} END {print status}') in
        408 | 429) ;;
        4??)
            printf '[fail] The panel did not accept the report. See the state of this server, or get a new command, at %s\n' "$server_url"
            exit 1 ;;
    esac
    printf '[fail] The panel did not confirm that it got the report. Look at this server before you run the command again: %s\n' "$server_url"
    exit 1
}

finish() {
    # A plain sentence of the panel, without quotes or escapes.
    message=$(printf '%s\n' "$reply" | sed -n 's/.*"message":"\([^"\\]*\)".*/\1/p')
    if [ -n "$message" ]; then printf '[fail] %s\n' "$message"; fi
    case "$reply" in
        *'"answer":true'*)
            printf 'Connected to Sokmo. Nothing is installed yet: Sokmo needs an answer from you in the panel: %s\n' "$server_url"
            exit 0 ;;
        *'"connected":true'*) printf 'Connected to Sokmo. Setup continues in your panel: %s\n' "$server_url"; exit 0 ;;
        *'"retryable":true'*) echo '[fail] Fix the checks above and rerun this command before it expires.'; exit 1 ;;
        *) echo '[fail] Check the server details in the panel before getting a new command.'; exit 1 ;;
    esac
}
main
