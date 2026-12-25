#!/usr/bin/env bash
# Proves on a real server that a live PHP site changes its version, and the values of its PHP, without
# losing a request, that what does not work never stays, and that a change killed at any moment leaves a
# whole site.
#
# How to run it, on a server you can throw away: once on Ubuntu 24.04 and once on 26.04. The server
# needs what scripts/test-agent-php-sites.sh asks for in its first lines (root, Caddy, the login sokmo,
# no sites, "app" in /var/lib/sokmo/role.json), and 2 GB of memory.
#
#   1. On the Mac, in the worktree:
#        cargo zigbuild --release --locked --target x86_64-unknown-linux-gnu.2.39 -p sokmo-agent
#        cargo zigbuild --release --locked --target x86_64-unknown-linux-gnu.2.39 -p sokmo-engine \
#            --example deploy_site
#   2. Copy to the server:
#        sokmo-agent                            to /usr/sbin/sokmo-agent
#        examples/deploy_site                   to /usr/local/bin/sokmo-deploy-site
#        scripts/test-agent-php-sites.sh and scripts/test-authority.sh
#                                               beside this file (they are used here)
#   3. On the server:
#        sokmo-agent configure
#        ./test-agent-change-php.sh all      every check but the restart of the server, about 25 minutes
#        ./test-agent-change-php.sh values   memory, processes, uploads and the other values, about 8 minutes
#        ./test-agent-change-php.sh more     system commands, the hard memory limit and the other settings, about 6 minutes
#        ./test-agent-change-php.sh extensions   extensions for one site and not for the other, about 20 minutes
#        ./test-agent-change-php.sh usage    the numbers of what PHP used, about 5 minutes
#        ./test-agent-change-php.sh crash    leaves a site in the middle of a change and restarts the server
#        ./test-agent-change-php.sh after    once it is back: the site must be whole again. Then it cleans up.
#        ./test-agent-change-php.sh clean    removes what the checks made, also after a run that was cut off
#      On a server with Nginx, add `nginx` behind the word.
#
# Exit 0 and "Every check passed." is the proof. Keep the whole output: it has the longest waits.
set -Eeuo pipefail

here=$(cd "$(dirname "$0")" && pwd)
helpers=$here/test-agent-php-sites.sh
[[ -s $helpers ]] || { echo "Copy scripts/test-agent-php-sites.sh beside this file first." >&2; exit 1; }
# Everything before its own checks: check, same, has, fails, wait_for, spec, apply, deploy, load_start…
# shellcheck source=/dev/null
source <(sed '/^all() {$/,$d' "$helpers") "${2:-caddy}"
# The helpers look for their own folder, which is not one here.
here=$(cd "$(dirname "$0")" && pwd)

registry=/var/lib/sokmo/sites
no_soap=/etc/apt/preferences.d/sokmo-check
: "${agent:?}" "${units:?}" "${work:?}" "${artifacts:?}" "${deployer:?}"
failures=0
lost=''

# Both sites start on 8.4. Afterwards the agent's own record says it.
version_of() {
    local version=''
    if [[ -s $registry/$1.json ]]; then version=$(field php <"$registry/$1.json"); fi
    echo "${version:-8.4}"
}

# Changes

# What a change gives the site beside its version, as JSON.
settings=''
extensions=''
request() { # <id> <site> <version> [owner]
    printf '{"id":"%s","work":{"kind":"change_php","site":%s,"owner":"%s","version":"%s"%s%s,"health_path":"/up"},"limits":{"seconds":1800,"memory_mib":1024,"file_mib":1024}}' \
        "$1" "$2" "${4:-owner-$2}" "$3" "${settings:+,\"settings\":$settings}" \
        "${extensions:+,\"extensions\":$extensions}"
}
status() { "$agent" job status "$1" </dev/null | tr -d '\n'; }
running() { [[ $(status "$1" | field state) == running ]]; }
ended() { ! running "$1"; }
begin() { # <site> <version>: sets $id
    id=$(new_id)
    request "$id" "$1" "$2" "owner-$1" | "$agent" job start >/dev/null
}
change() { # <site> <version>: sets $answer
    begin "$1" "$2"
    wait_for 900 ended "$id" || true
    answer=$(status "$id")
    echo "       $answer"
}
changes_well() { change "$1" "$2" && [[ $(field state <<<"$answer") == succeeded ]]; }
refuses_at_once() { # <what> <text> <site> <version> [owner]
    local said
    said=$(request "$(new_id)" "$3" "$4" "${5:-owner-$3}" | "$agent" job start 2>&1 || true)
    check "$1" has "$said" "$2"
    has "$said" "$2" || echo "       $said"
}
until_step() { # <step>: false when the job ended before
    while running "$id"; do
        if [[ $(status "$id" | field step) == "$1" ]]; then return 0; fi
        sleep 0.03
    done
    return 1
}

# The state of a site

runs_on() { # <unit> <version>: its main process
    local pid
    pid=$(main_pid "$1")
    [[ $pid != 0 ]] && grep -qE "/php(-fpm)?$2\$" "/proc/$pid/maps"
}
no_trial() {
    ! systemctl is-active --quiet "$(name "$1")_trial.service" &&
        [[ ! -e /run/$(name "$1")_trial && ! -e /run/$(name "$1")_trial.conf ]]
}
whole() { # <site> <version>: record, files and processes agree, and nothing is left of a change
    local site
    site=$(name "$1")
    same "the record says $2" "$(version_of "$1")" "$2"
    check "the web unit starts $2" grep -q "php-fpm$2 " "$units/$site-web.service"
    check "the worker and the scheduler too" \
        test "$(grep -l "/php$2 " "$units/$site-worker@.service" "$units/$site-scheduler.service" | wc -l)" = 2
    check "the web server runs $2" wait_for 40 runs_on "$site-web.service" "$2"
    check "the worker runs $2" wait_for 60 runs_on "$site-worker@1.service" "$2"
    check "nothing is left of the trial" wait_for 20 no_trial "$1"
    check "nor of the change" test ! -e "$registry/$1.changing"
    check "the site answers" wait_for 30 up "$1"
    check "and another command works" unit "$1" restart workers
}

slowest_start() { # how long visitors wait, every 50 ms
    : >"$work/timing"
    while [[ -e $work/timing ]]; do
        get 1 /who -o /dev/null -w '%{time_total}\n' || true
        sleep 0.05
    done >"$work/times" 2>/dev/null &
}
slowest_stop() {
    rm -f "$work/timing"
    echo "       longest wait: $(sort -n "$work/times" | tail -1) s"
}
loaded() { slowest_start; load_start; sleep 1; }
unloaded() { sleep 1; slowest_stop; load_stop; }

# Releases

