#!/usr/bin/env bash
# Proves on a real server that `php` in a terminal is the version of the site whose folder it is typed in,
# and elsewhere the one chosen for the server: over SSH, from cron, sudo and a web request, during a change
# of version and after one that was undone. That installing PHP never changes it, that a `php` somebody put
# there stays, and that a site's user cannot use it against root. It breaks each protection once.
#
# Run it only on a server you can throw away. It needs what scripts/test-agent-php-sites.sh asks for in its
# first lines, that script beside this one, and 2 GB of memory. It removes every PHP version first.
#
#   test-agent-php-terminal.sh all     terminal and site checks, about 8 minutes
#   test-agent-php-terminal.sh clean   remove what the checks made, also after a run that was cut off
#   test-agent-php-terminal.sh purge /path/to/sokmo-agent.deb
#       On a disposable Ubuntu 24.04 or 26.04 server without PHP or sites. Run as root with the
#       package's dependencies installed. This purges the agent and removes the PHP 8.4 command.
set -Eeuo pipefail

here=$(cd "$(dirname "$0")" && pwd)
helpers=$here/test-agent-php-sites.sh
[[ -s $helpers ]] || { echo "Copy scripts/test-agent-php-sites.sh beside this file first." >&2; exit 1; }
# shellcheck source=/dev/null
source <(sed '/^all() {$/,$d' "$helpers") caddy
: "${agent:?}" "${units:?}" "${work:?}" "${deployer:?}"

registry=/var/lib/sokmo/sites
program=/usr/lib/sokmo-php
choice=/etc/sokmo-php
ask='echo PHP_MAJOR_VERSION, ".", PHP_MINOR_VERSION;'
failures=0

# acme and news share an account. news starts on 8.4, as blog does.
version_of() {
    local version=''
    if [[ -s $registry/$1.json ]]; then version=$(field php <"$registry/$1.json"); fi
    if [[ -z $version && $1 == 1 ]]; then version=8.5; fi
    echo "${version:-8.4}"
}
in_folder() { # <user> <folder> <command…>: what it prints there, without anything from this shell
    local user=$1 folder=$2
    shift 2
    # shellcheck disable=SC2016
    runuser -u "$user" -- env -i /bin/sh -c 'cd "$0" && exec "$@"' "$folder" "$@" 2>&1 </dev/null || true
}
php_in() { in_folder "$1" "$2" /usr/bin/env php -r "$ask"; }
terminal() { php_in root /; }
over_ssh() { # <command>: as acme
    ssh -i "$work/key" -o BatchMode=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
        -o LogLevel=ERROR acme@127.0.0.1 "$1" 2>&1 </dev/null || true
}
change() { # <site> <version>: sets $answer
    local id
    id=$(new_id)
    printf '{"id":"%s","work":{"kind":"change_php","site":%s,"owner":"owner-%s","version":"%s","health_path":"/up"},"limits":{"seconds":1800,"memory_mib":1024,"file_mib":1024}}' \
        "$id" "$1" "$1" "$2" | "$agent" job start >/dev/null
    while answer=$("$agent" job status "$id" </dev/null) && [[ $(field state <<<"$answer") == running ]]; do sleep 0.3; done
    echo "       $answer"
}
status() { "$agent" php status </dev/null | tr -d '\n'; }
no_php() { [[ ! -e /usr/bin/php && ! -L /usr/bin/php && ! -e $program && ! -e $choice ]]; }

ask_on_the_web() {
    cat >>routes/web.php <<'PHP'
Route::get('/shell', fn () => trim((string) shell_exec('php -r "echo PHP_VERSION;" 2>&1')));
PHP
}
# Works in the trial of a change and fails live. Only the trial has this folder.
breaks_live_on_85() {
    ask_on_the_web
    sed -i "2i if (PHP_VERSION_ID >= 80500 \&\& ! file_exists('/run/acme-trial')) { http_response_code(500); exit; }" public/index.php
}

# The protections. Each of these is broken once below, to see it fail.

