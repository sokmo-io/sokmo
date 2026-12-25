#!/usr/bin/env bash
# Proves on a real server that a new PHP release answers beside the live one before visitors get it: that a
# release which fails, does not start or never answers does not go live, that visitors notice nothing, and
# that nothing is left of a trial, also when the agent is killed in the middle. It prints what a trial costs.
#
# How to run it, on a server you can throw away: once on Ubuntu 24.04 and once on 26.04. The server
# needs what scripts/test-agent-php-sites.sh asks for in its first lines (root, the web server, the login
# sokmo, no sites, "app" in /var/lib/sokmo/role.json).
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
#        ./test-agent-try-release.sh all      every check, about 6 minutes after PHP is installed
#        ./test-agent-try-release.sh clean    removes what the checks made, also after a run that was cut off
#      On a server with Nginx, add `nginx` behind the word.
#
# Exit 0 and "Every check passed." is the proof. Keep the whole output: it has the numbers.
set -Eeuo pipefail

here=$(cd "$(dirname "$0")" && pwd)
helpers=$here/test-agent-php-sites.sh
[[ -s $helpers ]] || { echo "Copy scripts/test-agent-php-sites.sh beside this file first." >&2; exit 1; }
# Everything before its own checks: check, same, has, fails, wait_for, spec, apply, deploy, under_load…
# shellcheck source=/dev/null
source <(sed '/^all() {$/,$d' "$helpers") "${2:-caddy}"
# The helpers look for their own folder, which is not one here.
here=$(cd "$(dirname "$0")" && pwd)

: "${agent:?}" "${work:?}" "${deployer:?}"
failures=0
slice=/sys/fs/cgroup/sokmo.slice/sokmo-sites.slice
export SOKMO_TRY_RELEASE=1

# Releases

does_not_start() { sed -i '2i this_function_does_not_exist();' public/index.php; }
never_answers() { sed -i '2i sleep(60);' public/index.php; }
# Good, and slow enough for the check to end it in the middle.
slow_answer() { sed -i "2i if (file_exists('/run/acme_trial')) { sleep(4); }" public/index.php; }
# Its migrations run before the trial.
migrates_and_fails() {
    migration note <<<"file_put_contents(storage_path('logs/note'), 'ran');"
    bad_health
}

# The trial

trial_runs() { systemctl is-active --quiet acme_trial.service; }
no_trial() { ! trial_runs && [[ ! -e /run/acme_trial && ! -e /run/acme_trial.conf ]]; }
took() { sed -nE 's/^try_release: [A-Za-z]+ in ([0-9]+) ms$/\1/p' "$work/deploy.log"; }

watch_start() { # samples the memory of the trial while it runs, in KiB
    : >"$work/watch"
    rm -f "$work/memory" "$work/unit"
    while [[ -e $work/watch ]]; do
        if trial_runs; then
            # It can end between the two questions, and then systemd answers with its defaults.
            systemctl show -p ActiveState -p User -p MemoryMax -p RuntimeMaxUSec -p OOMScoreAdjust -p ProtectSystem \
                acme_trial.service >"$work/unit.now"
            if grep -qx ActiveState=active "$work/unit.now"; then
                mv "$work/unit.now" "$work/unit"
            fi
            sum=0
            while read -r pid; do
                pss=$(awk '/^Pss:/ {print $2}' "/proc/$pid/smaps_rollup" || true)
                sum=$((sum + ${pss:-0}))
            done <"$slice/acme_trial.service/cgroup.procs" || true
            echo "$sum" >>"$work/memory"
        fi
        sleep 0.05
    done 2>/dev/null &
    disown # so that waiting for the visitors does not wait for this
}
watch_stop() {
    rm -f "$work/watch"
    sleep 0.3
    echo "       the trial took $(took) ms and at most $(sort -n "$work/memory" 2>/dev/null | tail -1) KiB (PSS)"
}

