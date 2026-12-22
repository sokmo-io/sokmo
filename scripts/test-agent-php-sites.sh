#!/usr/bin/env bash
# Proves on a real server what the unit tests cannot: that Laravel PHP sites on different PHP versions
# run beside each other, that Caddy shows only what visitors may see, that a restart loses no
# request, and that a removal leaves nothing. It breaks each protection once, to show that its check
# notices. Run it only on a server you can throw away. Needs root, Ubuntu 24.04 or 26.04 with Caddy
# from ops/provision/07-caddy.sh, the group sokmo-sites, no sites, the sokmo-agent to test at
# /usr/sbin/sokmo-agent after `sokmo-agent configure`, and "app" in /var/lib/sokmo/role.json.
#
#   test-agent-php-sites.sh all     every check, about 15 minutes
#   test-agent-php-sites.sh clean   remove what the checks made; PHP itself stays
set -Eeuo pipefail

agent=/usr/sbin/sokmo-agent
units=/etc/systemd/system
work=/var/tmp/sokmo-phpsites
failures=0
export DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=l LC_ALL=C.UTF-8

[[ $EUID == 0 ]] || { echo "Run as root." >&2; exit 1; }

check() { # <what> <command…>
    local what=$1
    shift
    if "$@" >/dev/null 2>&1; then
        echo "[ok]   $what"
    else
        echo "[FAIL] $what"
        failures=$((failures + 1))
    fi
}
same() { # <what> <found> <expected>: shows "<" for what is missing and ">" for what is new
    check "$1" test "$2" = "$3"
    [[ $2 == "$3" ]] || diff <(echo "$3") <(echo "$2") | sed 's/^/       /' || true
}
has() { [[ $1 == *"$2"* ]]; }
lacks() { [[ $1 != *"$2"* ]]; }
fails() { ! "$@"; }
wait_for() { # <seconds> <command…>
    local end=$((SECONDS + $1))
    shift
    while ((SECONDS < end)); do
        if "$@" >/dev/null 2>&1; then return 0; fi
        sleep 0.25
    done
    return 1
}

# Jobs of the agent

new_id() {
    local time random
    time=$(printf '%012x' $(($(date +%s) * 1000)))
    random=$(</proc/sys/kernel/random/uuid)
    echo "${time:0:8}-${time:8:4}-7${random:15:3}-${random:19}"
}
field() { sed -nE "s/.*\"$1\":\"?([^\",}]*).*/\1/p"; }
job() { # <install|remove> <version>: runs it and prints the last answer
    local id answer
    id=$(new_id)
    printf '{"id":"%s","work":{"kind":"%s_php","version":"%s"},"limits":{"seconds":1800,"memory_mib":1024,"file_mib":1024}}' \
        "$id" "$1" "$2" | "$agent" job start >/dev/null
    while answer=$("$agent" job status "$id" </dev/null) && [[ $(field state <<<"$answer") == running ]]; do sleep 1; done
    echo "$answer"
}

# Sites: 1 acme on 8.5, 2 blog on 8.4, 3 news on 8.5 in the account of acme

name() { case $1 in 1) echo acme ;; 2) echo blog ;; 3) echo news ;; *) echo "site$1" ;; esac; }
owner_of() { if [[ $1 == 3 ]]; then echo acme; else name "$1"; fi; }
base() { echo "/home/$(owner_of "$1")/$(name "$1")"; }
version_of() { if [[ $1 == 2 ]]; then echo 8.4; else echo 8.5; fi; }
as() { # <site> <command…>: as its user, outside its units
    local user
    user=$(owner_of "$1")
    shift
    (cd / && umask 027 && exec runuser -u "$user" -- env HOME="/home/$user" "$@" </dev/null)
}
apply() { # <site> <version, or nothing for a request without a kind>
    local kind='' share=''
    if [[ -n ${2:-} ]]; then kind=",\"runtime\":\"php\",\"php\":\"$2\""; fi
    if [[ $1 == 3 ]]; then share='"share_with":"owner-1",'; fi
    printf '{"id":%s,"user":"%s","database":"%s_db",%s"owner":"owner-%s","slug":"%s","domain":"%s.internal","aliases":[],"www_redirect":true,"port":810%s,"binary_name":"app","workers":1,"queues":[]%s}' \
        "$1" "$(owner_of "$1")" "$(name "$1")" "$share" "$1" "$(name "$1")" "$(name "$1")" "$1" "$kind" |
        "$agent" site apply 2>&1
}
unit() { "$agent" unit "$@" </dev/null; }
remove() { "$agent" site remove "$1" </dev/null 2>/dev/null; }