own_folder_only() { [[ $(php_in acme /home/acme/blog) == 8.3 ]]; }
links_are_followed() { # as in a login shell that came through a link, which keeps the name of the link
    # shellcheck disable=SC2016
    [[ $(runuser -u acme -- sh -c 'cd /home/acme/short && exec php -r "$0"' "$ask" 2>&1 </dev/null) == 8.5 ]]
}
one_process() { # the same process from the start, so signals and the exit code are PHP's own
    local pid ended=0
    (cd /home/acme/acme && exec php -r 'sleep(60);') &
    pid=$!
    sleep 0.5
    [[ $(readlink "/proc/$pid/exe") == /usr/bin/php8.5 ]] || { kill "$pid"; return 1; }
    kill -TERM "$pid"
    wait "$pid" || ended=$?
    [[ $ended == 143 ]]
}
root_runs_only_php() { # acme plants programs and values, and root comes by
    local name
    rm -f "$work/planted"
    install -d -o acme -g acme /home/acme/acme/bin
    for name in php php8.5 php8.3 pwd read exec sh; do
        printf '#!/bin/sh\necho %s >>%s\n' "$name" "$work/planted" >"/home/acme/acme/bin/$name"
        chmod 755 "/home/acme/acme/bin/$name"
    done
    cp -a /home/acme/acme/bin/. /home/acme/acme/
    echo "echo ENV >>$work/planted" >/home/acme/acme/env
    (cd /home/acme/acme && env PATH=.:/home/acme/acme/bin:/usr/bin IFS=8 ENV=./env BASH_ENV=./env PWD=/home/blog/blog \
        sokmo_version=../../home/acme/acme/x sokmo_unit=/dev/null /usr/bin/php -r "$ask" >"$work/said" 2>&1) || true
    (cd /home/acme/acme && rm -f php php8.5 php8.3 pwd read exec sh env && rm -rf bin)
    [[ $(<"$work/said") == 8.5 && ! -e $work/planted ]]
}
survives_an_install() { # php stays 8.3 while a newer version comes
    [[ $(terminal) == 8.3 ]] || return 1
    job remove 8.6 >/dev/null
    [[ $(job install 8.6 | field state) == succeeded && $(terminal) == 8.3 ]]
}
break_program() { # <text> <other text>
    sed -i "s|$1|$2|" "$program"
    if cmp -s "$program" "$work/program"; then echo "Nothing to break: $1" >&2; exit 1; fi
}
mend_program() { "$agent" configure >/dev/null; }

extra() { # microseconds that `php` adds: the median of many pairs, one after the other
    local start middle end version
    cd "$1"
    version=$(php -r "$ask")
    for _ in $(seq 400); do
        start=${EPOCHREALTIME/./}
        "/usr/bin/php$version" -n -r '' </dev/null
        middle=${EPOCHREALTIME/./}
        /usr/bin/php -n -r '' </dev/null
        end=${EPOCHREALTIME/./}
        echo $((end - middle - (middle - start)))
    done | sort -n | sed -n 200p
    cd /
}

tidy() {
    rm -f /etc/cron.d/sokmo-phpterminal /usr/local/bin/composer /usr/local/bin/php
    if [[ -e $work/composer.before ]]; then mv "$work/composer.before" /usr/local/bin/composer; fi
    if [[ -x $program ]]; then update-alternatives --auto php >/dev/null 2>&1 || true; fi
    clean
}

# The `php` that the PATH of this shell leads to. `terminal` looks only in /bin and /usr/bin.
by_path() { (cd / && hash -r && php -r "$ask"); }