refused() { # <what> <change> <text>: the live release goes on, and nobody notices
    local release live pid answer
    release=$(printf '%s' "$2" | sha256sum | cut -c1-12)
    live=$(live 1)
    pid=$(main_pid acme-web.service)
    pack "$release" "$2"
    under_load "a release that $1 is refused" fails deploy 1 "$release"
    echo "       the trial took $(took) ms"
    answer=$(tail -1 "$work/deploy.log")
    check "at the trial" has "$answer" 'step: "try_release"'
    check "with the reason" has "$answer" "$3"
    check "and that visitors did not see it" has "$answer" "Visitors did not see this"
    check "nothing was switched" has "$answer" "live: Unchanged"
    same "the release before it serves" "$(live 1) $(get 1 /who)" "$live $live php8.5 https 127.0.0.1"
    same "PHP of the live release was not touched" "$(main_pid acme-web.service)" "$pid"
    check "the release is still there, marked" test -e "$(base 1)/releases/$release/.sokmo-not-live"
    check "nothing is left of the trial" no_trial
}

# What the agent counts as free, in MB: of the server, and of what all sites together may use.
free_now() {
    local server limit used
    server=$(awk '/^MemAvailable:/ {print int($2 / 1024)}' /proc/meminfo)
    limit=$(<"$slice/memory.max")
    if [[ $limit != max ]]; then
        used=$(awk '$1 == "anon" || $1 == "shmem" {sum += $2} END {printf "%d\n", sum}' "$slice/memory.stat")
        limit=$(((limit - used) / 1024 / 1024))
        if ((limit < server)); then server=$limit; fi
    fi
    echo "$server"
}
too_little() { (($(free_now) < 90)); }
# Leaves at most 60 MB for the sites, clearly less than a trial needs: PHP can give some back between this
# and the look of the agent. The limit only goes down, because a command of the deploy that ends would leave
# more than that otherwise.
fill_start() {
    [[ -e $work/limit ]] || cat "$slice/memory.max" >"$work/limit"
    : >"$work/fill"
    local lowest='' now
    while [[ -e $work/fill ]]; do
        now=$(awk '$1 == "anon" || $1 == "shmem" {sum += $2} END {printf "%d\n", sum + 60 * 1024 * 1024}' \
            "$slice/memory.stat") || true
        if [[ -n $now && (-z $lowest || $now -lt $lowest) ]]; then lowest=$now; fi
        echo "$lowest" >"$slice/memory.max" || true
        sleep 0.05
    done 2>/dev/null &
    disown
}
fill_stop() {
    rm -f "$work/fill"
    sleep 1
    cat "$work/limit" >"$slice/memory.max"
    rm -f "$work/limit"
}

clean_all() {
    if [[ -e $work/limit ]]; then fill_stop; fi
    rm -f "$work/watch"
    clean
}

set_up() {
    if compgen -G '/var/lib/sokmo/sites/*.json' >/dev/null; then
        echo "This server has sites. Use one you can throw away." >&2
        exit 1
    fi
    [[ -x $deployer ]] || { echo "Copy the deploy_site example to $deployer first." >&2; exit 1; }
    mkdir -p "$work"
    trap clean_all EXIT
    echo "== PHP 8.4 and 8.5, and two sites"
    local version id
    for version in 8.4 8.5; do
        same "$version is installed" "$(job install "$version" | field state)" succeeded
    done
    before=$(left_behind)
    make_app
    serve_artifacts
    pack aaaaaaa
    for id in 1 2; do
        check "$(name "$id") is applied" apply "$id" "$(version_of "$id")"
        environment "$id" Proof >"$work/env"
        check "its environment is saved" engine write-env "$id" <"$work/env"
        check "the first release of $(name "$id") passes its trial and is deployed" deploy "$id" aaaaaaa
        check "it was tried" grep -q '^try_release: Ok' "$work/deploy.log"
        check "$(name "$id") answers" wait_for 30 up "$id"
    done
}