# Fails on 8.5, already in the trial.
breaks_on_85() {
    sed -i "2i if (PHP_VERSION_ID >= 80500) { http_response_code(500); exit; }" public/index.php
}
# Works in the trial and fails live. Only the trial has this folder.
breaks_live_on_85() {
    sed -i "2i if (PHP_VERSION_ID >= 80500 \&\& ! file_exists('/run/acme_trial')) { http_response_code(500); exit; }" \
        public/index.php
}
only_84() {
    cat >vendor/composer/platform_check.php <<'EOF'
<?php
if (PHP_VERSION_ID >= 80500) {
    throw new RuntimeException('Your Composer dependencies require a PHP version "< 8.5.0".');
}
EOF
}
in_live() { # <sed expression> <file>: edits the live release, as its user
    as 1 sed -i "$1" "$(base 1)/current/$2"
}

empty_server() { # comes before the trap, because the clean-up removes sites
    if compgen -G "$registry/*.json" >/dev/null; then
        echo "This server has sites. Use one you can throw away." >&2
        exit 1
    fi
    [[ -x $deployer ]] || { echo "Copy the deploy_site example to $deployer first." >&2; exit 1; }
}

set_up() {
    local version id
    mkdir -p "$work"
    echo "== PHP 8.4, and no other"
    same "8.4 is installed" "$(job install 8.4 | field state)" succeeded
    "$agent" php terminal 8.4 </dev/null
    for version in 8.3 8.5 8.6; do
        same "$version is not" "$(job remove "$version" | field state)" succeeded
    done
    before=$(left_behind)
    make_app
    serve_artifacts
    pack aaaaaaa
    for id in 1 2; do
        check "$(name "$id") is applied" apply "$id" 8.4
        if [[ $id == 1 ]]; then
            refuses_at_once "a site without a release is refused" "no live release" 1 8.5
        fi
        environment "$id" Proof >"$work/env"
        check "its environment is saved" engine write-env "$id" <"$work/env"
        check "$(name "$id") is deployed" deploy "$id" aaaaaaa
        check "$(name "$id") answers" wait_for 30 up "$id"
    done
    echo "       waiting for the end of the deploy's 40 seconds"
    sleep 41
}

# Ends a change at <step>, or after so many seconds. The site must be whole by itself.
killed() { # <step or seconds> <signal, or "stop">
    local version from
    from=$(version_of 1)
    if [[ $from == 8.4 ]]; then version=8.5; else version=8.4; fi
    echo "-- $2 at $1, from $from to $version"
    loaded
    begin 1 "$version"
    if [[ $1 =~ ^[0-9] ]]; then sleep "$1"; else until_step "$1" || echo "       it was faster"; fi
    case $2 in
    stop) "$agent" job stop "$id" </dev/null >/dev/null || true ;;
    *) systemctl kill --kill-whom=all --signal="$2" "sokmo-job-$id.service" 2>/dev/null || true ;;
    esac
    check "the job ends" wait_for 120 ended "$id"
    answer=$(status "$id")
    echo "       $answer"
    unloaded
    same "no request was lost" "$lost" 0
    version=$(version_of 1)
    if [[ $(field state <<<"$answer") == succeeded ]]; then
        check "it was done already" fails test "$version" = "$from"
    fi
    whole 1 "$version"
}

# Everything dies: the change, and the agent that would repair it.
abandoned() { # <step>
    begin 1 "$2"
    until_step "$1" || { echo "The change was too fast for this check." >&2; return 1; }
    mv "$agent" "$agent.away"
    systemctl kill --kill-whom=all --signal=KILL "sokmo-job-$id.service"
    sleep 2
    mv "$agent.away" "$agent"
    [[ -e $registry/1.changing ]]
}