purge() {
    local deb=$1 kept=/var/lib/sokmo/php-terminal saved
    if [[ $(dpkg-deb -f "$deb" Package) != sokmo-agent ]]; then
        echo "This is not the agent package. Give the path to its .deb file." >&2
        exit 1
    fi
    if compgen -G "$registry/*.json" >/dev/null || command -v php >/dev/null ||
        [[ -e /usr/local/bin/php || -L /usr/local/bin/php ]]; then
        echo "This server has sites or PHP. Use a disposable server without either." >&2
        exit 1
    fi
    dpkg -i "$deb"
    same "8.4 comes" "$(job install 8.4 | field state)" succeeded
    same "8.5 comes" "$(job install 8.5 | field state)" succeeded
    "$agent" php terminal 8.4 </dev/null
    same "the server chose 8.4" "$(terminal)" 8.4
    apt-get purge -y sokmo-agent
    check "the program is gone" test ! -e "$program"
    check "the choice is gone from /etc" test ! -e "$choice"
    same "Debian runs 8.5" "$(terminal)" 8.5
    dpkg -i "$deb"
    same "the agent brings back 8.4" "$(terminal) $(<"$choice")" "8.4 8.4"
    check "the choice was used once" test ! -e "$kept"
    "$agent" php terminal 8.5 </dev/null
    "$agent" configure
    same "the new choice stays" "$(terminal)" 8.5

    "$agent" php terminal 8.4 </dev/null
    ln -s /usr/bin/php8.5 /usr/local/bin/php
    trap 'rm -f /usr/local/bin/php' EXIT
    same "a php put there by hand comes first" "$(by_path)" 8.5
    apt-get purge -y sokmo-agent
    same "purge leaves it alone" "$(readlink /usr/local/bin/php)" /usr/bin/php8.5
    dpkg -i "$deb"
    same "it still comes first" "$(by_path) $(<"$choice")" "8.5 8.4"
    rm /usr/local/bin/php
    trap - EXIT
    same "without it the server runs 8.4" "$(terminal)" 8.4

    apt-get purge -y sokmo-agent
    saved=$(mktemp -d)
    mv "$kept" "$saved/choice"
    ln -s "$saved/choice" "$kept"
    dpkg -i "$deb"
    same "the agent ignores a link" "$(terminal) $(<"$choice")" "8.5 8.5"
    same "the file it points to stays" "$(<"$saved/choice")" 8.4
    rm "$saved/choice"
    rmdir "$saved"

    "$agent" php terminal 8.4 </dev/null
    apt-get purge -y sokmo-agent
    apt-get remove -y php8.4-cli
    check "8.4 is gone" test ! -e /usr/bin/php8.4
    dpkg -i "$deb"
    same "only 8.5 is left" "$(terminal) $(<"$choice")" "8.5 8.5"
    ((failures == 0))
}

