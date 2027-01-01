#!/usr/bin/env bash
# Proves on a real server what the unit tests cannot: that Laravel PHP sites on different PHP versions
# run beside each other, that the web server shows only what visitors may see, that a restart, a deploy and a
# rollback lose no request, that a bad release never replaces a good one, and that a removal leaves
# nothing. It breaks each protection once, to show that its check notices. Run it only on a server
# you can throw away. Needs root, Ubuntu 24.04 or 26.04 with the web server from ops/provision/07-*.sh,
# the login sokmo, the group sokmo-sites, no sites, the sokmo-agent to test at /usr/sbin/sokmo-agent
# after `sokmo-agent configure`, "app" in /var/lib/sokmo/role.json, and strace.
#
# The deploys are the panel's own, from the engine, run on the server without SSH. Build that program
# with the agent and copy it to /usr/local/bin/sokmo-deploy-site:
#
#   cargo zigbuild --release --locked --target x86_64-unknown-linux-gnu.2.39 -p sokmo-agent
#   cargo zigbuild --release --locked --target x86_64-unknown-linux-gnu.2.39 -p sokmo-engine \
#       --example deploy_site
#
#   test-agent-php-sites.sh <caddy|nginx> all     every check, about 25 minutes
#   test-agent-php-sites.sh <caddy|nginx> clean   remove what the checks made; PHP itself stays
set -Eeuo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)

agent=/usr/sbin/sokmo-agent
units=/etc/systemd/system
work=/var/tmp/sokmo-phpsites
deployer=/usr/local/bin/sokmo-deploy-site
# The web server may have its own /var/tmp.
artifacts=/srv/sokmo-phpsites
trusted=/usr/local/share/ca-certificates/sokmo-phpsites.crt
failures=0
export DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=l LC_ALL=C.UTF-8

[[ $EUID == 0 ]] || { echo "Run as root." >&2; exit 1; }

# What the checks have to know about each web server. Everything else is the same for all.
case ${1:-} in
caddy)
    web_server=Caddy
    field=''
    web_user=caddy
    folder=/etc/caddy
    site_file() { echo "$folder/sites/$1.caddy"; }
    # Only the web server may read it. It stands for the private keys of every site's certificate.
    secret=/var/lib/caddy/phpsites
    no_php='respond @php 404'
    no_dotfile='respond @dotfile 404'
    ;;
nginx)
    web_server=Nginx
    field=',"web_server":"nginx"'
    web_user=nginx
    folder=/etc/nginx
    site_file() { echo "$folder/sites/$1.conf"; }
    secret=/etc/nginx/certificates/phpsites
    no_php='location ~\* .*php'
    no_dotfile='location ~ /\\\. '
    ;;
*)
    sed -n '2,/^set/{/^#/s/^# \{0,1\}//p;}' "$0"
    exit 1
    ;;
esac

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
spec() { # <site> <version, or nothing for a request without a kind>
    local kind=$field share=''
    if [[ -n ${2:-} ]]; then kind=",\"runtime\":\"php\",\"php\":\"$2\"$field"; fi
    if [[ $1 == 3 ]]; then share='"share_with":"owner-1",'; fi
    printf '{"id":%s,"user":"%s","database":"%s_db",%s"owner":"owner-%s","slug":"%s","domain":"%s.internal","aliases":[],"www_redirect":true,"port":810%s,"binary_name":"app","workers":1,"queues":[]%s}' \
        "$1" "$(owner_of "$1")" "$(name "$1")" "$share" "$1" "$(name "$1")" "$(name "$1")" "$1" "$kind"
}
apply() { spec "$@" | "$agent" site apply 2>&1; }
unit() { "$agent" unit "$@" </dev/null; }
remove() { "$agent" site remove "$1" </dev/null 2>/dev/null; }

get() { # <site> <path> [curl options]
    local host path=$2
    host=$(name "$1").internal
    shift 2
    curl -sk --path-as-is -m 30 --resolve "$host:443:127.0.0.1" "$@" "https://$host$path"
}
code() { get "$@" -o /dev/null -w '%{http_code}' || true; }
up() { [[ $(code "$1" /up) == 200 ]]; }
visit() { # as `code`, for a visitor under load
    local answer status=0 said=$work/said.$BASHPID
    answer=$(get "$@" -v -o /dev/null -w '%{http_code}' 2>"$said") || status=$?
    # A reload of Nginx closes an HTTP/2 connection that is a moment old, and says that it handled
    # nothing. Browsers ask again, the curl of Ubuntu 24.04 does not (decision 0029).
    if [[ $web_server == Nginx && $status == 55 ]] && grep -q 'received GOAWAY, error=0, last_stream=0' "$said"; then
        echo "$*" >>"$work/again"
        answer=$(code "$@")
    # A reload of Caddy can refuse a new connection, or close it before TLS begins (sokmo#387).
    elif [[ $web_server == Caddy && ($status == 7 || $status == 35 || $status == 52) ]]; then
        echo "$*" >>"$work/again"
        answer=$(code "$@")
    elif ((status)); then
        answer="$answer, curl ended with $status: $(tail -1 "$said")"
    fi
    echo "$answer"
}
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
Route::get('/name', fn () => config('app.name'));
Route::get('/view', fn () => str_contains(app('view')->getFinder()->find('welcome'), 'welcome')
    .' '.dirname(app('blade.compiler')->getCompiledPath('x')));