all() {
    local id='' answer='' before='' pid step
    exec 3>&1
    empty_server
    trap clean EXIT
    set_up

    echo "== What is refused at once"
    refuses_at_once "the same version" "already runs PHP 8.4" 1 8.4
    refuses_at_once "a version that does not exist" "nvalid" 1 9.9
    refuses_at_once "an unknown site" "no such site" 7 8.5
    refuses_at_once "another owner" "no such site" 1 8.5 owner-2
    check "an apply does not change it" has "$(apply 1 8.5 || true)" "PHP 8.5 is not installed"
    same "nothing changed" "$(version_of 1)" 8.4
    check "and 8.5 was not installed" test ! -e /usr/sbin/php-fpm8.5

    echo "== The first change, with an install, under load"
    as 1 php8.4 -r 'sleep(1700);' &
    disown # so that waiting for the visitors does not wait for this
    loaded
    check "acme changes" changes_well 1 8.5
    unloaded
    same "no request was lost" "$lost" 0
    same "visitors get 8.5" "$(get 1 /who)" "aaaaaaa php8.5 https 127.0.0.1"
    whole 1 8.5
    check "the job counts the login's process on 8.4" grep -qE '"other":1' <<<"$answer"
    pkill -u acme -f 'sleep\(1700\)' || true
    rm -f "$(base 1)/shared/storage/logs/tick"
    check "the scheduler follows" wait_for 90 grep -q '^php8.5 ' "$(base 1)/shared/storage/logs/tick"
    whole 2 8.4
    check "an apply does not change the version" has "$(apply 1 8.4 || true)" "changes only with a job"

    echo "== Back and forth, six times under load"
    loaded
    for _ in 1 2 3; do
        check "to 8.4" changes_well 1 8.4
        check "to 8.5" changes_well 1 8.5
    done
    unloaded
    same "no request was lost" "$lost" 0
    whole 1 8.5

    echo "== The trial is closed"
    begin 1 8.4
    until_step trying || true
    check "it runs as the site" wait_for 5 sh -c "systemctl show -p User acme_trial.service | grep -qx User=acme"
    # Each may miss a trial that is already over, so this only prints.
    systemctl show -p NoNewPrivileges -p ProtectSystem -p MemoryMax -p BindsTo acme_trial.service | sed 's/^/       /'
    wait_for 120 ended "$id"
    whole 1 8.4

    echo "== Nothing overlaps"
    get 1 /job >/dev/null
    check "the worker is busy" wait_for 20 test -s "$(base 1)/shared/storage/logs/job"
    begin 1 8.5
    check "the change waits for the worker" until_step restarting_workers
    for answer in "unit 1 restart web" "site release 1 aaaaaaa check" "site remove 1"; do
        # shellcheck disable=SC2086
        check "'$answer' is refused" has "$("$agent" $answer </dev/null 2>&1 || true)" "is being changed"
    done
    check "so is an apply" has "$(apply 1 8.4 || true)" "is being changed"
    check "another site does not wait" timeout 3 "$agent" unit 2 restart web </dev/null
    check "its status can be read" timeout 3 "$agent" unit 1 is-active web </dev/null
    # It can take longer than the change. The site is looked at below.
    check "configure can run meanwhile" "$agent" configure
    check "the change ends" wait_for 120 ended "$id"
    whole 1 8.5
    pack bbbbbbb slow_migration
    deploy 1 bbbbbbb &
    pid=$!
    check "a deploy runs" wait_for 60 systemctl is-active --quiet acme-artisan.service
    refuses_at_once "a change is refused meanwhile" "is running. Try again" 1 8.4
    check "the deploy ends well" wait "$pid"
    refuses_at_once "and shortly after it, when it could still go back" "is running. Try again" 1 8.4
    sleep 41

    echo "== A rollback after a change"
    check "acme changes to 8.4" changes_well 1 8.4
    pack ccccccc only_84
    check "a release for 8.4 only is deployed" deploy 1 ccccccc
    sleep 41
    change 1 8.5
    same "it keeps the site on 8.4" "$(field problem <<<"$answer")" needs_newer_php
    check "a release for both is deployed" deploy 1 bbbbbbb
    sleep 41
    check "acme changes to 8.5" changes_well 1 8.5
    under_load "going back to the release for 8.4 is refused" fails rollback 1 ccccccc
    check "with the reason" has "$(tail -1 "$work/deploy.log")" "< 8.5.0"
    same "and the live one serves" "$(get 1 /who)" "bbbbbbb php8.5 https 127.0.0.1"
    under_load "going back to one from before the change works" rollback 1 aaaaaaa
    same "on the new version" "$(get 1 /who)" "aaaaaaa php8.5 https 127.0.0.1"
    sleep 41
    check "acme changes to 8.4" changes_well 1 8.4

    echo "== A missing extension"
    in_live 's/"require": {/&\n        "ext-acme": "*",/' composer.json
    loaded
    change 1 8.5
    unloaded
    same "no request was lost" "$lost" 0
    same "the change is refused" "$(field problem <<<"$answer")" missing_extensions
    check "and names it" has "$answer" '"missing":["acme"]'
    whole 1 8.4
    in_live '/"ext-acme"/d' composer.json

    echo "== A bad version, found by the trial"
    pack ddddddd breaks_on_85
    check "a release that fails on 8.5 is deployed" deploy 1 ddddddd
    sleep 41
    pid=$(main_pid acme-web.service)
    loaded
    change 1 8.5
    unloaded
    same "no request was lost" "$lost" 0
    same "the trial finds it" "$(field problem <<<"$answer")" trial_failed
    check "with the answer" has "$answer" '"health":500'
    same "the web server was not touched" "$(main_pid acme-web.service)" "$pid"
    whole 1 8.4

    echo "== A bad version, found after the change"
    pack eeeeeee breaks_live_on_85
    check "a release that fails only live is deployed" deploy 1 eeeeeee
    sleep 41
    loaded
    change 1 8.5
    unloaded
    echo "       $lost requests reached the bad version"
    same "the change is undone" "$(field problem <<<"$answer")" php_undone
    whole 1 8.4

    echo "== A site that is already broken"
    in_live '2i http_response_code(500); exit;' public/index.php
    # OPcache looks at a file again after 2 s, or only after a reload.
    unit 1 reload web
    sleep 3
    change 1 8.5
    same "is refused" "$(field problem <<<"$answer")" site_unhealthy
    in_live '2d' public/index.php
    unit 1 reload web
    check "a good release is deployed" deploy 1 bbbbbbb
    sleep 41
    whole 1 8.4

    echo "== Killed in the middle, under load"
    for step in checking trying changing restarting_workers; do
        killed "$step" KILL
        killed "$step" TERM
    done
    killed changing stop
    for _ in 1 2 3 4 5 6 7 8 9 10; do
        killed "$((RANDOM % 6)).$((RANDOM % 10))" KILL
    done

    echo "== Killed with everything that would repair it"
    if [[ $(version_of 1) == 8.5 ]]; then check "acme changes to 8.4" changes_well 1 8.4; fi
    get 1 /job >/dev/null
    check "a change is abandoned" abandoned restarting_workers 8.5
    same "PHP 8.5 cannot be removed now" "$(job remove 8.5 | field problem)" php_in_use
    check "the next command repairs the site" unit 1 restart web
    whole 1 8.4
    get 1 /job >/dev/null
    check "a change is abandoned" abandoned restarting_workers 8.5
    check "a new agent repairs it" "$agent" configure
    whole 1 8.4
    get 1 /job >/dev/null
    check "a change is abandoned" abandoned restarting_workers 8.5
    check "the unit that runs at a start repairs it" systemctl start sokmo-php-repair.service
    whole 1 8.4

    echo "== Removal in the middle"
    get 1 /job >/dev/null
    check "a change is abandoned" abandoned restarting_workers 8.5
    check "acme is removed" remove 1
    check "blog still answers" up 2
    check "blog is removed" remove 2
    stop_artifacts
    same "8.5 can go now" "$(job remove 8.5 | field state)" succeeded
    same "nothing is left" "$(left_behind)" "$before"
    result
}

# What PHP says about itself, and what it got of an upload.
shows_values() {
    sed -i "2i if (str_starts_with(\$_SERVER['REQUEST_URI'], '/values')) { echo implode(' ', array_map('ini_get', ['memory_limit', 'max_execution_time', 'max_input_vars', 'upload_max_filesize'])), isset(\$_FILES['file']) ? ' got '.\$_FILES['file']['size'] : ''; exit; }" \
        public/index.php
}
# Its health page needs 100 MB.
hungry() {
    shows_values
    sed -i "2i if (\$_SERVER['REQUEST_URI'] === '/up') { \$much = str_repeat('x', 100 << 20); }" public/index.php
}
# The same, but the trial does not notice.
hungry_live() {
    hungry
    sed -i "s|=== '/up')|=== '/up' \&\& ! file_exists('/run/acme_trial'))|" public/index.php
}
values_of() { get "$1" /values; }
sends() { # <megabytes>: what the site says to an upload of this size
    truncate -s "$1M" "$work/upload"
    get 1 /values -F "file=@$work/upload" -o "$work/answer" -w '%{http_code}' || true
}
gives() { # <settings> [version]: sets $answer
    settings=$1
    change 1 "${2:-$(version_of 1)}"
    settings=''
}
gives_well() { gives "$@" && [[ $(field state <<<"$answer") == succeeded ]]; }
in_record() { grep -q "$1" "$registry/1.json"; }