get() { # <site> <path> [curl options]: caddy makes its own certificate for .internal
    local host path=$2
    host=$(name "$1").internal
    shift 2
    curl -sk --path-as-is -m 30 --resolve "$host:443:127.0.0.1" "$@" "https://$host$path"
}
code() { get "$@" -o /dev/null -w '%{http_code}' || true; }
up() { [[ $(code "$1" /up) == 200 ]]; }
main_pid() { systemctl show -p MainPID --value "$1"; }

make_app() { # one archive for every site, built with the older version
    mkdir -p "$work/build"
    curl -fsSL https://getcomposer.org/download/latest-stable/composer.phar -o "$work/composer.phar"
    curl -fsSL https://getcomposer.org/download/latest-stable/composer.phar.sha256sum |
        (cd "$work" && sha256sum --check --quiet)
    chown nobody "$work/build"
    (cd "$work/build" && runuser -u nobody -- env HOME="$work/build" php8.4 "$work/composer.phar" \
        create-project --quiet --no-interaction --no-dev --prefer-dist laravel/laravel app </dev/null)
    local app=$work/build/app
    mkdir -p "$app/app/Jobs" "$app/public/build" "$app/public/.well-known"
    cat >"$app/app/Jobs/Slow.php" <<'EOF'
<?php
namespace App\Jobs;

use Illuminate\Contracts\Queue\ShouldQueue;
use Illuminate\Foundation\Queue\Queueable;

class Slow implements ShouldQueue
{
    use Queueable;

    public function handle(): void
    {
        $log = storage_path('logs/job');
        file_put_contents($log, 'start php'.PHP_MAJOR_VERSION.'.'.PHP_MINOR_VERSION);
        sleep(6);
        file_put_contents($log, @symlink('/etc/hostname', public_path('job-link')) ? ' linked' : ' end', FILE_APPEND);
    }
}
EOF
    cat >"$app/routes/web.php" <<'EOF'
<?php
use Illuminate\Foundation\Http\Middleware\{PreventRequestForgery, ValidateCsrfToken};
use Illuminate\Http\Request;
use Illuminate\Support\Facades\{Route, Storage};

$free = [PreventRequestForgery::class, ValidateCsrfToken::class];
Route::any('/who', fn () => basename(base_path()).' php'.PHP_MAJOR_VERSION.'.'.PHP_MINOR_VERSION.' '
    .(request()->secure() ? 'https' : 'http').' '.request()->ip())->withoutMiddleware($free);
Route::get('/slow', function () { sleep(3); return 'slow done'; });
Route::get('/put', function () {
    Storage::disk('public')->put('put.txt', 'public');
    Storage::disk('local')->put('private.txt', 'private');
    foreach (['up.php', 'UP2.PHP', 'up.phtml', 'up.phar', 'up.php5'] as $file) {
        Storage::disk('public')->put($file, '<?php echo "RAN"; // planted');
    }
    Storage::disk('public')->put('.hidden', 'planted');
    return 'ok';
});
Route::post('/upload', fn (Request $request) => $request->file('f')->storeAs('', 'sent.php', 'public'))
    ->withoutMiddleware($free);
Route::get('/job', function () { App\Jobs\Slow::dispatch(); return 'queued'; });
Route::get('/log', function () { logger()->error('phpsites-marker'); return 'logged'; });
Route::get('/read', fn () => @file_get_contents(request('file')) === false ? 'refused' : 'readable');
Route::get('/link', function () {
    @unlink(public_path('leak.txt'));
    @symlink(request('to'), public_path('leak.txt'));
    exec('ln -s '.escapeshellarg(request('to')).' '.escapeshellarg(public_path('leak.txt')).' 2>/dev/null');
    return is_link(public_path('leak.txt')) ? 'linked' : 'refused';
});
EOF
    cat >"$app/routes/console.php" <<'EOF'
<?php
use Illuminate\Support\Facades\Schedule;

Schedule::exec('sh -c "sleep 20; echo done >> '.storage_path('logs/background').'"')->everyMinute()->runInBackground();
Schedule::call(function () {
    $linked = @symlink('/etc/hostname', public_path('schedule-link')) ? 'linked' : 'refused';
    file_put_contents(storage_path('logs/tick'), 'php'.PHP_MAJOR_VERSION.'.'.PHP_MINOR_VERSION." $linked\n", FILE_APPEND);
})->everyMinute();
EOF
    echo asset >"$app/public/build/app.css"
    echo planted >"$app/public/.hidden"
    echo planted >"$app/public/.well-known/.hidden"
    echo proof >"$app/public/.well-known/proof.txt"
    # As open as a careless build makes it.
    chmod -R a+rwX "$app"
    tar -czf "$work/app.tgz" --exclude=./storage --exclude=./.env --exclude=./public/storage -C "$app" .
    chmod 644 "$work/app.tgz"
    chmod 755 "$work"
}