Route::any('/slow', function () { sleep(3); return 'slow done'; })->withoutMiddleware($free);
Route::get('/cut', function () {
    file_put_contents(storage_path('logs/cut'), 'x', FILE_APPEND);
    posix_kill(getmypid(), 9);
});
// 24 KB of headers, as an app with many cookies has.
Route::get('/room', function () {
    $answer = response('room');
    foreach (range(1, 20) as $n) $answer->header("X-Room-$n", str_repeat('x', 1200));
    return $answer;
});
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
    echo 'export default 1' >"$app/public/build/app.mjs"
    echo planted >"$app/public/.hidden"
    echo planted >"$app/public/.well-known/.hidden"
    echo proof >"$app/public/.well-known/proof.txt"
    # As open as a careless build makes it.
    chmod -R a+rwX "$app"
    chmod 755 "$work"
}

# Deploys

pack() { # <release> [change]: runs the change in a copy of the app, then packs it
    rm -rf "$work/next"
    cp -a "$work/build/app" "$work/next"
    if [[ -n ${2:-} ]]; then (cd "$work/next" && "$2"); fi
    tar -czf "$artifacts/$1.tar.gz" --exclude=./storage --exclude=./.env --exclude=./public/storage -C "$work/next" .
    chmod 644 "$artifacts/$1.tar.gz"
}
migration() { # <name>, and its body on standard input
    {
        echo '<?php return new class extends Illuminate\Database\Migrations\Migration { public function up(): void {'
        cat
        echo '} };'
    } >"database/migrations/2030_01_01_000000_$1.php"
}
# What a deploy may do as the site, and that it can take its time.
slow_migration() {
    migration slow <<'EOF'
        file_put_contents(storage_path('logs/migration'), implode(' ', [
            posix_getpwuid(posix_geteuid())['name'],
            @symlink('/etc/hostname', public_path('migration-link')) ? 'linked' : 'refused',
            file_exists('/home/blog') ? 'sees blog' : 'alone',
        ]));
        sleep(6);
EOF
}
bad_migration() { migration bad <<<"throw new Exception('This migration is broken.');"; }
# Routes with one name still work, but cannot be cached.
double_route() { printf "Route::get('/%s', fn () => 1)->name('twice');\n" one two >>routes/web.php; }
bad_health() { echo '<?php http_response_code(500);' >public/index.php; }
missing_extension() { sed -i 's/"require": {/&\n        "ext-acme": "*",/' composer.json; }
newer_php() { echo "<?php throw new RuntimeException('Your Composer dependencies require a PHP version \">= 9.0.0\".');" >vendor/composer/platform_check.php; }
outward_link() { ln -s "$secret" public/build/leak.txt; }
hidden_link() { ln -s "$secret" vendor/leak.txt; }
device() { mkfifo public/pipe; }
configured_link() {
    sed -i "s|public_path('storage') => storage_path('app/public'),|&\n        public_path('leak.txt') => '$secret',|" config/filesystems.php
    grep -q phpsites config/filesystems.php
}