values() {
    local id='' answer='' before='' pid step usual chosen all
    exec 3>&1
    empty_server
    trap clean EXIT
    set_up
    pack fffffff shows_values
    check "a release that shows its values is deployed" deploy 1 fffffff
    sleep 41
    usual="128M 30 1000 64M"
    chosen="256M 60 5000 100M"
    all='{"memory":256,"processes":6,"start":"needed","upload":100,"seconds":60,"fields":5000}'
    same "it starts with the defaults" "$(values_of 1)" "$usual"
    same "an upload of 60 MB arrives" "$(sends 60) $(<"$work/answer")" "200 $usual got 62914560"
    same "one of 90 MB does not" "$(sends 90)" 413

    echo "== What is refused at once"
    settings='{}'
    refuses_at_once "the same values" "already runs PHP 8.4 with these settings" 1 8.4
    for settings in '{"memory":31}' '{"processes":65}' '{"upload":0}' '{"seconds":4}' '{"fields":99}' \
        '{"memory":"128M\nuser=root"}' '{"open_basedir":"/"}'; do
        refuses_at_once "$settings" "nvalid" 1 8.4
    done
    settings=''
    same "nothing changed" "$(values_of 1)" "$usual"

    echo "== Other values, under load"
    pid=$(main_pid acme-worker@1.service)
    loaded
    check "acme gets them" gives_well "$all"
    unloaded
    same "no request was lost" "$lost" 0
    same "PHP has them" "$(values_of 1)" "$chosen"
    same "the worker went on" "$(main_pid acme-worker@1.service)" "$pid"
    same "an upload of 90 MB arrives now" "$(sends 90) $(<"$work/answer")" "200 $chosen got 94371840"
    same "one of 120 MB does not" "$(sends 120)" 413
    same "blog keeps the defaults" "$(get 2 /who)" "aaaaaaa php8.4 https 127.0.0.1"
    check "the agent tells the panel" has "$("$agent" php status </dev/null | tr -d '\n')" '"settings":[{"site":1,'
    whole 1 8.4

    echo "== Back and forth, six times under load"
    loaded
    for _ in 1 2 3; do
        check "to the defaults" gives_well '{}'
        check "to other values" gives_well "$all"
    done
    unloaded
    same "no request was lost" "$lost" 0
    whole 1 8.4

    echo "== They stay"
    check "acme changes to 8.5" changes_well 1 8.5
    same "with a new version" "$(values_of 1)" "$chosen"
    check "a release is deployed" deploy 1 fffffff
    same "with a deploy" "$(values_of 1)" "$chosen"
    sleep 41
    check "and a version and values change together" gives_well '{"memory":192}' 8.4
    same "PHP has both" "$(values_of 1)" "192M 30 1000 64M"
    check "a new agent" "$agent" configure
    same "with a new agent" "$(values_of 1)" "192M 30 1000 64M"
    whole 1 8.4

    echo "== Values that do not work, found by the trial"
    pack 1111111 hungry
    check "a release that needs 100 MB is deployed" deploy 1 1111111
    sleep 41
    pid=$(main_pid acme-web.service)
    loaded
    gives '{"memory":64,"upload":100}'
    unloaded
    same "no request was lost" "$lost" 0
    same "the trial finds it" "$(field problem <<<"$answer")" trial_failed
    same "nothing changed" "$(values_of 1) $(sends 90)" "192M 30 1000 64M 413"
    same "PHP was not touched" "$(main_pid acme-web.service)" "$pid"
    whole 1 8.4

    echo "== Values that do not work, found after the change"
    pack 2222222 hungry_live
    check "a release that fails only live is deployed" deploy 1 2222222
    sleep 41
    gives '{"memory":64,"upload":100}'
    same "the change is undone" "$(field problem <<<"$answer")" php_undone
    same "with the old values, also in the web server" "$(values_of 1) $(sends 90)" "192M 30 1000 64M 413"
    whole 1 8.4

    echo "== Killed in the middle, under load"
    check "a good release is deployed" deploy 1 fffffff
    sleep 41
    for step in trying changing changing 0.2 0.6 1.0 1.4 1.8; do
        if [[ $(values_of 1) == "$chosen" ]]; then settings='{}'; else settings=$all; fi
        echo "-- at $step, to $settings"
        loaded
        begin 1 8.4
        settings=''
        if [[ $step =~ ^[0-9] ]]; then sleep "$step"; else until_step "$step" || echo "       it was faster"; fi
        systemctl kill --kill-whom=all --signal=KILL "sokmo-job-$id.service" 2>/dev/null || true
        check "the job ends" wait_for 120 ended "$id"
        echo "       $(status "$id")"
        unloaded
        same "no request was lost" "$lost" 0
        if in_record '"memory":256'; then
            same "PHP has what the record says" "$(values_of 1) $(sends 90)" "$chosen 200"
        else
            check "PHP has what the record says" fails test "$(values_of 1) $(sends 90)" = "$chosen 200"
            same "and so has the web server" "$(sends 90)" 413
        fi
        whole 1 8.4
    done

    # A site with the defaults already would refuse.
    if in_record '"memory":'; then check "back to the defaults" gives_well '{}'; fi
    same "PHP has them" "$(values_of 1) $(sends 90)" "$usual 413"
    check "acme is removed" remove 1
    check "blog is removed" remove 2
    stop_artifacts
    job remove 8.5 >/dev/null
    same "nothing is left" "$(left_behind)" "$before"
    result
}

# What a page can do, and what PHP says about the settings that few apps need.
powers() {
    local page
    # shellcheck disable=SC2016
    page='if (str_starts_with($_SERVER["REQUEST_URI"], "/more/")) {
        [, , $what, $much] = explode("/", $_SERVER["REQUEST_URI"]);
        if ($what === "command") { echo exec("echo it ran"); }
        if ($what === "memory") { @ini_set("memory_limit", $much); echo ini_get("memory_limit"); }
        if ($what === "take") { @ini_set("memory_limit", "2G"); $x = str_repeat("x", $much << 20); echo "done"; }
        if ($what === "wait") { sleep($much); echo "done"; }
        if ($what === "files") { echo count($_FILES); }
        if ($what === "all") { echo implode(" ", array_map("ini_get", ["default_socket_timeout", "max_file_uploads",
            "output_buffering", "pcre.backtrack_limit", "allow_url_fopen", "zend.exception_ignore_args"])); }
        exit; }'
    { head -n 1 public/index.php; echo "$page"; tail -n +2 public/index.php; } >"$work/index" && cat "$work/index" >public/index.php
}
# Its health page starts a program.
needs_a_command() {
    powers
    sed -i "2i if (\$_SERVER['REQUEST_URI'] === '/up') { exec('true'); }" public/index.php
}
got_files() { # <how many>: how many of them arrive
    local each files=()
    echo x >"$work/upload"
    for ((each = 0; each < $1; each++)); do files+=(-F "f$each=@$work/upload"); done
    get 1 /more/files/0 "${files[@]}"
}