all() {
    local before='' pid answer release
    exec 3>&1
    set_up

    echo "== A good release, under load"
    pack bbbbbbb
    watch_start
    under_load "it is deployed" deploy 1 bbbbbbb
    watch_stop
    check "it was tried first" grep -q '^try_release: Ok' "$work/deploy.log"
    same "visitors get it" "$(get 1 /who)" "bbbbbbb php8.5 https 127.0.0.1"
    check "the trial ran as the site" grep -qx User=acme "$work/unit"
    check "and would end by itself" grep -qx RuntimeMaxUSec=2min "$work/unit"
    sed 's/^/       /' "$work/unit"
    check "nothing is left of the trial" no_trial

    echo "== Releases that visitors must not get"
    refused "answers 500" migrates_and_fails "answered 500"
    check "its reason names the migrations" has "$(tail -1 "$work/deploy.log")" "migrations have already run"
    check "which did run" grep -qx ran "$(base 1)/shared/storage/logs/note"
    refused "does not start" does_not_start "answered 500"
    check "the log has the reason" grep -q this_function_does_not_exist "$work/deploy.log"
    refused "never answers" never_answers "did not answer in time"

    echo "== A deploy right after a failed one"
    pack ccccccc
    under_load "it works" deploy 1 ccccccc
    same "visitors get it" "$(get 1 /who)" "ccccccc php8.5 https 127.0.0.1"

    echo "== A person goes back"
    under_load "to a good release" rollback 1 bbbbbbb
    check "it was tried first" grep -q '^try_release: Ok' "$work/deploy.log"
    same "visitors get it" "$(get 1 /who)" "bbbbbbb php8.5 https 127.0.0.1"
    as 1 sed -i '2i http_response_code(500); exit;' "$(base 1)/releases/ccccccc/public/index.php"
    pid=$(main_pid acme-web.service)
    under_load "to a release that broke since is refused" fails rollback 1 ccccccc
    same "the live one serves" "$(live 1) $(get 1 /who)" "bbbbbbb bbbbbbb php8.5 https 127.0.0.1"
    same "and was not touched" "$(main_pid acme-web.service)" "$pid"
    check "nothing is left of the trial" no_trial

    echo "== The agent is killed in the middle"
    release=$(printf never_answers | sha256sum | cut -c1-12)
    deploy 1 "$release" &
    pid=$!
    check "a trial runs" wait_for 60 trial_runs
    pkill -KILL -f "^$agent site try " || true
    check "the deploy fails" fails wait "$pid"
    answer=$(tail -1 "$work/deploy.log")
    check "at the trial" has "$answer" 'step: "try_release"'
    same "the live release serves" "$(live 1) $(get 1 /who)" "bbbbbbb bbbbbbb php8.5 https 127.0.0.1"
    check "the trial is still there" trial_runs
    check "the next command of the site works" unit 1 restart workers
    check "and ended the trial" no_trial

    echo "== Too little free memory"
    pack ddddddd
    fill_start
    check "less than 90 MB is free" wait_for 10 too_little
    echo "       $(free_now) MB, counted as the agent does"
    if too_little; then
        check "the release is deployed as before" deploy 1 ddddddd
        check "the log says why it was not tried" grep -q 'Not tried first: the server has' "$work/deploy.log"
        grep '^try_release' "$work/deploy.log" | sed 's/^/       /' || true
        same "visitors get it" "$(get 1 /who)" "ddddddd php8.5 https 127.0.0.1"
    else
        echo "[FAIL] this script could not use up the memory, so a trial without memory was not checked"
        failures=$((failures + 1))
    fi
    fill_stop

    echo "== The kernel ends a trial, because the memory ran out"
    pack eeeeeee slow_answer
    deploy 1 eeeeeee &
    pid=$!
    check "a trial runs" wait_for 60 trial_runs
    # Its request takes 4 seconds. Then not even its own processes have room.
    sleep 1
    echo 0 >"$slice/acme_trial.service/memory.swap.max" 2>/dev/null || true
    echo 1M >"$slice/acme_trial.service/memory.max" 2>/dev/null || true
    check "the release is not blamed, and goes live" wait "$pid"
    check "the log says it" grep -q 'The server ran out of memory during the trial' "$work/deploy.log"
    check "and nothing about files that are gone" fails grep 'No such file' "$work/deploy.log"
    grep '^try_release' "$work/deploy.log" | sed 's/^/       /' || true
    same "visitors get it" "$(get 1 /who)" "eeeeeee php8.5 https 127.0.0.1"
    check "nothing is left of the trial" no_trial

    echo "== Removal"
    check "acme is removed" remove 1
    check "blog is removed" remove 2
    stop_artifacts
    same "nothing is left" "$(left_behind)" "$before"
    if ((failures)); then
        echo "$failures checks failed."
        exit 1
    fi
    echo "Every check passed."
}

case "${1:-}" in
all) all ;;
clean) clean_all ;;
*)
    sed -n '2,/^set/{/^#/s/^# \{0,1\}//p;}' "$0"
    exit 1
    ;;
esac