# Over HTTPS with the web server's own certificate, which this server then trusts. On the port of each site,
# because the guard lets its user reach nothing else on this server. PHP sites do not use the port.
serve_artifacts() {
    local root=/var/lib/caddy/.local/share/caddy/pki/authorities/local/root.crt
    install -d -m 755 "$artifacts"
    if [[ $web_server == Nginx ]]; then
        "$here/test-authority.sh" start {artifacts,acme,www.acme,blog,www.blog,news,www.news}.internal
        cat >"$(site_file artifacts)" <<EOF
server {
    listen 127.0.0.1:8101 ssl;
    listen 127.0.0.1:8102 ssl;
    listen 127.0.0.1:8103 ssl;
    server_name artifacts.internal;
    root $artifacts;
}
EOF
        reload_web_server
        wait_for 60 curl -s -o /dev/null https://artifacts.internal:8101/
        return
    fi
    cat >"$(site_file artifacts)" <<EOF
https://artifacts.internal:8101, https://artifacts.internal:8102, https://artifacts.internal:8103 {
	bind 127.0.0.1
	tls internal
	root $artifacts
	file_server
}
EOF
    echo '127.0.0.1 artifacts.internal acme.internal blog.internal news.internal # sokmo-phpsites' >>/etc/hosts
    reload_web_server
    wait_for 30 test -s "$root"
    install -m 644 "$root" "$trusted"
    update-ca-certificates >/dev/null 2>&1
    wait_for 30 curl -s -o /dev/null https://artifacts.internal:8101/
}
stop_artifacts() {
    if [[ $web_server == Nginx ]]; then "$here/test-authority.sh" stop; fi
    sed -i '/# sokmo-phpsites$/d' /etc/hosts
    rm -rf "$artifacts"
    rm -f "$trusted" "$(site_file artifacts)"
    update-ca-certificates --fresh >/dev/null 2>&1 || true
    reload_web_server
}
engine() { # <action> <site> [argument…]: as the login the panel uses. Shows only how it ended.
    local action=$1 id=$2 ended=0
    shift 2
    spec "$id" "$(version_of "$id")" >"$work/spec.$id"
    chmod 644 "$work/spec.$id"
    (cd / && exec runuser -u sokmo -- "$deployer" "$action" "$work/spec.$id" "$@") >"$work/deploy.log" 2>&1 || ended=$?
    sed 's/^/       /' <(tail -1 "$work/deploy.log") >&3
    return "$ended"
}
deploy() { engine deploy "$1" "$2" "https://artifacts.internal:810$1/$2.tar.gz" </dev/null; }
rollback() { engine rollback "$1" "$2" </dev/null; }
environment() { # <site> <app name>: no key, so the first deploy makes one
    cat <<EOF
APP_ENV=production
APP_NAME=$2
APP_KEY=
LOG_CHANNEL=stderr
SESSION_DRIVER=array
CACHE_STORE=file
DB_CONNECTION=sqlite
DB_DATABASE=$(base "$1")/shared/storage/app/private/db.sqlite
QUEUE_CONNECTION=database
EOF
}
all_pools() { # <mode> <number>
    [[ $(cat "$units"/*-web.conf | grep -cx "pm = $1") == "$2" && $(find "$units" -name '*-web.conf' | wc -l) == "$2" ]]
}
pools() { # <mode> <number>: every PHP site has it
    # One that is answering visitors follows at a count of every five minutes, at the third at the latest.
    for _ in 1 2 3; do
        if all_pools "$@"; then return; fi
        systemctl start sokmo-php-usage.service || return
    done
    all_pools "$@"
}
more_sites() {
    local id
    for id in {4..9}; do apply "$id" 8.5 || return; done
    pools "$@"
}
fewer_sites() {
    local id
    for id in {4..9}; do remove "$id" || return; done
    pools "$@"
}
live() { basename "$(as "$1" readlink "$(base "$1")/current")"; }
under_load() { # <what> <command…>
    local what=$1
    shift
    load_start
    sleep 1
    # A slow server needs longer than that for the first answers.
    check "every visitor is there" everybody_answered
    check "$what" "$@"
    sleep 1
    check "and has answers afterwards" everybody_answered
    load_stop
    nothing_lost
}
refused() { # <change> <step> <message>: the live release goes on, and nobody notices
    local release live answer
    release=$(printf '%s' "$1" | sha256sum | cut -c1-12)
    live=$(live 1)
    pack "$release" "$1"
    under_load "a release with $1 is refused" fails deploy 1 "$release"
    answer=$(tail -1 "$work/deploy.log")
    check "at the step $2" has "$answer" "step: \"$2\""
    check "and the last line says why" has "$answer" "$3"
    check "nothing was switched" has "$answer" "live: Unchanged"
    same "the release before it serves" "$(live 1) $(get 1 /who)" "$live $live php8.5 https 127.0.0.1"
}

# The protections. Each of these is broken once below, to see it fail.

clean_answer() { # <site> <path>: 404, and nothing of the file
    local answer
    answer=$(get "$1" "$2" -w '\n%{http_code}')
    # Nginx answers 400 to a path that leaves the root.
    [[ ${answer##*$'\n'} == 404 || ($web_server == Nginx && ${answer##*$'\n'} == 400) ]] && ! grep -qE 'RAN|<\?php|planted|APP_KEY' <<<"$answer"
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
reads_only_public() { # over every path of both accounts
    local wrong
    find /home/acme /home/blog \( -type f -o -type d \) >"$work/paths"
    chmod 644 "$work/paths"
    # shellcheck disable=SC2016
    runuser -u "$web_user" -- sh -c 'while IFS= read -r path; do
        if [ -d "$path" ]; then ls "$path" >/dev/null 2>&1; else head -c 1 "$path" >/dev/null 2>&1; fi && echo "$path"
    done; true' <"$work/paths" >"$work/readable"
    grep -q '/public/build/app.css$' "$work/readable" || return 1
    wrong=$(grep -vE '^/home/[a-z]+/[a-z]+/(releases/[0-9a-f]+/public|shared/storage/app/public)(/|$)' "$work/readable" || true)
    [[ -z $wrong ]] || { head -3 <<<"$wrong" >&3; return 1; }
}
no_link_from_php() { [[ $(get 1 "/link?to=$1") == refused && $(get 1 /leak.txt) != secret ]]; }
background_finishes() { # its run ends at once, the task takes 20 s
    local log
    log=$(base 1)/shared/storage/logs/background
    rm -f "$log"
    systemctl start acme-scheduler.service
    wait_for 40 test -s "$log"
}
tasks() { pgrep -u "$1" -x sleep -c || true; }
ends_all_tasks() { [[ $(tasks acme) == 0 ]]; }

runs_once() { # a request whose PHP process ends in the middle
    as 1 rm -f "$(base 1)/shared/storage/logs/cut"
    [[ $(code 1 /cut) == 502 && $(<"$(base 1)/shared/storage/logs/cut") == x ]]
}

load_start() { # 8 visitors, half of them sending forms, and one for the site next to it
    local n
    : >"$work/go"
    load_since=$(date +%s)
    rm -f "$work"/load.* "$work/neighbour" "$work/again"
    while [[ -e $work/go ]]; do
        visit 2 /who
    done >"$work/neighbour" 2>/dev/null &
    for n in 1 2 3 4 5 6 7 8; do
        while [[ -e $work/go ]]; do
            if ((n % 2)); then visit 1 /who; else visit 1 /who -d "a=$n"; fi
        done >"$work/load.$n" 2>/dev/null &
    done
}
load_stop() { # sets $lost: how many requests did not end well
    local reloads again=0
    rm -f "$work/go"
    # Not in a subshell, where the visitors would not be its children.
    wait
    cat "$work"/load.* >"$work/answers"
    echo "       $(wc -l <"$work/answers") requests"
    reloads=$(journalctl -u "$web_user" --since "@$load_since" -o cat --no-pager | grep -c '^Reloaded ' || true)
    if [[ -e $work/again ]]; then
        again=$(wc -l <"$work/again")
        echo "       $again of them asked again, in $reloads reloads of $web_server"
    fi
    lost=$(grep -vcx 200 "$work/answers" || true)
    grep -vx 200 "$work/answers" | sort | uniq -c | sed 's/^/       /' || true
    # Each of the 9 visitors can meet each reload once. A web server that is gone for longer is no reload.
    ((again <= 9 * reloads)) || lost="$lost, and too many asked again"
    same "blog answered all the time" "$(sort -u "$work/neighbour")" 200
}
more_than() { (($(wc -l <"$2") > $1)); } # <lines> <file>
everybody_answered() { # waits until each visitor has sent a request from now on, and had its answer
    local n had=()
    for n in {1..8}; do had[n]=$(wc -l <"$work/load.$n"); done
    for n in {1..8}; do
        # The first answer can belong to a request from before.
        wait_for 60 more_than $((had[n] + 1)) "$work/load.$n" || return 1
    done
}
restarts_and_reloads() {
    local _
    for _ in 1 2 3; do
        unit 1 restart all && everybody_answered || return 1
        systemctl reload acme-web.service && everybody_answered || return 1
    done
    apply 1 8.5 && everybody_answered
}
nothing_lost() {
    local n
    # A slow server answers less often, and has lost nothing.
    for n in {1..8}; do more_than 2 "$work/load.$n" || echo "$n"; done >"$work/quiet"
    same "each visitor asked at least 3 times" "$(<"$work/quiet")" ""
    same "no request was lost" "$lost" 0
}

reload_web_server() { systemctl reload "$web_user"; }

# Restarts acme in the moment in which PHP loses SIGQUIT: at the end of a reload, right before it starts itself
# again. That takes a few milliseconds, so strace holds PHP there for 0.3 s. Prints how long the restart took,
# such as "0 s", or what went wrong.
restart_while_php_is_deaf() {
    local tracer pid
    pid=$(main_pid acme-web.service)
    timeout -k 5 90 strace -p "$pid" -o "$work/strace" -e trace=rt_sigprocmask \
        -e inject=rt_sigprocmask:delay_exit=300000:when=1 >/dev/null 2>"$work/attached" &
    tracer=$!
    restart_of_deaf_php "$pid"
    # strace ends with PHP, but after a step that failed PHP goes on.
    kill "$tracer" 2>/dev/null || true
    wait "$tracer" || true
}
restart_of_deaf_php() { # <PID of the PHP that strace holds>
    local since said
    wait_for 5 grep -q attached "$work/attached" || { echo "strace: $(tail -1 "$work/attached")"; return; }
    said=$(systemctl reload acme-web.service 2>&1) || { echo "The reload failed: $said"; return; }
    since=$SECONDS
    # Its processes are gone, and it waits for strace.
    until [[ $(cut -d ' ' -f 3 "/proc/$1/stat") == t && -z $(<"/proc/$1/task/$1/children") ]]; do
        if ((SECONDS - since > 15)); then echo "PHP did not get there"; return; fi
    done
    since=$(date +%s%N)
    said=$(systemctl restart acme-web.service 2>&1) || { echo "The restart failed: $said"; return; }
    echo $((($(date +%s%N) - since) / 1000000000)) s
}
without() { # <file> <text>: takes the lines with it away; `put_back` undoes it
    cp -p "$1" "$work/saved"
    saved=$1
    sed -i "\\|$2|d" "$1"
    if cmp -s "$1" "$work/saved"; then echo "Nothing to break in $1: $2" >&2; exit 1; fi
}
put_back() { mv -f "$work/saved" "$saved"; }
without_rule() { # <text>: like `without`, for a rule in the site's file for the web server
    if [[ $web_server == Caddy ]]; then without "$site_config" "$1"; return; fi
    cp -p "$site_config" "$work/saved"
    saved=$site_config
    sed -i "\\|$1|,/^    }/d" "$site_config"
    if cmp -s "$site_config" "$work/saved"; then echo "Nothing to break: $1" >&2; exit 1; fi
}

left_behind() { # everything a site leaves on a server
    find "$units" "$folder" /etc/ssh/sokmo /etc/ssh/sshd_config.d /etc/cron.d /var/lib/sokmo/sites /home -maxdepth 2 |
        sort
    find /run -maxdepth 1 \( -name '*-web*' -o -name '*-hold*' \) | sort
    getent passwd | sort
    getent group | sort
    # The next count takes the numbers of a removed site away, and it runs only while there is a site. The timer
    # of `updates check` can write its file at this moment.
    find /var/lib/sokmo -maxdepth 1 ! -name php-usage.json ! -name '.tmp-changes.json~*' | sort
    systemctl list-units --all --plain --no-legend '*-web.*' '*-worker@*' '*-scheduler.*' | awk '{print $1}' | sort
    nft -n list table inet sokmo_guard
}

clean() {
    local id
    rm -f "$work/go"
    for id in 3 {4..9} 2 1; do
        # Only what these checks made: the sites of a panel have other owners.
        if grep -qs "\"owner\":\"owner-$id\"" "/var/lib/sokmo/sites/$id".{json,creating}; then remove "$id" || true; fi
    done
    if [[ -e $artifacts ]]; then stop_artifacts; fi
    rm -f "$secret"
    rm -rf "$work"
}

all() {
    local id answer pid worker processes mode before site_config lock version lost
    if compgen -G '/var/lib/sokmo/sites/*.json' >/dev/null; then
        echo "This server has sites. Use one you can throw away." >&2
        exit 1
    fi
    command -v strace >/dev/null || { echo "Install strace first." >&2; exit 1; }
    [[ -x $deployer ]] || { echo "Copy the deploy_site example to $deployer first." >&2; exit 1; }
    exec 3>&1
    trap clean EXIT
    mkdir -p "$work"

    echo "== PHP 8.4 and 8.5, and no 8.3"
    for version in 8.4 8.5; do
        same "$version is installed" "$(job install "$version" | field state)" succeeded
    done
    "$agent" php terminal 8.5 </dev/null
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
    serve_artifacts
    pack aaaaaaa
    for id in 1 2 3; do
        check "$(name "$id") is applied" apply "$id" "$(version_of "$id")"
        environment "$id" First >"$work/env"
        check "its environment is saved" engine write-env "$id" <"$work/env"
        check "$(name "$id") is deployed" deploy "$id" aaaaaaa
        check "$(name "$id") answers" wait_for 30 up "$id"
        same "its environment stays closed" "$(stat -c '%U %a' "$(base "$id")/shared/.env")" "$(owner_of "$id") 600"
        check "and got a key" grep -qE '^APP_KEY=base64:.{43}=$' "$(base "$id")/shared/.env"
    done
    same "acme runs 8.5, over HTTPS" "$(get 1 /who)" "aaaaaaa php8.5 https 127.0.0.1"
    same "blog runs 8.4" "$(get 2 /who)" "aaaaaaa php8.4 https 127.0.0.1"
    check "another kind of request still works" apply 9
    check "and has no socket" test ! -e "$units/site9-web.socket"
    check "nor PHP" fails grep -qi php "$units/site9-web.service" "$units/site9-worker@.service" \
        "$units/site9-scheduler.service" "$(site_file site9)"
    remove 9 >/dev/null
    # On 1 GB, the processes of a third PHP site do not fit beside those of two.
    case $((($(awk '/MemTotal/{print $2}' /proc/meminfo) / 1024 + 512) / 1024)) in
    0 | 1) processes=4 mode=ondemand ;;
    2 | 3) processes=8 mode=static ;;
    *) processes=16 mode=static ;;
    esac
    for id in 1 2 3; do
        same "the pool of $(name "$id") fits the memory" \
            "$(awk -F ' = ' '/^pm( |[.]max_children)/{print $2}' "$units/$(name "$id")-web.conf" | xargs)" \
            "$mode $processes"
    done
    if [[ $mode == static ]]; then
        same "and its processes run" "$(pgrep -P "$(main_pid acme-web.service)" -c || true)" "$processes"
    fi
    # From 6 GB on, nine sites are too few to see a change.
    if [[ $mode == static && $(awk '/MemTotal/{print $2}' /proc/meminfo) -lt 5500000 ]]; then
        answer=$(main_pid acme-web.service)
        under_load "with nine PHP sites, their processes start with a visitor" more_sites ondemand 9
        under_load "and with three they always run again" fewer_sites static 3
        same "nothing was restarted for it" "$(main_pid acme-web.service)" "$answer"
        same "and they run" "$(pgrep -P "$answer" -c || true)" "$processes"
    fi
    same "its main process is the site's user" "$(ps -o user= -p "$(main_pid acme-web.service)")" acme
    systemd-analyze verify "$units"/{acme,blog}-{web.service,web.socket,scheduler.service,scheduler.timer} \
        "$units"/{acme,blog}-worker@.service >"$work/verify" 2>&1 || true
    same "systemd has nothing to say about the units" "$(grep -E 'acme|blog' "$work/verify" || true)" ""
    answer=$("$agent" php status </dev/null | tr -d '\n')
    echo "       $answer"
    check "the status has blog on 8.4" grep -qE '"version":"8\.4"[^}]*"sites":\[2\]' <<<"$answer"
    check "and the others on 8.5" grep -qE '"version":"8\.5"[^}]*"sites":\[(1,3|3,1)\]' <<<"$answer"
    get 1 /log >/dev/null
    check "the app's log is in the journal" \
        wait_for 10 sh -c "$agent journal 1 web 50 </dev/null | grep -q phpsites-marker"

    echo "== What visitors see"
    same "a page" "$(code 1 /up)" 200
    same "a file" "$(get 1 /build/app.css)" asset
    # Browsers run a module only with the right type.
    check "a file .mjs is JavaScript" \
        grep -qE '^text/javascript(; ?charset=utf-8)?$' <<<"$(get 1 /build/app.mjs -o /dev/null -w '%{content_type}')"
    same "an answer with 24 KB of headers" "$(get 1 /room -D - | grep -ci '^x-room-')" 20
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

    echo "== What $web_server and other sites can read"
    check "$web_server reads only the public folders" reads_only_public
    as 1 chmod -R a+rwX "$(base 1)/shared" "$(base 1)/releases/aaaaaaa/config" "$(base 1)/releases/aaaaaaa/bootstrap"
    check "also after the app opened its files to everyone" reads_only_public
    chmod 600 "$(base 1)/shared/.env"
    check "the home has its mode" test "$(stat -c %a /home/acme)" = 750
    for answer in "$(base 1)/shared/.env" "$(base 1)/releases/aaaaaaa/public/index.php" /run/acme-web/status.sock; do
        same "PHP of blog cannot read ${answer##*/} of acme" "$(get 2 "/read?file=$answer")" refused
        check "nor its user" fails runuser -u blog -- cat "$answer"
    done
    same "acme reads its own" "$(get 1 "/read?file=$(base 1)/shared/.env")" readable
    for answer in acme blog; do
        check "$answer cannot send code to the socket of acme" fails runuser -u "$answer" -- \
            php8.5 -r 'exit(@stream_socket_client("unix:///run/acme-web.sock") ? 0 : 1);'
    done
    check "$web_server can" runuser -u "$web_user" -- \
        php8.5 -r 'exit(@stream_socket_client("unix:///run/acme-web.sock") ? 0 : 1);'

    echo "== Links out of public"
    install -o "$web_user" -g "$web_user" -m 600 /dev/null "$secret"
    echo secret >"$secret"
    check "PHP cannot make one" no_link_from_php "$secret"
    for answer in "$(base 1)/shared/.env" "$(base 2)/shared/.env"; do
        as 1 ln -sfn "$answer" "$(base 1)/current/public/leak.txt"
        check "one to $answer shows nothing" lacks "$(get 1 /leak.txt)" APP_
    done
    as 1 rm "$(base 1)/current/public/leak.txt"

    echo "== Deploys under load"
    pack bbbbbbb slow_migration
    load_start
    sleep 1
    deploy 1 bbbbbbb &
    pid=$!
    check "the migration runs in its own unit" wait_for 60 systemctl is-active --quiet acme-artisan.service
    wait_for 30 test -s "$(base 1)/shared/storage/logs/migration" || true
    answer=$("$agent" site release 1 current optimize </dev/null 2>&1 || true)
    check "a second command of the site is refused" has "$answer" "still running"
    check "another site does not wait for it" timeout 3 "$agent" unit 2 is-active web </dev/null
    same "the old release serves until it is done" "$(live 1)" aaaaaaa
    check "the deploy ends well" wait "$pid"
    sleep 1
    load_stop
    nothing_lost
    same "the new release serves" "$(get 1 /who)" "bbbbbbb php8.5 https 127.0.0.1"
    same "a migration runs as the site, alone, and makes no link" \
        "$(<"$(base 1)/shared/storage/logs/migration")" "acme refused alone"
    same "compiled views are in the release" "$(get 1 /view)" "1 $(base 1)/releases/bbbbbbb/bootstrap/cache/views"
    check "and are there before the first visit" compgen -G "$(base 1)/releases/bbbbbbb/bootstrap/cache/views/*.php"
    same "none are in the shared storage" "$(find "$(base 1)/shared/storage/framework/views" -name '*.php')" ""
    same "uploads are shown through the new link" "$(get 1 /storage/put.txt)" public
    check "$web_server reads only the public folders" reads_only_public
    under_load "the same release can be deployed again" deploy 1 bbbbbbb

    echo "== A new environment, and back"
    same "the name is the first one" "$(get 1 /name)" First
    environment 1 Second >"$work/env"
    under_load "a new environment is saved" engine environment 1 <"$work/env"
    same "the site uses it" "$(get 1 /name)" Second
    check "from its cache" test -s "$(base 1)/current/bootstrap/cache/config.php"
    check "and it kept its key" grep -qE '^APP_KEY=base64:.{43}=$' "$(base 1)/shared/.env"
    under_load "acme goes back" rollback 1 aaaaaaa
    same "the first release serves" "$(get 1 /who)" "aaaaaaa php8.5 https 127.0.0.1"
    same "with the environment of now" "$(get 1 /name)" Second
    check "a release that is not there is refused" fails rollback 1 ddddddd
    same "and changes nothing" "$(live 1)" aaaaaaa

    echo "== Bad releases"
    refused bad_migration migrate "This migration is broken."
    refused double_route migrate "has already been assigned name [twice]"
    refused missing_extension link_shared "does not have: acme"
    refused newer_php link_shared ">= 9.0.0"
    refused outward_link link_shared "leads out of the site"
    refused hidden_link link_shared "leads out of the site"
    refused configured_link switch "leads out of the site"
    refused device download "not plain files"
    pack eeeeeee bad_health
    load_start
    sleep 1
    check "a release that is not healthy fails" fails deploy 1 eeeeeee
    sleep 1
    load_stop
    echo "       $lost of them reached the bad release"
    check "it was live for a moment" test "$lost" -gt 0
    answer=$(tail -1 "$work/deploy.log")
    check "it was rolled back" has "$answer" 'RolledBack { step: "health_check"'
    check "to a release that works" has "$answer" "restored_healthy: true"
    same "which serves" "$(get 1 /who) $(get 1 /name)" "aaaaaaa php8.5 https 127.0.0.1 Second"
    check "$web_server reads only the public folders" reads_only_public
    check "acme can go forward again" deploy 1 bbbbbbb
    same "and the units run" "$(unit 1 is-active all | sort -u)" active

    echo "== Restarts and reloads under load"
    pid=$(main_pid acme-web.service)
    load_start
    sleep 1
    check "everybody is answered after each of them" restarts_and_reloads
    load_stop
    nothing_lost
    check "it is a new process" fails test "$(main_pid acme-web.service)" = "$pid"
    get 1 /slow -d a=1 >"$work/slow" &
    pid=$!
    sleep 1
    unit 1 restart web
    wait "$pid" || true
    same "a request in hand is finished first" "$(<"$work/slow")" "slow done"
    check "one that breaks off in the middle does not run again" runs_once
    answer=$(restart_while_php_is_deaf)
    echo "       $answer"
    check "a restart at the end of a reload does not wait for PHP in vain" test "${answer% s}" -lt 5
    check "and the site answers" up 1

    echo "== Stop and start"
    unit 1 stop all
    # Caddy tries for 10 s before it gives up. Nginx finds no socket.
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
    # Whatever started in the 10 seconds before an installation starts again, on every version of PHP.
    sleep 12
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
    site_config=$(site_file acme)
    without_rule "$no_php"
    reload_web_server
    check "a PHP file" fails no_php_shown
    put_back
    without_rule "$no_dotfile"
    reload_web_server
    check "a dotfile" fails no_dotfile_shown
    put_back
    reload_web_server
    if [[ $web_server == Caddy ]]; then
        without "$site_config" 'lb_retry_match'
        reload_web_server
        check "a request that runs again" fails runs_once
        put_back
        reload_web_server
        check "once again" runs_once
    fi
    check "both are closed again" no_dotfile_shown
    check "both" no_php_shown

    without "$units/acme-web.service" 'SystemCallFilter=~symlink'
    systemctl daemon-reload
    systemctl restart acme-web.service
    if [[ $web_server == Nginx ]]; then
        same "PHP can make a link" "$(get 1 "/link?to=$secret")" linked
        same "but Nginx does not follow one to a file of someone else" "$(code 1 /leak.txt)" 404
        cp -p "$site_config" "$work/site"
        sed -i /disable_symlinks/d "$site_config"
        reload_web_server
    fi
    check "a link out of public" fails no_link_from_php "$secret"
    same "which shows what only $web_server may read" "$(get 1 /leak.txt)" secret
    if [[ $web_server == Nginx ]]; then
        mv -f "$work/site" "$site_config"
        reload_web_server
    fi
    as 1 rm -f "$(base 1)/current/public/leak.txt"
    put_back
    systemctl daemon-reload
    systemctl restart acme-web.service
    check "no link again" no_link_from_php "$secret"

    without "$units/acme-web.service" 'ExecStop='
    systemctl daemon-reload
    answer=$(restart_while_php_is_deaf)
    echo "       $answer"
    check "a restart that PHP does not hear waits for 30 s" test "${answer% s}" -ge 25
    put_back
    systemctl daemon-reload
    answer=$(restart_while_php_is_deaf)
    echo "       $answer"
    check "it is short again" test "${answer% s}" -lt 5

    as 1 setfacl -b "$(base 1)/shared/.env"
    chmod 644 "$(base 1)/shared/.env"
    check "a file without the folder's ACL" fails reads_only_public
    as 1 setfacl -m "u:$web_user:-" "$(base 1)/shared/.env"
    check "closed again" reads_only_public
    chmod 600 "$(base 1)/shared/.env"

    without "$units/acme-scheduler.service" 'KillMode=process'
    systemctl daemon-reload
    check "a background task that ends with its run" fails background_finishes
    put_back
    systemctl daemon-reload

    load_start
    { code 1 /slow -d a=1; echo; } >"$work/load.slow" &
    sleep 1
    systemctl kill --signal=KILL --kill-whom=all acme-web.service
    sleep 7
    load_stop
    check "lost requests" test "$(grep -vcx 200 "$work/answers")" -gt 0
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
    systemd-run --quiet --collect --unit=news-artisan.service --uid=acme /bin/sleep 300
    check "news is removed" remove 3
    check "with its task and its release command" ends_all_tasks
    check "its files are gone" test ! -e "$(base 3)"
    check "acme, in the same account, still answers" up 1
    same "and shows its files" "$(get 1 /build/app.css)" asset
    check "acme is removed" remove 1
    check "blog still answers" up 2
    check "blog is removed" remove 2
    check "removing it again is fine" remove 2
    stop_artifacts
    rm -f "$secret"
    same "nothing is left" "$(left_behind)" "$before"
    "$agent" php terminal 8.5 </dev/null
    same "8.4 can go now" "$(job remove 8.4 | field state)" succeeded
    same "and come back" "$(job install 8.4 | field state)" succeeded

    echo
    if ((failures)); then
        echo "$failures checks failed."
        exit 1
    fi
    echo "Every check passed."
}

case "${2:-}" in
all) all ;;
clean) clean ;;
*)
    sed -n '2,/^set/{/^#/s/^# \{0,1\}//p;}' "$0"
    exit 1
    ;;
esac