more() {
    local id='' answer='' before='' usual chosen all pid
    exec 3>&1
    empty_server
    trap clean EXIT
    set_up
    pack abababa powers
    check "a release with pages that try things is deployed" deploy 1 abababa
    sleep 41
    usual="60 20 4096 1000000 1 1"
    chosen="90 40 0 5000000 0 0"
    all='{"block_commands":true,"more":{"default_socket_timeout":90,"max_file_uploads":40,"output_buffering":0,"pcre.backtrack_limit":5000000,"allow_url_fopen":0,"zend.exception_ignore_args":0,"pm.max_requests":500,"request_terminate_timeout":30}}'
    same "the defaults are the ones on the page" "$(get 1 /more/all/0)" "$usual"
    same "a page can start a program" "$(get 1 /more/command/0)" "it ran"
    same "20 of 30 files arrive" "$(got_files 30)" 20

    echo "== What is refused at once"
    for settings in '{"max_memory":64}' '{"max_memory":5000}' '{"more":{"error_log":1}}' '{"more":{"max_file_uploads":501}}' \
        '{"more":{"max_file_uploads":"9\nuser=root"}}' '{"block_commands":"exec"}'; do
        refuses_at_once "$settings" "nvalid" 1 8.4
    done
    settings=''

    echo "== Commands and the other settings, under load"
    pid=$(main_pid acme-worker@1.service)
    loaded
    check "acme gets them" gives_well "$all"
    unloaded
    same "no request was lost" "$lost" 0
    same "PHP has them" "$(get 1 /more/all/0)" "$chosen"
    same "30 files arrive" "$(got_files 30)" 30
    check "the pool file has the number of requests" grep -qx 'pm.max_requests = 500' "$units/acme-web.conf"
    same "a page can start no program" "$(code 1 /more/command/0)" 500
    same "the terminal can" "$(as 1 php8.4 -r 'echo exec("echo it ran");')" "it ran"
    same "the worker went on" "$(main_pid acme-worker@1.service)" "$pid"
    check "a page that waits too long is ended" test "$(code 1 /more/wait/60 -m 55)" -ge 500
    same "blog can still start one" "$(grep -c disable_functions "$units/blog-web.conf" || true)" 0
    whole 1 8.4

    echo "== Memory for background work"
    # What PHP says in the environment of the worker that runs now, also as the child of another PHP.
    job_memory() {
        local own
        mapfile -t own < <(tr '\0' '\n' <"/proc/$(main_pid acme-worker@1.service)/environ" |
            grep -E '^(PHP_INI_SCAN_DIR|SOKMO_JOB_MEMORY)=')
        env "${own[@]}" php8.4 -r 'passthru(PHP_BINARY . " -r \"echo ini_get(\\\"memory_limit\\\");\"");'
    }
    same "a worker has no limit" "$(job_memory)" -1
    pid=$(main_pid acme-web.service)
    check "acme gets one" gives_well '{"job_memory":256}'
    same "a worker has it" "$(job_memory)" 256M
    check "so has the scheduler" grep -qx 'Environment=SOKMO_JOB_MEMORY=256M' "$units/acme-scheduler.service"
    same "the web pages went on" "$(main_pid acme-web.service)" "$pid"
    same "the terminal has none" "$(as 1 php8.4 -r 'echo ini_get("memory_limit");')" -1
    whole 1 8.4

    echo "== A site that needs a command, found by the trial"
    check "back to the defaults" gives_well '{}'
    pack cdcdcdc needs_a_command
    check "a release that starts a program is deployed" deploy 1 cdcdcdc
    sleep 41
    pid=$(main_pid acme-web.service)
    loaded
    gives '{"block_commands":true}'
    unloaded
    same "no request was lost" "$lost" 0
    same "the trial finds it" "$(field problem <<<"$answer")" trial_failed
    same "PHP was not touched" "$(main_pid acme-web.service)" "$pid"
    same "a page can still start a program" "$(get 1 /more/command/0)" "it ran"
    whole 1 8.4

    echo "== The hard limit for memory"
    check "a good release is deployed" deploy 1 abababa
    sleep 41
    same "without it a page takes what it wants" "$(get 1 /more/take/300)" "done"
    check "it is stored on 8.4" gives_well '{"max_memory":256}'
    check "but not written there" fails grep -q max_memory_limit "$units/acme-web.conf"
    same "so a page still takes it" "$(get 1 /more/take/300)" "done"
    check "acme changes to 8.5" changes_well 1 8.5
    check "now it is written" grep -qx 'php_value\[max_memory_limit\] = 256M' "$units/acme-web.conf"
    # The first request of a process and a later one: the limit for one request must not move.
    for _ in 1 2 3; do same "a page that asks for nothing has 128 MB" "$(get 1 /more/memory/128M)" 128M; done
    same "a page gets 256 MB" "$(get 1 /more/memory/256M)" 256M
    same "one that asks for 512 MB gets 256 MB" "$(get 1 /more/memory/512M)" 256M
    same "and so does one that asks for all there is" "$(get 1 /more/memory/-1)" 256M
    same "300 MB fail" "$(code 1 /more/take/300)" 500
    whole 1 8.5

    echo "== All back"
    check "to the defaults" gives_well '{}' 8.4
    same "PHP has them" "$(get 1 /more/all/0) $(got_files 30) $(get 1 /more/command/0)" "$usual 20 it ran"
    same "a page takes what it wants" "$(get 1 /more/take/300)" "done"
    check "nothing is left in the pool file" fails grep -q 'Chosen on the PHP page' "$units/acme-web.conf"
    whole 1 8.4
    check "acme is removed" remove 1
    check "blog is removed" remove 2
    stop_artifacts
    job remove 8.5 >/dev/null
    same "nothing is left" "$(left_behind)" "$before"
    result
}

# Extensions