deploy() { # <site> <release>: what a deploy will do
    local base release php
    base=$(base "$1")
    release=$base/releases/$2
    php=/usr/bin/php$(version_of "$1")
    as "$1" mkdir "$release"
    as "$1" tar -xzf "$work/app.tgz" -C "$release"
    # Makes the file with the folder's own mode.
    # shellcheck disable=SC2016 # the inner shell expands it
    as "$1" sh -c 'test -e "$1/.env" || cat >"$1/.env"' env "$base/shared"
    if [[ ! -s $base/shared/.env ]]; then
        cat >"$base/shared/.env" <<EOF
APP_ENV=production
APP_KEY=base64:$(head -c 32 /dev/urandom | base64)
LOG_CHANNEL=stderr
SESSION_DRIVER=array
CACHE_STORE=file
DB_CONNECTION=sqlite
DB_DATABASE=$base/shared/storage/app/private/db.sqlite
QUEUE_CONNECTION=database
EOF
    fi
    as "$1" ln -s "$base/shared/.env" "$release/.env"
    as "$1" ln -s "$base/shared/storage" "$release/storage"
    as "$1" setfacl -m u:caddy:x "$release"
    as "$1" setfacl -R -m u:caddy:rX,d:u:caddy:rx "$release/public"
    as "$1" touch "$base/shared/storage/app/private/db.sqlite"
    as "$1" "$php" "$release/artisan" migrate --force >/dev/null
    as "$1" "$php" "$release/artisan" optimize >/dev/null
    as "$1" "$php" "$release/artisan" storage:link >/dev/null
    as "$1" ln -sfn "releases/$2" "$base/next"
    as "$1" mv -T "$base/next" "$base/current"
}

# The protections. Each of these is broken once below, to see it fail.