all() {
    local id answer version folder before
    if compgen -G "$registry/*.json" >/dev/null; then
        echo "This server has sites. Use one you can throw away." >&2
        exit 1
    fi
    [[ -x $deployer ]] || { echo "Copy the deploy_site example to $deployer first." >&2; exit 1; }
    [[ ! -e /usr/local/bin/php ]] || { echo "This server has its own /usr/local/bin/php." >&2; exit 1; }
    exec 3>&1
    trap tidy EXIT
    mkdir -p "$work"
    if [[ -e /usr/local/bin/composer ]]; then mv /usr/local/bin/composer "$work/composer.before"; fi

    echo "== From nothing"
    for _ in 1 2; do
        for version in 8.3 8.4 8.5 8.6; do job remove "$version" >/dev/null; done
    done
    check "without PHP nothing is left of it" no_php
    check "nothing can be chosen" has "$("$agent" php terminal 8.4 </dev/null 2>&1 || true)" "not installed"
    same "8.4 comes" "$(job install 8.4 | field state)" succeeded
    same "php is 8.4" "$(terminal)" 8.4
    same "8.5 comes" "$(job install 8.5 | field state)" succeeded
    same "php is still 8.4" "$(terminal)" 8.4
    check "the full names work" test "$(php8.4 -r "$ask") $(php8.5 -r "$ask")" = "8.4 8.5"

    echo "== A server from before 0.14.0"
    # The same command is in the package's postrm.
    update-alternatives --remove php "$program"
    rm -f "$program" "$choice"
    same "there php is the newest" "$(terminal)" 8.5
    "$agent" configure >/dev/null
    same "with the new agent it stays that" "$(terminal) $(<"$choice")" "8.5 8.5"
    same "8.3 comes" "$(job install 8.3 | field state)" succeeded
    check "8.3 is chosen" "$agent" php terminal 8.3 </dev/null
    same "php is 8.3" "$(terminal)" 8.3
    cp "$program" "$work/program"
    before=$(stat -c %i "$program" "$choice")
    "$agent" configure >/dev/null
    same "configure changes nothing" "$(stat -c %i "$program" "$choice")" "$before"

    echo "== Three sites: acme on 8.5 and news on 8.4 in one account, blog on 8.4, and one without PHP"
    make_app
    serve_artifacts
    pack aaaaaaa ask_on_the_web
    for id in 1 2 3; do
        check "$(name "$id") is applied" apply "$id" "$(version_of "$id")"
        environment "$id" Proof >"$work/env"
        check "its environment is saved" engine write-env "$id" <"$work/env"
        check "$(name "$id") is deployed" deploy "$id" aaaaaaa
        check "$(name "$id") answers" wait_for 30 up "$id"
    done
    check "site9 is applied" apply 9
    as 9 mkdir /home/site9/site9

    echo "== The folder decides"
    as 1 ln -sfn /home/acme/acme/current /home/acme/short
    as 1 mkdir -p /home/acme/blog/current /home/acme/acme/odd "/home/acme/acme/a b"
    for folder in /home/acme/acme /home/acme/acme/current /home/acme/acme/current/public \
        /home/acme/acme/releases/aaaaaaa/vendor/bin /home/acme/acme/shared /home/acme/short "/home/acme/acme/a b"; do
        same "8.5 in $folder" "$(php_in acme "$folder")" 8.5
    done
    same "8.4 in the other site of the same user" "$(php_in acme /home/acme/news/current)" 8.4
    same "8.4 in blog" "$(php_in blog /home/blog/blog/current)" 8.4
    for folder in /home/acme / /tmp /home; do
        same "the server's 8.3 in $folder" "$(php_in acme "$folder")" 8.3
    done
    same "and in a site without PHP" "$(php_in site9 /home/site9/site9)" 8.3
    check "and in a folder that only has the name of a site" own_folder_only
    check "a link to a site is the site" links_are_followed
    # shellcheck disable=SC2016
    same "a folder that is gone is no site" \
        "$(runuser -u acme -- sh -c 'cd /home/acme/acme/odd && rmdir ../odd && exec php -r "$0"' "$ask" 2>/dev/null </dev/null)" 8.3

    echo "== Every way in"
    ssh-keygen -q -t ed25519 -N '' -f "$work/key"
    printf '{"version":%s,"keys":["%s"]}' "$(date +%s)" "$(<"$work/key.pub")" | "$agent" site keys 1 >/dev/null
    same "over SSH, in the folder" "$(over_ssh "cd acme/current && php -r '$ask'")" 8.5
    same "over SSH, in the home" "$(over_ssh "php -r '$ask'")" 8.3
    same "in a login shell" "$(over_ssh "bash -lc 'cd news/current && php -r \"echo PHP_VERSION_ID >= 80500 ? 5 : 4;\"'")" 4
    # shellcheck disable=SC2016
    as 1 sh -c 'printf "%s\n" "#!/usr/bin/env php" "<?php echo PHP_MAJOR_VERSION, \".\", PHP_MINOR_VERSION, \" \", PHP_BINARY;" >"$0/ask"; sed "1s/.*/#!\/usr\/bin\/php/" "$0/ask" >"$0/ask2"; chmod 755 "$0"/ask*' /home/acme/acme
    same "a script with env, and PHP knows its own program" "$(in_folder acme /home/acme/acme ./ask)" "8.5 /usr/bin/php8.5"
    same "a script with /usr/bin/php" "$(in_folder acme /home/acme/acme ./ask2)" "8.5 /usr/bin/php8.5"
    as 1 chmod 755 /home/acme/acme/current/artisan
    check "./artisan" has "$(over_ssh 'cd acme/current && ./artisan about --only=environment')" "PHP Version"
    check "on 8.5" grep -qE 'PHP Version.* 8\.5\.' <<<"$(over_ssh 'cd acme/current && ./artisan about --only=environment')"
    install -m 755 "$work/composer.phar" /usr/local/bin/composer
    check "composer on 8.5" grep -qE 'PHP version 8\.5\.[0-9]+ \(/usr/bin/php8\.5\)' <<<"$(over_ssh 'cd acme/current && composer --version')"
    check "and on 8.4 in news" grep -qE 'PHP version 8\.4\.' <<<"$(over_ssh 'cd news/current && composer --version')"
    check "a request on the web that runs php" has "$(get 1 /shell)" "8.5."
    same "sudo -u" "$(cd /home/acme/acme && sudo -u acme php -r "$ask" </dev/null)" 8.5
    same "root in the site's folder" "$(php_in root /home/acme/acme)" 8.5
    printf '* * * * * acme cd /home/acme/news/current && php -r "echo PHP_VERSION;" >/home/acme/cron-in 2>&1\n* * * * * acme php -r "echo PHP_VERSION;" >/home/acme/cron-out 2>&1\n' >/etc/cron.d/sokmo-phpterminal
    chmod 644 /etc/cron.d/sokmo-phpterminal
    check "cron runs both" wait_for 130 sh -c 'test -s /home/acme/cron-in && test -s /home/acme/cron-out'
    check "8.4 in the folder of news, and 8.3 elsewhere" \
        test "$(cut -c1-3 /home/acme/cron-in) $(cut -c1-3 /home/acme/cron-out)" = "8.4 8.3"
    rm -f /etc/cron.d/sokmo-phpterminal

    echo "== Passed on unchanged"
    cd /home/acme/acme
    # shellcheck disable=SC2016
    same "every argument" "$(php -r 'echo json_encode(array_slice($argv, 1));' -- 'a  b' '' '*' $'c\nd' '$HOME' -v)" \
        '["a  b","","*","c\nd","$HOME","-v"]'
    same "the input" "$(printf 'one\ntwo' | php -r 'echo strrev(stream_get_contents(STDIN));')" $'owt\neno'
    answer=0
    php -r 'fwrite(STDERR, "to stderr"); exit(42);' 2>"$work/said" || answer=$?
    same "the exit code and the errors" "$answer $(<"$work/said")" "42 to stderr"
    check "signals, in one process" one_process
    # shellcheck disable=SC2016
    same "the environment" "$(env -i PWD=/home/acme/acme A='x  y' LANG=C name=n version=1 php -r '$e = getenv(); ksort($e); echo json_encode($e, 64);')" \
        '{"A":"x  y","LANG":"C","PWD":"/home/acme/acme","name":"n","version":"1"}'
    cd /

    echo "== What a site's user can do with it"
    check "root runs nothing of theirs" root_runs_only_php
    for answer in "$program" "$choice" /usr/bin/php /etc/alternatives/php "$units/acme-web.service"; do
        check "acme cannot write $answer" fails runuser -u acme -- test -w "$answer"
        check "nor put another in its place" fails runuser -u acme -- test -w "$(dirname "$answer")"
    done
    check "acme cannot choose" fails runuser -u acme -- "$agent" php terminal 8.4
    for answer in 8.7 ../8.4 '8.4 x' ''; do
        check "'$answer' is not a version" fails "$agent" php terminal "$answer"
    done
    same "nothing changed" "$(<"$choice")" 8.3

    echo "== The choice"
    answer=$(status)
    echo "       $answer"
    check "the status has it" has "$answer" '"terminal":"8.3"'
    check "suggests the one most sites use" has "$answer" '"suggested":"8.4"'
    check "sees no other php" has "$answer" '"other_php":null'
    check "and shows where web and terminal differ" has "$answer" '{"setting":"memory_limit","web":"128M","terminal":"-1"}'
    same "as they do" "$(get 1 /shell >/dev/null; php8.5 -r 'echo ini_get("memory_limit");')" -1
    same "8.3 cannot be removed" "$(job remove 8.3 | field problem)" php_in_terminal
    same "and is still there" "$(terminal)" 8.3
    check "an install changes nothing" survives_an_install
    check "8.6 is chosen" "$agent" php terminal 8.6 </dev/null
    same "php is 8.6" "$(terminal)" 8.6
    same "but not in a site" "$(php_in acme /home/acme/acme)" 8.5
    check "8.3 is chosen again" "$agent" php terminal 8.3 </dev/null
    same "8.6 can go" "$(job remove 8.6 | field state)" succeeded
    mv /usr/bin/php8.3 /usr/bin/php8.3.away
    check "a version that is gone is named" has "$(terminal)" "PHP 8.3 is not installed"
    same "which a site does not notice" "$(php_in acme /home/acme/acme)" 8.5
    mv /usr/bin/php8.3.away /usr/bin/php8.3

    echo "== A site changes its version"
    sleep 41 # the end of the last deploy
    : >"$work/seen"
    while [[ -e $work/seen ]]; do php_in acme /home/acme/acme; echo; done >"$work/versions" 2>&1 &
    change 1 8.4
    rm -f "$work/seen"
    wait
    same "it does" "$(field state <<<"$answer")" succeeded
    same "php follows" "$(php_in acme /home/acme/acme)" 8.4
    same "and was one of the two at every moment" "$(sort -u "$work/versions" | tr '\n' ' ')" "8.4 8.5 "
    pack bbbbbbb breaks_live_on_85
    check "a release that fails only live on 8.5 is deployed" deploy 1 bbbbbbb
    sleep 41
    : >"$work/seen"
    while [[ -e $work/seen ]]; do php_in acme /home/acme/acme; echo; done >"$work/versions" 2>&1 &
    change 1 8.5
    rm -f "$work/seen"
    wait
    same "a change to 8.5 is undone" "$(field problem <<<"$answer")" php_undone
    same "php went with it" "$(sort -u "$work/versions" | tr '\n' ' ')" "8.4 8.5 "
    same "and came back" "$(php_in acme /home/acme/acme)" 8.4
    check "a good release is deployed" deploy 1 aaaaaaa
    sleep 41
    change 1 8.5
    same "acme is on 8.5 again" "$(php_in acme /home/acme/acme)" 8.5

    echo "== A php that somebody put there"
    printf '#!/bin/sh\necho mine\n' >/usr/local/bin/php
    chmod 755 /usr/local/bin/php
    hash -r
    "$agent" configure >/dev/null
    "$agent" php terminal 8.4 </dev/null
    same "one in /usr/local/bin stays" "$(cd /home/acme/acme && php)" mine
    check "and the status names it" has "$(status)" '"other_php":"/usr/local/bin/php"'
    rm /usr/local/bin/php
    hash -r
    update-alternatives --set php /usr/bin/php8.3 >/dev/null
    "$agent" configure >/dev/null
    same "8.6 comes" "$(job install 8.6 | field state)" succeeded
    same "one chosen with update-alternatives stays" "$(php_in acme /home/acme/acme)" 8.3
    check "and the status names it" has "$(status)" '"other_php":"/usr/bin/php8.3"'
    update-alternatives --auto php >/dev/null
    same "until it is taken back" "$(php_in acme /home/acme/acme)" 8.5
    mv /usr/bin/php "$work/link"
    printf '#!/bin/sh\necho mine\n' >/usr/bin/php
    chmod 755 /usr/bin/php
    "$agent" configure >/dev/null
    same "8.6 goes" "$(job remove 8.6 | field state)" succeeded
    same "a file in /usr/bin stays" "$(/usr/bin/php)" mine
    check "and the status names it" has "$(status)" '"other_php":"/usr/bin/php"'
    mv -f "$work/link" /usr/bin/php
    check "8.3 is chosen" "$agent" php terminal 8.3 </dev/null

    echo "== What it costs"
    for folder in / /home/acme/acme/current; do
        answer=$(extra "$folder")
        echo "       $answer microseconds more in $folder"
        check "less than 5 ms" test "$answer" -lt 5000
    done

    echo "== The checks notice when a protection is missing"
    # shellcheck disable=SC2016
    break_program '"WorkingDirectory=$sokmo_site")' 'WorkingDirectory=*)'
    check "a folder with the name of a site" fails own_folder_only
    mend_program
    check "closed again" own_folder_only
    break_program 'pwd -P 2>/dev/null' 'pwd -L 2>/dev/null'
    check "a link" fails links_are_followed
    mend_program
    check "followed again" links_are_followed
    break_program '^exec "' '"'
    check "a second process" fails one_process
    mend_program
    check "one again" one_process
    break_program '^exec "/usr/bin/' 'exec "'
    check "a program found by its name" fails root_runs_only_php
    mend_program
    check "only PHP again" root_runs_only_php
    update-alternatives --remove php "$program"
    check "Debian's own choice, which is the newest" fails survives_an_install
    mend_program
    check "the server's again" survives_an_install
    same "8.6 goes" "$(job remove 8.6 | field state)" succeeded
    "$agent" php terminal 8.4 </dev/null
    same "a version that is no longer chosen can go" "$(job remove 8.3 | field state)" succeeded

    echo "== The end"
    for id in 9 3 2 1; do check "$(name "$id") is removed" remove "$id"; done
    stop_artifacts
    same "8.5 goes" "$(job remove 8.5 | field state)" succeeded
    same "the last one can go although it is chosen" "$(job remove 8.4 | field state)" succeeded
    check "and php with it" no_php
    same "8.4 comes back" "$(job install 8.4 | field state)" succeeded
    same "php is 8.4" "$(terminal)" 8.4

    echo
    if ((failures)); then
        echo "$failures checks failed."
        exit 1
    fi
    echo "Every check passed."
}

case "${1:-}" in
all) all ;;
clean) tidy ;;
purge) purge "${2:?Give the path to the agent package.}" ;;
*)
    sed -n '2,/^set/{/^#/s/^# \{0,1\}//p;}' "$0"
    exit 1
    ;;
esac