installed() { [[ $(dpkg-query -W -f '${db:Status-Status}' "$1" 2>/dev/null) == installed ]]; }
gone() { ! installed "$1"; }
apt_get() { DEBIAN_FRONTEND=noninteractive apt-get -y -o DPkg::Lock::Timeout=120 "$@"; }
gets() { # <site> <names, with commas> [minutes] [version]: sets $answer
    local names=${2//,/'","'}
    extensions="{\"on\":[${2:+\"$names\"}]${3:+,\"minutes\":$3}}"
    change "$1" "${4:-$(version_of "$1")}"
    extensions=''
}
gets_well() { gets "$@" && [[ $(field state <<<"$answer") == succeeded ]]; }
loads() { # <unit> <extension>: its main process has it
    local pid
    pid=$(main_pid "$1")
    [[ $pid != 0 ]] && grep -q "/$2\.so" "/proc/$pid/maps"
}
again() { # <site> <names that it has, with commas> <one to try again>: sets $answer
    local names=${2//,/'","'}
    extensions="{\"on\":[\"$names\"],\"again\":[\"$3\"]}"
    change "$1" "$(version_of "$1")"
    extensions=''
}
again_well() { again "$@" && [[ $(field state <<<"$answer") == succeeded ]]; }
# PHP starts without it from now on. The running processes keep the old file.
damage() { # <module>
    mv "$1" "$1.away"
    echo damaged >"$1"
    rm "$1.away"
}
modules_of() { as "$1" sh -c "cd '$(base "$1")' && php -m"; }
# The last command of a deploy keeps the site for it a little longer.
deploy_over() { [[ ! -s "$registry/$1.deploying" || $(<"$registry/$1.deploying") -le $(date +%s) ]]; }
in_terminal() { grep -qix "$2" <<<"$(modules_of "$1")"; }
has_extension() { # <site> <extension>
    local site
    site=$(name "$1")
    check "the web pages of $site have $2" wait_for 40 loads "$site-web.service" "$2"
    check "its worker too" wait_for 60 loads "$site-worker@1.service" "$2"
    check "its terminal too" in_terminal "$1" "$2"
    same "its three units name the folder" \
        "$(grep -l 'PHP_INI_SCAN_DIR=:/etc/sokmo-php.d/' "$units/$site"-{web,worker@,scheduler}.service | wc -l)" 3
}
lacks_extension() { # <site> <extension>
    local site
    site=$(name "$1")
    check "the web pages of $site have no $2" wait_for 40 fails loads "$site-web.service" "$2"
    check "nor its worker" wait_for 60 fails loads "$site-worker@1.service" "$2"
    check "nor its terminal" fails in_terminal "$1" "$2"
}
# No command of a deploy works without it.
needs_imagick() {
    sed -i "0,/^<?php/s//<?php if (! extension_loaded('imagick')) { fwrite(STDERR, 'no imagick'); exit(1); }/" artisan
}
# Its health page answers only with it.
page_needs_gmp() {
    sed -i "2i if (\$_SERVER['REQUEST_URI'] === '/up' \&\& ! extension_loaded('gmp')) { http_response_code(500); exit; }" \
        public/index.php
}

extensions() {
    local id='' answer='' before='' pid step module until state=/var/lib/sokmo/php-extensions.json
    exec 3>&1
    empty_server
    trap clean EXIT
    set_up

    echo "== What is refused at once"
    for extensions in '{"on":["acme"]}' '{"on":["swoole"]}' '{"on":["imagick -o x"]}'; do
        refuses_at_once "$extensions" "nvalid" 1 8.4
    done
    extensions='{"on":["memcached"]}'
    refuses_at_once "one without what it needs" "memcached needs msgpack" 1 8.4
    extensions='{"on":["xdebug"],"minutes":1}'
    refuses_at_once "Xdebug for a minute" "5 minutes to 24 hours" 1 8.4
    extensions='{"on":["xdebug"]}'
    refuses_at_once "Xdebug without a time" "need a time" 1 8.4
    extensions='{"on":[]}'
    refuses_at_once "nothing new" "already runs PHP 8.4" 1 8.4
    extensions=''
    check "no package was installed" gone php8.4-imagick

    echo "== One site gets imagick, under load"
    pid=$(main_pid blog-web.service)
    loaded
    check "acme gets it" gets_well 1 imagick
    unloaded
    same "no request was lost" "$lost" 0
    has_extension 1 imagick
    lacks_extension 2 imagick
    same "the PHP of blog was not touched" "$(main_pid blog-web.service)" "$pid"
    check "it is off for the rest of the server" fails compgen -G '/etc/php/8.4/*/conf.d/*imagick.ini'
    answer=$("$agent" php status </dev/null | tr -d '\n')
    check "the agent tells the panel" has "$answer" '"site_extensions":[{"site":1,"on":["imagick"]'
    whole 1 8.4
    pack abcabca needs_imagick
    check "the commands of a deploy have it" deploy 1 abcabca
    check "and those of blog do not" fails deploy 2 abcabca
    has_extension 1 imagick
    sleep 41

    echo "== On and off, six times under load"
    loaded
    for _ in 1 2 3; do
        check "with soap" gets_well 1 imagick,soap
        check "without soap" gets_well 1 imagick
    done
    unloaded
    same "no request was lost" "$lost" 0
    lacks_extension 1 soap
    whole 1 8.4

    echo "== One that does not load"
    apt_get install php8.4-gmp >/dev/null
    phpdismod -v 8.4 -s ALL gmp
    module=$(php8.4 -r 'echo ini_get("extension_dir");')/gmp.so
    mv "$module" "$module.away"
    pid=$(main_pid acme-web.service)
    loaded
    gets 1 imagick,gmp
    unloaded
    same "no request was lost" "$lost" 0
    same "the trial finds it" "$(field problem <<<"$answer")" extensions_not_loaded
    check "and names it" has "$answer" '"missing":["gmp"]'
    same "PHP was not touched" "$(main_pid acme-web.service)" "$pid"
    has_extension 1 imagick
    whole 1 8.4
    mv "$module.away" "$module"
    check "once it is whole, acme gets it" gets_well 1 imagick,gmp
    has_extension 1 gmp

    echo "== One that PHP no longer loads comes back"
    damage "$module"
    check "acme restarts" "$agent" unit 1 restart web </dev/null
    check "without it" wait_for 40 fails loads acme-web.service gmp
    loaded
    check "one more try repairs it" again_well 1 imagick,gmp gmp
    unloaded
    same "no request was lost" "$lost" 0
    has_extension 1 gmp
    has_extension 1 imagick
    lacks_extension 2 gmp
    check "it is off for the rest of the server" fails compgen -G '/etc/php/8.4/*/conf.d/*gmp.ini'
    whole 1 8.4

    echo "== Also when the site does not answer without it"
    pack efefefe page_needs_gmp
    check "a release whose health page needs it" deploy 1 efefefe
    sleep 41
    damage "$module"
    check "acme restarts" "$agent" unit 1 restart web </dev/null
    check "its health page fails" wait_for 40 fails up 1
    gets 1 imagick,gmp,soap
    same "another change is refused" "$(field problem <<<"$answer")" site_unhealthy
    loaded
    check "one more try brings the site back" again_well 1 imagick,gmp gmp
    unloaded
    same "no request was lost" "$lost" 0
    has_extension 1 gmp
    whole 1 8.4

    echo "== When the newest package does not load either"
    damage "$module"
    # From here on apt puts the good file beside it.
    dpkg-divert --quiet --local --no-rename --divert "$module.good" --add "$module"
    check "acme restarts" "$agent" unit 1 restart web </dev/null
    check "its health page fails" wait_for 40 fails up 1
    pid=$(main_pid acme-web.service)
    loaded
    again 1 imagick,gmp gmp
    unloaded
    same "no request was lost" "$lost" 0
    same "the trial finds it" "$(field problem <<<"$answer")" extensions_not_loaded
    check "and names it" has "$answer" '"missing":["gmp"]'
    same "PHP was not touched" "$(main_pid acme-web.service)" "$pid"
    check "it is held back" in_record '"php_extensions_held":\["gmp"\]'
    check "and stays the choice of the site" in_record '"php_extensions":\[[^]]*"gmp"'
    has_extension 1 imagick
    rm "$module"
    dpkg-divert --quiet --local --no-rename --remove "$module"
    rm "$module.good"

    echo "== When the site has another problem too"
    in_live "2i if (\$_SERVER['REQUEST_URI'] === '/up') { http_response_code(503); exit; }" public/index.php
    unit 1 reload web
    sleep 3
    check "its health page fails" wait_for 40 fails up 1
    loaded
    check "gmp comes back all the same" again_well 1 imagick,gmp gmp
    unloaded
    same "no request was lost" "$lost" 0
    check "the web pages have it" wait_for 40 loads acme-web.service gmp
    check "nothing is held back" fails in_record php_extensions_held
    same "the page answers as before" "$(code 1 /up)" 503
    check "a good release is deployed" deploy 1 abcabca
    sleep 41
    whole 1 8.4

    echo "== Killed in the middle, under load"
    for step in checking trying changing restarting_workers 0.3 1.1 2.3 4; do
        if in_record '"gmp"'; then extensions='{"on":["imagick"]}'; else extensions='{"on":["imagick","gmp"]}'; fi
        echo "-- at $step, to $extensions"
        loaded
        begin 1 8.4
        extensions=''
        if [[ $step =~ ^[0-9] ]]; then sleep "$step"; else until_step "$step" || echo "       it was faster"; fi
        systemctl kill --kill-whom=all --signal=KILL "sokmo-job-$id.service" 2>/dev/null || true
        check "the job ends" wait_for 120 ended "$id"
        echo "       $(status "$id")"
        unloaded
        same "no request was lost" "$lost" 0
        whole 1 8.4
        if in_record '"gmp"'; then has_extension 1 gmp; else lacks_extension 1 gmp; fi
    done

    echo "== A version that lacks one"
    check "acme has imagick and soap" gets_well 1 imagick,soap
    same "8.5 is installed" "$(job install 8.5 | field state)" succeeded
    # Not by changing apt's lists: the agent refreshes them when it misses a package. apt still knows the
    # name, so the job itself finds out, before it touches the site.
    printf 'Package: php8.5-soap\nPin: version *\nPin-Priority: -1\n' >"$no_soap"
    loaded
    change 1 8.5
    unloaded
    same "no request was lost" "$lost" 0
    same "the change to 8.5 is refused" "$(field problem <<<"$answer")" extensions_unavailable
    check "and names what is missing" has "$answer" '"missing":["soap"]'
    whole 1 8.4
    rm "$no_soap"
    loaded
    check "with both there, acme changes" changes_well 1 8.5
    unloaded
    same "no request was lost" "$lost" 0
    has_extension 1 imagick
    has_extension 1 soap
    whole 1 8.5

    echo "== Packages go with the last site"
    check "blog gets soap on 8.4" gets_well 2 soap
    check "imagick for 8.4 goes" wait_for 150 gone php8.4-imagick
    check "soap for 8.4 stays for blog" installed php8.4-soap
    check "what a person installed stays" installed php8.4-gmp
    pack abcabcb
    check "a release that does without imagick" deploy 1 abcabcb
    check "that deploy is over" wait_for 180 deploy_over 1
    check "acme goes back to 8.4 with soap only" gets_well 1 soap '' 8.4
    check "both go for 8.5" wait_for 150 gone php8.5-soap
    check "imagick too" gone php8.5-imagick
    check "blog gives soap back" gets_well 2 ''
    sleep 75
    check "it stays for acme" installed php8.4-soap
    has_extension 1 soap

    echo "== Xdebug ends by itself, under load"
    check "acme gets it for 5 minutes" gets_well 1 soap,xdebug 5
    has_extension 1 xdebug
    pid=$(main_pid acme-web.service)
    until=$(field php_extensions_until <"$registry/1.json")
    check "it gets an hour" gets_well 1 soap,xdebug 60
    check "which ends later" test "$(field php_extensions_until <"$registry/1.json")" -gt "$((until + 3000))"
    same "and PHP was not touched" "$(main_pid acme-web.service)" "$pid"
    check "the timer is on after a restart of the server" systemctl is-enabled --quiet sokmo-php-extensions.timer
    loaded
    sed -i 's/"php_extensions_until":[0-9]*/"php_extensions_until":1/' "$registry/1.json"
    check "it goes" wait_for 120 fails loads acme-web.service xdebug
    unloaded
    same "no request was lost" "$lost" 0
    lacks_extension 1 xdebug
    has_extension 1 soap
    whole 1 8.4

    echo "== Before the first deploy"
    check "blog is removed" remove 2
    check "and comes back" apply 2 8.4
    check "it gets imagick" gets_well 2 imagick
    environment 2 Proof >"$work/env"
    check "its environment is saved" engine write-env 2 <"$work/env"
    check "a release that needs it is deployed" deploy 2 abcabca
    has_extension 2 imagick

    echo "== All away"
    check "acme is removed" remove 1
    check "blog is removed" remove 2
    stop_artifacts
    check "the agent has nothing to look after" wait_for 150 test ! -e "$state"
    for module in imagick soap xdebug; do check "$module is gone" gone "php8.4-$module"; done
    check "no folder is left" test ! -e /etc/sokmo-php.d
    check "the timer rests" fails systemctl is-active --quiet sokmo-php-extensions.timer
    apt_get purge php8.4-gmp >/dev/null
    job remove 8.5 >/dev/null
    same "nothing is left" "$(left_behind)" "$before"
    result
}

result() {
    echo
    if ((failures)); then
        echo "$failures checks failed."
        exit 1
    fi
    echo "Every check passed."
}

# Pages with a known cost.
costs() {
    local page
    # shellcheck disable=SC2016
    page='if (str_starts_with($_SERVER["REQUEST_URI"], "/cost/")) {
        [, , $what, $much] = explode("/", $_SERVER["REQUEST_URI"]);
        if ($what === "memory") { $x = str_repeat("x", $much << 20); }
        if ($what === "work") { $end = hrtime(true) + $much * 1e6; while (hrtime(true) < $end) {} }
        if ($what === "wait") { usleep($much * 1000); }
        echo "done"; exit; }'
    { head -n 1 public/index.php; echo "$page"; tail -n +2 public/index.php; } >"$work/index" && cat "$work/index" >public/index.php
}
# The journal is read up to the last whole second.
counted() { sleep 1.1; "$agent" php usage </dev/null >"$work/usage"; }
used() { # <site> <name> [name]: one number of the last count
    python3 -c 'import json,sys
site = next(s for s in json.load(open(sys.argv[1])) if s["site"] == int(sys.argv[2]))
for key in sys.argv[3:]: site = (site or {}).get(key)
print("none" if site is None else site)' "$work/usage" "$@"
}
between() {
    if [[ $1 != none ]] && (($1 >= $2 && $1 <= $3)); then return 0; fi
    echo "       $1 is not between $2 and $3" >&3
    return 1
}

usage() {
    local id='' answer='' before='' settings='' requests log=/run/acme-web/requests.log MiB=1048576
    exec 3>&1
    empty_server
    trap clean EXIT
    # Forgets what an earlier run counted for the same two sites. The service does not start without sites.
    rm -f /var/lib/sokmo/php-usage.json
    set_up
    pack ccccccc costs
    check "a release with pages of a known cost is deployed" deploy 1 ccccccc
    same "a page works" "$(get 1 /cost/memory/1)" "done"
    check "the timer waits" systemctl is-active --quiet sokmo-php-usage.timer

    echo "== What each request used"
    counted
    requests=$(used 1 requests)
    for _ in 1 2 3 4 5 6 7 8 9 10; do get 1 /cost/memory/1 >/dev/null; done
    get 1 /cost/memory/60 >/dev/null
    get 1 /cost/work/700 >/dev/null
    get 1 /cost/wait/1500 >/dev/null
    truncate -s 5M "$work/upload"
    get 1 /cost/memory/1 -F "file=@$work/upload" >/dev/null
    check "a line has no address and no name" fails grep -qE 'cost|127\.0|acme|/' "$log"
    check "each has four numbers" fails grep -vqE '^[0-9.]+ [0-9.]+ [0-9]+ [0-9]+$' "$log"
    check "nobody else reads them" test "$(stat -c %a "$log" | cut -c3)" = 0
    systemctl start sokmo-php-usage.service
    same "the timer empties the file" "$(stat -c %s "$log")" 0
    counted
    same "every request counts once" "$(($(used 1 requests) - requests))" 14
    check "60 MB of memory" between "$(used 1 memory most)" $((60 * MiB)) $((66 * MiB))
    check "5 MB of upload" between "$(used 1 upload most)" $((5 * MiB)) $((5 * MiB + 1000))
    check "0.7 s of work" between "$(used 1 work most)" 500 1100
    check "1.5 s for the slowest" between "$(used 1 slowest most)" 1500 2200
    same "blog has its own numbers" "$(used 2 upload)" none
    counted
    same "counting again adds nothing" "$(($(used 1 requests) - requests))" 14

    echo "== Limits"
    same "nothing ran into one" "$(used 1 out_of_memory)$(used 1 out_of_time)$(used 1 full)$(used 1 too_many_fields)" nonenonenonenone
    check "too much memory fails" test "$(code 1 /cost/memory/200)" != 200
    code 1 /cost/memory/300 >/dev/null
    get 1 /cost/memory/1 -d "$(seq -f 'f%g=1' -s '&' 1200)" >/dev/null
    counted
    same "two needed more memory" "$(used 1 out_of_memory count)" 2
    same "one form lost fields" "$(used 1 too_many_fields count)" 1
    same "blog had none" "$(used 2 out_of_memory)" none

    echo "== All busy, with 2 processes and 5 s"
    # A change waits for the last commands of a deploy.
    sleep 41
    check "acme gets the values" gives_well '{"processes":2,"seconds":5}'
    counted
    same "the numbers are still there" "$(used 1 out_of_memory count)" 2
    for _ in 1 2 3 4 5 6; do get 1 /cost/wait/1500 >/dev/null & done
    wait
    code 1 /cost/work/8000 >/dev/null
    counted
    check "it says that both were busy" between "$(used 1 full count)" 1 2
    same "and how many that is" "$(used 1 busy most)" 2
    same "one took too long" "$(used 1 out_of_time count)" 1
    same "2 run now" "$(used 1 running)" 2
    counted
    same "no limit counts twice" "$(used 1 out_of_memory count) $(used 1 out_of_time count)" "2 1"

    echo "== The same with processes that start when needed"
    sleep 41
    before=$(used 1 full count)
    check "acme gets the values" gives_well '{"processes":2,"seconds":5,"start":"needed"}'
    for _ in 1 2 3 4 5 6; do get 1 /cost/wait/2500 >/dev/null & done
    wait
    counted
    check "it says it again" test "$(used 1 full count)" -gt "$before"

    echo "== A site that writes something else there"
    as 1 rm -f "$log"
    as 1 ln -s /etc/passwd "$log"
    before=$(sha256sum /etc/passwd)
    counted || true
    same "a link is not followed" "$(sha256sum /etc/passwd)" "$before"
    same "the other site still counts" "$(used 2 site)" 2
    as 1 rm -f "$log"

    echo "== Away with the site"
    remove 1
    counted
    same "only blog is left" "$(python3 -c 'import json,sys; print([s["site"] for s in json.load(open(sys.argv[1]))])' "$work/usage")" "[2]"
    check "also in the file" fails grep -q '"1":{"run"' /var/lib/sokmo/php-usage.json
    result
}

crash() {
    local id='' answer='' before=''
    exec 3>&1
    empty_server
    set_up
    printf '%s\n' "$before" >/root/sokmo-proof.before
    check "the repair waits for the next start" systemctl is-enabled --quiet sokmo-php-repair.service
    pack fffffff shows_values
    check "a release that shows its values is deployed" deploy 1 fffffff
    sleep 41
    check "acme gets values of its own" gives_well '{"memory":192,"seconds":60}'
    check "acme changes to 8.5" changes_well 1 8.5
    check "and back" changes_well 1 8.4
    check "blog gets Xdebug for 5 minutes" gets_well 2 xdebug 5
    get 1 /job >/dev/null
    check "a change is abandoned" abandoned restarting_workers 8.5
    result
    echo "The server restarts now. Then run: $0 after"
    # As hard as a power loss, but with the files on the disk.
    sync
    echo b >/proc/sysrq-trigger
}

after() {
    local id='' answer='' before
    exec 3>&1
    before=$(</root/sokmo-proof.before)
    check "the repair ran" wait_for 120 sh -c \
        "journalctl -b -u sokmo-php-repair.service --no-pager | grep -q 'Finished\|Deactivated'"
    whole 1 8.4
    whole 2 8.4
    same "acme still has its values" "$(values_of 1)" "192M 60 1000 64M"
    check "the time of Xdebug ends" wait_for 480 fails loads blog-web.service xdebug
    lacks_extension 2 xdebug
    check "and its package goes" wait_for 150 test ! -e /var/lib/sokmo/php-extensions.json
    check "acme can change again" changes_well 1 8.5
    whole 1 8.5
    remove 1
    remove 2
    stop_artifacts
    same "8.5 can go now" "$(job remove 8.5 | field state)" succeeded
    same "nothing is left" "$(left_behind)" "$before"
    clean
    rm -f /root/sokmo-proof.before
    result
}

case "${1:-}" in
all) all ;;
values) values ;;
more) more ;;
extensions) extensions ;;
usage) usage ;;
crash) crash ;;
after) after ;;
clean)
    rm -f "$no_soap"
    clean
    ;;
*)
    sed -n '2,/^set/{/^#/s/^# \{0,1\}//p;}' "$0"
    exit 1
    ;;
esac