clean_answer() { # <site> <path>: 404, and nothing of the file
    local answer
    answer=$(get "$1" "$2" -w '\n%{http_code}')
    [[ ${answer##*$'\n'} == 404 ]] && ! grep -qE 'RAN|<\?php|planted|APP_KEY' <<<"$answer"
}
no_php_shown() {
    local path
    for path in /storage/up.php /storage/up.php/x /storage/up%2Ephp /storage/UP2.PHP /storage/up.phtml \
        /storage/up.phar /storage/up.php5 /storage/sent.php /index.php /index.php/up; do
        clean_answer 1 "$path" || { echo "       $path" >&3; return 1; }
    done
}
no_dotfile_shown() {
    local path
    for path in /.hidden /%2ehidden /.env /../.env /storage/.hidden /.well-known/.hidden \
        /.well-known/../.hidden //.hidden /build/../.hidden; do
        clean_answer 1 "$path" || { echo "       $path" >&3; return 1; }
    done
}
caddy_reads_only_public() { # over every path of both accounts
    local wrong
    find /home/acme /home/blog \( -type f -o -type d \) >"$work/paths"
    chmod 644 "$work/paths"
    # shellcheck disable=SC2016
    runuser -u caddy -- sh -c 'while IFS= read -r path; do
        if [ -d "$path" ]; then ls "$path" >/dev/null 2>&1; else head -c 1 "$path" >/dev/null 2>&1; fi && echo "$path"
    done; true' <"$work/paths" >"$work/readable"
    grep -q '/public/build/app.css$' "$work/readable" || return 1
    wrong=$(grep -vE '^/home/[a-z]+/[a-z]+/(releases/[a-z]+/public|shared/storage/app/public)(/|$)' "$work/readable" || true)
    [[ -z $wrong ]] || { head -3 <<<"$wrong" >&3; return 1; }
}
no_link_from_php() { [[ $(get 1 "/link?to=$1") == refused && $(get 1 /leak.txt) != caddy-only ]]; }
background_finishes() { # its run ends at once, the task takes 20 s
    local log
    log=$(base 1)/shared/storage/logs/background
    rm -f "$log"
    systemctl start acme-scheduler.service
    wait_for 40 test -s "$log"
}
tasks() { pgrep -u "$1" -x sleep -c || true; }
ends_all_tasks() { [[ $(tasks acme) == 0 ]]; }

load_start() { # 8 visitors, half of them sending forms
    local n
    : >"$work/go"
    rm -f "$work"/load.*
    for n in 1 2 3 4 5 6 7 8; do
        while [[ -e $work/go ]]; do
            if ((n % 2)); then code 1 /who; else code 1 /who -d "a=$n"; fi
            echo
        done >"$work/load.$n" 2>/dev/null &
    done
}
load_stop() { # sets $lost: how many requests did not end well
    rm -f "$work/go"
    # Not in a subshell, where the visitors would not be its children.
    wait
    cat "$work"/load.* >"$work/answers"
    echo "       $(wc -l <"$work/answers") requests"
    lost=$(grep -vcx 200 "$work/answers" || true)
    [[ $(wc -l <"$work/answers") -gt 50 ]] || lost="too few requests"
}

reload_caddy() { systemctl reload caddy; }
without() { # <file> <text>: takes the lines with it away; `put_back` undoes it
    cp -p "$1" "$work/saved"
    saved=$1
    sed -i "\\|$2|d" "$1"
    if cmp -s "$1" "$work/saved"; then echo "Nothing to break in $1: $2" >&2; exit 1; fi
}
put_back() { mv -f "$work/saved" "$saved"; }

left_behind() { # everything a site leaves on a server
    find "$units" /etc/caddy /etc/ssh/sokmo /etc/ssh/sshd_config.d /etc/cron.d /var/lib/sokmo/sites /home -maxdepth 2 |
        sort
    find /run -maxdepth 1 \( -name '*-web*' \) | sort
    getent passwd | sort
    getent group | sort
    find /var/lib/sokmo -maxdepth 1 | sort
    systemctl list-units --all --plain --no-legend '*-web.*' '*-worker@*' '*-scheduler.*' | awk '{print $1}' | sort
    nft -n list table inet sokmo_guard
}

clean() {
    local id
    rm -f "$work/go"
    for id in 3 9 2 1; do
        if [[ -e /var/lib/sokmo/sites/$id.json || -e /var/lib/sokmo/sites/$id.creating ]]; then remove "$id" || true; fi
    done
    rm -rf "$work"
}

all() {
    local id answer pid worker processes before caddyfile lock version lost
    if compgen -G '/var/lib/sokmo/sites/*.json' >/dev/null; then
        echo "This server has sites. Use one you can throw away." >&2
        exit 1
    fi
    exec 3>&1
    trap clean EXIT
    mkdir -p "$work"

    echo "== PHP 8.4 and 8.5, and no 8.3"
    for version in 8.4 8.5; do
        same "$version is installed" "$(job install "$version" | field state)" succeeded
    done
    same "8.3 is not" "$(job remove 8.3 | field state)" succeeded
    before=$(left_behind)

    echo "== A version that is not there"
    answer=$(apply 1 8.3 || true)
    echo "       $answer"
    check "the site is refused" has "$answer" "PHP 8.3 is not installed"
    exec {lock}>/run/sokmo-php-use.lock
    flock "$lock"
    answer=$(apply 1 8.5 || true)
    exec {lock}>&-
    check "also while a version is being removed" has "$answer" "is being removed"
    same "nothing was made" "$(left_behind)" "$before"

    echo "== Two sites, and a third in the account of the first"
    make_app
    for id in 1 2 3; do
        check "$(name "$id") is applied" apply "$id" "$(version_of "$id")"
        deploy "$id" a
        check "$(name "$id") starts" unit "$id" start all
        check "$(name "$id") answers" wait_for 30 up "$id"
    done
    same "acme runs 8.5, over HTTPS" "$(get 1 /who)" "a php8.5 https 127.0.0.1"
    same "blog runs 8.4" "$(get 2 /who)" "a php8.4 https 127.0.0.1"
    check "another kind of request still works" apply 9
    check "and has no socket" test ! -e "$units/site9-web.socket"
    check "nor PHP" fails grep -qi php "$units/site9-web.service" "$units/site9-worker@.service" \
        "$units/site9-scheduler.service" /etc/caddy/sites/site9.caddy
    remove 9 >/dev/null
    case $((($(awk '/MemTotal/{print $2}' /proc/meminfo) / 1024 + 512) / 1024)) in
    0 | 1) processes=4 ;;
    2 | 3) processes=8 ;;
    *) processes=16 ;;
    esac
    same "the pool fits the memory" \
        "$(pgrep -P "$(main_pid acme-web.service)" -c || true)" "$processes"
    same "its main process is the site's user" "$(ps -o user= -p "$(main_pid acme-web.service)")" acme
    systemd-analyze verify "$units"/{acme,blog}-{web.service,web.socket,scheduler.service,scheduler.timer} \
        "$units"/{acme,blog}-worker@.service >"$work/verify" 2>&1 || true
    same "systemd has nothing to say about the units" "$(grep -E 'acme|blog' "$work/verify" || true)" ""
    answer=$("$agent" php status </dev/null)
    echo "       $answer"
    check "the status has blog on 8.4" grep -qE '"version":"8\.4"[^}]*"sites":\[2\]' <<<"$answer"
    check "and the others on 8.5" grep -qE '"version":"8\.5"[^}]*"sites":\[(1,3|3,1)\]' <<<"$answer"
    get 1 /log >/dev/null
    check "the app's log is in the journal" \
        wait_for 10 sh -c "$agent journal 1 web 50 </dev/null | grep -q phpsites-marker"

    echo "== What visitors see"
    same "a page" "$(code 1 /up)" 200
    same "a file" "$(get 1 /build/app.css)" asset
    same "a missing page is the app's" "$(get 1 /nothing | grep -c '<title>Not Found')" 1
    same "the app wrote files" "$(get 1 /put)" ok
    same "a public one is shown" "$(get 1 /storage/put.txt)" public
    same "a private one is not" "$(code 1 /storage/private.txt)" 404
    same "/.well-known works" "$(get 1 /.well-known/proof.txt)" proof
    echo '<?php echo "RAN"; // planted' >"$work/sent"
    same "a visitor uploads a PHP file" "$(get 1 /upload -F "f=@$work/sent")" sent.php
    check "which is there" test -s "$(base 1)/shared/storage/app/public/sent.php"
    check "PHP files are never shown or run" no_php_shown
    check "nor dotfiles" no_dotfile_shown
    head -c 65000000 /dev/zero >"$work/large"
    same "65 MB is too much" "$(code 1 /upload -F "f=@$work/large")" 413

    echo "== What Caddy and other sites can read"
    check "Caddy reads only the public folders" caddy_reads_only_public
    as 1 chmod -R a+rwX "$(base 1)/shared" "$(base 1)/releases/a/config" "$(base 1)/releases/a/bootstrap"
    check "also after the app opened its files to everyone" caddy_reads_only_public
    chmod 600 "$(base 1)/shared/.env"
    check "the home has its mode" test "$(stat -c %a /home/acme)" = 750
    for answer in "$(base 1)/shared/.env" "$(base 1)/releases/a/public/index.php" /run/acme-web/status.sock; do
        same "PHP of blog cannot read ${answer##*/} of acme" "$(get 2 "/read?file=$answer")" refused
        check "nor its user" fails runuser -u blog -- cat "$answer"
    done
    same "acme reads its own" "$(get 1 "/read?file=$(base 1)/shared/.env")" readable
    for answer in acme blog; do
        check "$answer cannot send code to the socket of acme" fails runuser -u "$answer" -- \
            php8.5 -r 'exit(@stream_socket_client("unix:///run/acme-web.sock") ? 0 : 1);'
    done
    check "Caddy can" runuser -u caddy -- \
        php8.5 -r 'exit(@stream_socket_client("unix:///run/acme-web.sock") ? 0 : 1);'

    echo "== Links out of public"
    # Stands for the private keys of every site's certificate.
    install -o caddy -g caddy -m 600 /dev/null /var/lib/caddy/phpsites
    echo caddy-only >/var/lib/caddy/phpsites
    check "PHP cannot make one" no_link_from_php /var/lib/caddy/phpsites
    for answer in "$(base 1)/shared/.env" "$(base 2)/shared/.env"; do
        as 1 ln -sfn "$answer" "$(base 1)/current/public/leak.txt"
        check "one to $answer shows nothing" lacks "$(get 1 /leak.txt)" APP_
    done
    as 1 rm "$(base 1)/current/public/leak.txt"

    echo "== Restarts and reloads under load"
    pid=$(main_pid acme-web.service)
    load_start
    sleep 1
    for _ in 1 2 3; do
        unit 1 restart all
        sleep 1
        systemctl reload acme-web.service
        sleep 1
    done
    apply 1 8.5 >/dev/null
    sleep 1
    load_stop
    same "no request was lost" "$lost" 0
    check "it is a new process" fails test "$(main_pid acme-web.service)" = "$pid"
    get 1 /slow >"$work/slow" &
    pid=$!
    sleep 1
    unit 1 restart web
    wait "$pid" || true
    same "a request in hand is finished first" "$(<"$work/slow")" "slow done"

    echo "== Stop and start"
    unit 1 stop all
    # Caddy tries for 10 s before it gives up.
    same "a stopped site answers 502" "$(code 1 /up)" 502
    check "and a visit does not start it" fails systemctl is-active --quiet acme-web.service
    check "the other sites go on" up 2
    unit 1 start all
    check "it starts again" wait_for 30 up 1
    unit 1 stop all
    unit 1 restart all
    check "also with a restart, as after a deploy" wait_for 30 up 1

    echo "== Workers and scheduler"
    for id in 1 2; do
        answer=$(base "$id")/shared/storage/logs
        get "$id" /job >/dev/null
        check "the worker of $(name "$id") takes the job" wait_for 20 test -s "$answer/job"
        unit "$id" restart workers
        same "a restart waits for it, and the job makes no link" "$(<"$answer/job")" "start php$(version_of "$id") end"
        check "the timer runs the scheduler" wait_for 90 test -s "$answer/tick"
        same "on its version, and it makes no link" "$(head -1 "$answer/tick")" "php$(version_of "$id") refused"
    done
    # From here only the checks start them. Both run as acme.
    systemctl stop acme-scheduler.timer news-scheduler.timer
    check "a background task goes on after its run" background_finishes

    echo "== An update of PHP"
    pid=$(main_pid acme-worker@1.service)
    worker=$(main_pid blog-worker@1.service)
    check "an extension is reinstalled" apt-get install -yq --reinstall php8.5-mbstring
    check "no site keeps the old file" wait_for 60 fails grep -qsE '/usr/lib/php/.*mbstring.* \(deleted\)$' \
        /proc/[0-9]*/maps
    check "acme has a new worker" wait_for 30 fails test "$(main_pid acme-worker@1.service)" = "$pid"
    same "blog kept its own" "$(main_pid blog-worker@1.service)" "$worker"
    check "acme answers" up 1

    echo "== Removing PHP"
    same "a version with a site stays" "$(job remove 8.4 | field problem)" php_in_use
    unit 2 stop all
    systemctl stop blog-scheduler.timer
    same "also when the site is stopped" "$(job remove 8.4 | field problem)" php_in_use
    unit 2 start all
    check "blog answers" wait_for 30 up 2
    same "8.3 comes" "$(job install 8.3 | field state)" succeeded
    job remove 8.3 >"$work/removal" &
    pid=$!
    answer=$(apply 9 8.3 || true)
    wait "$pid"
    echo "       at the same time: $(<"$work/removal")"
    if [[ -e /var/lib/sokmo/sites/9.json ]]; then
        check "the site won, so its version stayed" php-fpm8.3 -v
        remove 9 >/dev/null
    else
        check "the removal won, so there is no site" test ! -e "$units/site9-web.service"
    fi
    same "8.3 goes" "$(job remove 8.3 | field state)" succeeded

    echo "== The checks notice when a protection is missing"
    caddyfile=/etc/caddy/sites/acme.caddy
    without "$caddyfile" 'respond @php 404'
    reload_caddy
    check "a PHP file" fails no_php_shown
    put_back
    without "$caddyfile" 'respond @dotfile 404'
    reload_caddy
    check "a dotfile" fails no_dotfile_shown
    put_back
    reload_caddy
    check "both are closed again" no_dotfile_shown
    check "both" no_php_shown

    without "$units/acme-web.service" 'SystemCallFilter=~symlink'
    systemctl daemon-reload
    systemctl restart acme-web.service
    check "a link out of public" fails no_link_from_php /var/lib/caddy/phpsites
    same "which shows what only Caddy may read" "$(get 1 /leak.txt)" caddy-only
    as 1 rm -f "$(base 1)/current/public/leak.txt"
    put_back
    systemctl daemon-reload
    systemctl restart acme-web.service
    check "no link again" no_link_from_php /var/lib/caddy/phpsites

    as 1 setfacl -b "$(base 1)/shared/.env"
    chmod 644 "$(base 1)/shared/.env"
    check "a file without the folder's ACL" fails caddy_reads_only_public
    as 1 setfacl -m u:caddy:- "$(base 1)/shared/.env"
    check "closed again" caddy_reads_only_public
    chmod 600 "$(base 1)/shared/.env"

    without "$units/acme-scheduler.service" 'KillMode=process'
    systemctl daemon-reload
    check "a background task that ends with its run" fails background_finishes
    put_back
    systemctl daemon-reload

    load_start
    sleep 1
    systemctl kill --signal=KILL --kill-whom=all acme-web.service
    sleep 7
    load_stop
    check "lost requests" test "$lost" -gt 0
    check "acme answers" wait_for 30 up 1

    echo "== Removal"
    check "no background task is left from before" wait_for 60 ends_all_tasks
    systemctl start acme-scheduler.service
    systemctl stop acme-scheduler.service
    check "a stop alone leaves the background task" fails ends_all_tasks
    systemctl kill --signal=KILL --kill-whom=all acme-scheduler.service
    check "acme has none now" wait_for 5 ends_all_tasks
    systemctl start news-scheduler.service
    check "news has one" fails ends_all_tasks
    check "news is removed" remove 3
    check "with its task" ends_all_tasks
    check "its files are gone" test ! -e "$(base 3)"
    check "acme, in the same account, still answers" up 1
    same "and shows its files" "$(get 1 /build/app.css)" asset
    check "acme is removed" remove 1
    check "blog still answers" up 2
    check "blog is removed" remove 2
    check "removing it again is fine" remove 2
    same "nothing is left" "$(left_behind)" "$before"
    same "8.4 can go now" "$(job remove 8.4 | field state)" succeeded
    same "and come back" "$(job install 8.4 | field state)" succeeded
    rm -f /var/lib/caddy/phpsites

    echo
    if ((failures)); then
        echo "$failures checks failed."
        exit 1
    fi
    echo "Every check passed."
}

case "${1:-}" in
all) all ;;
clean) clean ;;
*)
    sed -n '2,/^set/{/^#/s/^# \{0,1\}//p;}' "$0"
    exit 1
    ;;
esac
