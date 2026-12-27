#!/usr/bin/env bash
# Proves on a real server that files which visitors send to a Laravel form are checked, that files of visitors
# open without scripts, that PHP never lacks the file it loads before each request, that no request is lost
# while this goes on and off, and that a site which is Off again has its old files byte by byte. Every file that
# is sent here is harmless: `<?php echo 1;` is the worst of them. docs/decisions/0034-uploaded-files.md has the
# design.
#
# How to run it, on a server you can throw away: once with Caddy and once with Nginx, once on Ubuntu 24.04 and
# once on 26.04. The server needs what scripts/test-agent-php-sites.sh asks for in its first lines (root, the web
# server, the login sokmo, no sites, "app" in /var/lib/sokmo/role.json), 2 GB of memory and python3.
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
#   3. On the server, with `nginx` behind the word when it has Nginx:
#        sokmo-agent configure
#        ./test-agent-uploads.sh /usr/sbin/sokmo-agent all             every check, about 18 minutes
#        ./test-agent-uploads.sh /usr/sbin/sokmo-agent before-reboot   leaves a site with the check here. Then
#                                                                      restart the server
#        ./test-agent-uploads.sh /usr/sbin/sokmo-agent after-reboot    checks it again, and cleans up
#        ./test-agent-uploads.sh /usr/sbin/sokmo-agent clean           removes what the checks made, also after a
#                                                                      run that was cut off
#
# Exit 0 and "Every check passed." is the proof. Keep the whole output: it has the numbers.
set -Eeuo pipefail

usage() {
    sed -n '2,/^set/{/^#/s/^# \{0,1\}//p;}' "$0" >&2
    exit 2
}
here=$(cd "$(dirname "$0")" && pwd)
helpers=$here/test-agent-php-sites.sh
# The units of the sites call it by this path, so another one would prove nothing.
[[ ${1:-} == /usr/sbin/sokmo-agent && -x $1 ]] || usage
[[ -s $helpers ]] || { echo "Copy scripts/test-agent-php-sites.sh beside this file first." >&2; exit 1; }
# Everything before its own checks: check, same, has, fails, wait_for, spec, apply, deploy, under_load…
# shellcheck source=/dev/null
source <(sed '/^all() {$/,$d' "$helpers") "${3:-caddy}"
# The helpers look for their own folder, which is not one here.
here=$(cd "$(dirname "$0")" && pwd)

: "${agent:?}" "${units:?}" "${work:?}" "${artifacts:?}" "${deployer:?}" "${web_server:?}"
registry=/var/lib/sokmo/sites
sent=$work/sent
failures=0
export SOKMO_TRY_RELEASE=1

# Both sites start on 8.5 and 8.4. Afterwards the agent's own record says it.
version_of() {
    local version=''
    if [[ -s $registry/$1.json ]]; then version=$(field php <"$registry/$1.json"); fi
    if [[ -z $version ]]; then if [[ $1 == 2 ]]; then version=8.4; else version=8.5; fi; fi
    echo "$version"
}

# The app: forms as Laravel makes them

forms() {
    cat >>routes/web.php <<'EOF'
Route::get('/form', fn () => '<form method="post" action="/photo" enctype="multipart/form-data">'.csrf_field()
    .'<input type="file" name="photo"></form>');
Route::post('/photo', function (Request $request) {
    $request->validate(['photo' => 'required|image|max:8192']);
    return 'saved '.$request->file('photo')->store('photos', 'public');
});
$keep = function (Request $request) {
    $request->validate(['file' => 'required|file|max:8192']);
    $file = $request->file('file');
    // Not among the public ones: only what arrived matters here.
    return 'saved '.basename($file->storeAs('sent', $file->getClientOriginalName(), 'local'));
};
Route::post('/documents', $keep);
Route::post('/plugins/upload', $keep);
Route::get('/fill', function () {
    foreach (['a.svg', 'b.SVG', 'c.html', 'd.Html', 'e.xml', 'f.xhtml', 'g.jpg', 'h.pdf', 'i.mp4', 'j.txt', 'k', 'l.strange'] as $name) {
        Storage::disk('public')->put($name, '<svg xmlns="http://www.w3.org/2000/svg"><text>harmless</text></svg>');
    }
    return 'ok';
});
EOF
}
own_file() { # an app that has a file of its own before each request
    # From public/ on. With current/ in it, the trial of the release would look into the live one.
    echo 'auto_prepend_file = ../first.php' >public/.user.ini
    echo '<?php header("X-First: yes");' >first.php
}

wrong_file() { # the same, named through the live release
    own_file
    echo "auto_prepend_file = $(base 1)/current/first.php" >public/.user.ini
}

make_files() {
    mkdir -p "$sent"
    # A picture of noise, about 1.4 MB, so that every byte of it has to be read.
    python3 -Ic '
import os, struct, sys, zlib
wide, high = 700, 700
rows = b"".join(b"\0" + os.urandom(wide * 3) for _ in range(high))
part = lambda name, data: struct.pack(">I", len(data)) + name + data + struct.pack(">I", zlib.crc32(name + data))
png = b"\x89PNG\r\n\x1a\n" + part(b"IHDR", struct.pack(">IIBBBBB", wide, high, 8, 2, 0, 0, 0))
png += part(b"IDAT", zlib.compress(rows, 0)) + part(b"IEND", b"")
open(sys.argv[1], "wb").write(png)' "$sent/good.png"
    echo 'only words' >"$sent/false.jpg"
    echo '<?php echo 1;' >"$sent/marker.php"
    { cat "$sent/good.png"; echo '<?php echo 1;'; } >"$sent/marked.png"
    echo 'memory_limit = 64M' >"$sent/.user.ini"
    echo '<svg xmlns="http://www.w3.org/2000/svg"><text>harmless</text></svg>' >"$sent/drawing.svg"
    echo 'a,b' >"$sent/table.csv"
    chmod -R a+rX "$sent"
}

send() { # <site> <page> <field> <file>: as a browser does, with the token of the form. Prints the answer.
    local jar=$work/jar.$BASHPID token
    token=$(get "$1" /form -c "$jar" | sed -nE 's/.*name="_token" value="([^"]+)".*/\1/p')
    get "$1" "$2" -b "$jar" -H 'Accept: application/json' -F "_token=$token" -F "$3=@$sent/$4"
    rm -f "$jar"
}
saves() { [[ $(send "$@") == "saved "* ]]; }
refuses() { # the app says it in its own words, and got nothing
    local answer
    answer=$(send "$@")
    has "$answer" 'failed to upload' || { echo "       $answer" >&3; return 1; }
}

# Protection

settings() { # <mode> [arrive] [open] [pages, as JSON]
    printf '{"mode":"%s","pages":["wordpress","secret_files"],"uploads":{"arrive":%s,"open":%s,"paths":[%s]}}' \
        "$1" "${2:-true}" "${3:-true}" "${4:-}"
}
off='{"mode":"off"}'
only_files() { printf '{"mode":"%s","uploads":{"arrive":true,"open":false,"paths":[]}}' "$1"; }
protect() { "$agent" protection apply "$1" <<<"$2" 2>&1; }
hour() { # <site> <reached|scripts|unchecked|refused>: all hours together
    "$agent" protection sums 0 </dev/null | python3 -Ic '
import json, sys
site = next((s for s in json.load(sys.stdin)["sites"] if s["site"] == int(sys.argv[1])), {"hours": {}})
hours = site["hours"].values()
if sys.argv[2] == "refused":
    print(sum(h.get("refused", {}).get("uploads", 0) for h in hours))
else:
    print(sum(h.get("files", {}).get(sys.argv[2], 0) for h in hours))' "$1" "$2"
}
says() { grep -q "\"$1\": *true" <<<"$("$agent" protection sums 0 </dev/null)"; }
newest() { # <site>: why the newest file was refused, and what it said to be
    "$agent" protection seen "$1" </dev/null | python3 -Ic '
import json, sys
files = json.load(sys.stdin).get("files", [])
print(files[-1]["why"], files[-1]["says"], files[-1]["path"]) if files else print("none")'
}
file_of() { echo "$units/$(name "$1")-web.php"; }
names_it() { grep -qF "php_value[auto_prepend_file] = $(file_of "$1")" "$units/$(name "$1")-web.conf"; }
is_checked() { refuses 1 /documents file marker.php; }
protect_slowly() { protect "$@" && sleep 3; } # long enough too
reload_acme() { # and long enough for the visitors to be counted
    systemctl reload acme-web.service && sleep 3
}
no_reload=/run/systemd/system/acme-web.service.d/sokmo-test.conf
fails_to_reload() {
    mkdir -p "${no_reload%/*}"
    # The empty line takes those of the unit away, or PHP would reload before the error.
    printf '[Service]\nExecReload=\nExecReload=/usr/bin/false\n' >"$no_reload"
    systemctl daemon-reload
}
reloads_again() {
    [[ -e $no_reload ]] || return 0
    rm "$no_reload"
    rmdir "${no_reload%/*}" 2>/dev/null || true
    systemctl daemon-reload
}
visitors_come() { # <how, as JSON>. A request that does not say it changes nothing.
    local field="$field,\"arrival\":$1"
    apply 1 "$(version_of 1)"
}
in_memory() { # PHP keeps a file in memory once somebody asked and the file is 2 seconds old
    sleep 3
    up 1 && up 1
}
take_right() { # <file>
    in_memory
    chmod 600 "$1"
}
is_good() { up 1 && is_checked && [[ -s $(file_of 1) ]]; }
pids() { systemctl show -p MainPID --value acme-web.service 'acme-worker@1.service'; }
state_of() { # every file of a site that Protection could touch
    local site
    site=$(name "$1")
    sha256sum "$units/$site"-web.{service,conf,socket} "$(site_file "$site")" 2>/dev/null || true
}

headers() { get "$1" "$2" -o /dev/null -D - | tr -d '\r' | tr '[:upper:]' '[:lower:]'; }
sandboxed() { grep -qx 'content-security-policy: sandbox' <<<"$(headers "$1" "$2")"; }
security_headers() { # <site> <path>: those that every answer has
    headers "$1" "$2" |
        grep -E '^(strict-transport-security|x-content-type-options|x-frame-options|referrer-policy):' | sort
}

# A change of the version, as the panel starts it
change_php() { # <version>
    local id answer
    id=$(new_id)
    printf '{"id":"%s","work":{"kind":"change_php","site":1,"owner":"owner-1","version":"%s","health_path":"/up"},"limits":{"seconds":1800,"memory_mib":1024,"file_mib":1024}}' \
        "$id" "$1" | "$agent" job start >/dev/null
    while answer=$("$agent" job status "$id" </dev/null) && [[ $(field state <<<"$answer") == running ]]; do sleep 1; done
    [[ $(field state <<<"$answer") == succeeded ]] || { echo "       $answer" >&3; return 1; }
}

empty_server() { # before anything is changed, and before the trap: the clean-up removes sites
    if compgen -G "$registry/*.json" >/dev/null; then
        echo "This server has sites. Use one you can throw away." >&2
        exit 1
    fi
    [[ -x $deployer ]] || { echo "Copy the deploy_site example to $deployer first." >&2; exit 1; }
}

set_up() {
    local version id
    mkdir -p "$work"
    echo "== PHP 8.4 and 8.5, and two sites with a form"
    for version in 8.4 8.5; do
        same "$version is installed" "$(job install "$version" | field state)" succeeded
    done
    before=$(left_behind)
    make_app
    (cd "$work/build/app" && forms)
    make_files
    serve_artifacts
    pack aaaaaaa
    for id in 1 2; do
        check "$(name "$id") is applied" apply "$id" "$(version_of "$id")"
        environment "$id" Proof | sed 's/^SESSION_DRIVER=.*/SESSION_DRIVER=file/' >"$work/env"
        check "its environment is saved" engine write-env "$id" <"$work/env"
        check "$(name "$id") is deployed" deploy "$id" aaaaaaa
        check "$(name "$id") answers" wait_for 30 up "$id"
        same "it has files to open" "$(get "$id" /fill)" ok
    done
}

arrives() {
    local path
    echo "== Off: everything reaches the app"
    check "a photo" saves 1 /photo photo good.png
    check "a script" saves 1 /documents file marker.php
    check "nobody opens an SVG as a page of nobody" fails sandboxed 1 /storage/a.svg

    echo "== On for acme and Watch for blog, under load"
    pids >"$work/pids"
    under_load "acme goes on" protect 1 "$(settings on true true '"/plugins/upload"')"
    under_load "blog watches" protect 2 "$(settings watch)"
    same "no process was started again" "$(pids)" "$(cat "$work/pids")"
    check "PHP of acme loads the file" names_it 1
    same "it belongs to root and nobody else can change it" "$(stat -c '%U %a' "$(file_of 1)")" "root 644"

    echo "== Files that arrive"
    check "On: a photo is saved" saves 1 /photo photo good.png
    check "On: a table is saved" saves 1 /documents file table.csv
    check "On: a drawing is saved" saves 1 /documents file drawing.svg
    check "On: words that say to be a photo are refused" refuses 1 /photo photo false.jpg
    same "and the server knows why" "$(newest 1)" "no_picture jpg /photo"
    check "On: a script is refused" refuses 1 /documents file marker.php
    same "and the server knows why" "$(newest 1)" "script php /documents"
    check "On: a photo with code in it is refused" refuses 1 /photo photo marked.png
    same "and the server knows why" "$(newest 1)" "code_in_picture png /photo"
    check "a page that may take scripts takes one" saves 1 /plugins/upload file marker.php
    check "but no file that changes how a server works" refuses 1 /plugins/upload file .user.ini
    same "and the server knows why" "$(newest 1 | cut -d ' ' -f 1)" server_file
    same "acme refused four" "$(hour 1 refused)" 4
    same "three reached its app, and one that opens with scripts" "$(hour 1 reached) $(hour 1 scripts)" "3 1"
    check "Watch: a script is saved" saves 2 /documents file marker.php
    check "Watch: a photo is saved" saves 2 /photo photo good.png
    same "Watch: one would be refused" "$(hour 2 refused)" 1
    same "Watch: one reached the app" "$(hour 2 reached)" 1
    check "no name and no content of a file is kept" fails grep -rqE 'marker|table|echo 1|only words' \
        "$registry/1.refused" "$registry/2.refused" /run/acme-web/uploads.log /run/blog-web/uploads.log
    same "what a person starts loads nothing" "$(as 1 php8.5 -r 'echo ini_get("auto_prepend_file");')" ""

    echo "== Files that somebody opens"
    for path in a.svg b.SVG c.html d.Html e.xml f.xhtml; do
        check "On: $path opens without scripts" sandboxed 1 "/storage/$path"
        check "Watch: $path opens as before" fails sandboxed 2 "/storage/$path"
    done
    for path in g.jpg h.pdf i.mp4 j.txt; do
        check "On: $path opens as before" fails sandboxed 1 "/storage/$path"
    done
    # Nginx calls these a download, and a browser does not look for another kind. Caddy says nothing.
    for path in k l.strange; do
        if grep -q '^content-type: application/octet-stream' <<<"$(headers 1 "/storage/$path")"; then
            check "On: $path is a download" has "$(security_headers 1 "/storage/$path")" nosniff
        else
            check "On: $path has no kind, and opens without scripts" sandboxed 1 "/storage/$path"
        fi
    done
    check "a page of the app is not touched" fails sandboxed 1 /form
    same "a drawing has all other headers" "$(security_headers 1 /storage/a.svg)" "$(security_headers 2 /storage/a.svg)"
    same "and there are some" "$(security_headers 1 /storage/a.svg | wc -l)" 4
}

changes() {
    local answer trial counted
    echo "== A deploy, with its trial"
    pack bbbbbbb
    counted=$(hour 1 reached)
    rm -f "$work/trial"
    # The settings of the trial are there only while it runs.
    while [[ ! -s $work/trial ]]; do cp /run/acme_trial.conf "$work/trial" || sleep 0.05; done 2>/dev/null &
    trial=$!
    disown
    under_load "a release goes live" deploy 1 bbbbbbb
    kill "$trial" 2>/dev/null || true
    check "it was tried first" grep -q '^try_release: Ok' "$work/deploy.log"
    check "the trial loaded the file too" grep -qF "= $(file_of 1)" "$work/trial"
    same "visitors get it" "$(get 1 /who)" "bbbbbbb php8.5 https 127.0.0.1"
    same "the trial was not counted" "$(hour 1 reached)" "$counted"
    check "the check goes on" is_good

    echo "== Another PHP version and back, under load"
    echo "       waiting for the end of the deploy's 40 seconds"
    sleep 41
    under_load "to 8.4" change_php 8.4
    check "the check goes on" is_good
    under_load "to 8.5" change_php 8.5
    check "the check goes on" is_good

    echo "== A restart keeps the count"
    counted=$(hour 1 refused)
    check "a script is refused" is_checked
    systemctl restart acme-web.service
    check "the site answers" wait_for 30 up 1
    same "it was counted" "$(hour 1 refused)" "$((counted + 1))"
    check "the check goes on" is_good
}

gone() {
    local file release live answer
    file=$(file_of 1)
    cp -p "$file" "$work/file"

    echo "== The file is gone"
    rm "$file"
    check "a reload brings it back" systemctl reload acme-web.service
    check "and is good" is_good
    rm "$file"
    check "a start brings it back" systemctl restart acme-web.service
    check "and is good" wait_for 30 is_good
    rm "$file"
    "$agent" php count </dev/null >/dev/null
    check "the count of every 5 minutes brings it back" cmp "$file" "$work/file"
    check "and is good" is_good
    echo '<?php // another one' >"$file"
    check "a deploy brings back one that somebody changed" deploy 1 aaaaaaa
    check "and is good" is_good

    echo "== The agent is missing"
    mv "$agent" "$agent.away"
    check "PHP reloads" systemctl reload acme-web.service
    check "PHP starts" systemctl restart acme-web.service
    check "and is good" wait_for 30 is_good
    rm "$file"
    check "without the file a reload is refused" fails systemctl reload acme-web.service
    # Processes that run have it in memory. New ones could not answer.
    check "and it still starts, with an empty one" systemctl restart acme-web.service
    check "the site answers" wait_for 30 up 1
    check "but checks nothing" saves 1 /documents file marker.php
    mv "$agent.away" "$agent"
    "$agent" php count </dev/null >/dev/null
    check "back again, the agent brings the file" cmp "$file" "$work/file"
    check "and PHP loads it" is_good

    echo "== The agent is an older one, which does not know the command"
    mv "$agent" "$agent.away"
    printf '#!/bin/sh\necho "Unknown operation" >&2\nexit 1\n' >"$agent"
    chmod 755 "$agent"
    check "PHP reloads" systemctl reload acme-web.service
    check "PHP starts" systemctl restart acme-web.service
    check "and is good" wait_for 30 is_good
    mv -f "$agent.away" "$agent"

    echo "== The agent is replaced again and again, as apt does it"
    : >"$work/replacing"
    while [[ -e $work/replacing ]]; do
        cp -p "$agent" "$agent.new" && mv -f "$agent.new" "$agent"
    done &
    disown
    answer=0
    for _ in {1..15}; do systemctl reload acme-web.service || answer=$((answer + 1)); done
    rm -f "$work/replacing"
    sleep 1
    rm -f "$agent.new"
    same "no reload of 15 was refused" "$answer" 0
    check "and is good" is_good

    echo "== The site cannot read the file"
    take_right "$file"
    under_load "a reload repairs it" reload_acme
    check "and is good" is_good
    # Nobody asked since that reload, so no process has the file in memory.
    systemctl reload acme-web.service
    chmod 600 "$file"
    "$agent" php count </dev/null >/dev/null
    check "the count of every 5 minutes repairs it" is_good
    same "everybody can read it" "$(stat -c '%U %a' "$file")" "root 644"

    echo "== Nobody can repair the file"
    check "acme gets its visitors through a proxy" visitors_come '{"proxies":["192.0.2.0/24"]}'
    cp -p "$registry/1.arrival" "$work/arrival"
    cp -p "$(site_file acme)" "$work/front"
    take_right "$file"
    chattr +i "$file"
    under_load "PHP reloads, and goes without it" reload_acme
    check "the site answers" up 1
    check "a script reaches the app" saves 1 /documents file marker.php
    check "and the server says so" says no_file
    under_load "a deploy goes on" deploy 1 bbbbbbb
    check "and its log says so" grep -q "PHP does not look at uploaded files now" "$work/deploy.log"
    check "a restart too" systemctl restart acme-web.service
    check "the site answers" wait_for 30 up 1
    under_load "Protection can still go from On to Watch" protect 1 "$(settings watch)"
    check "and back" protect 1 "$(settings on true true '"/plugins/upload"')"
    "$agent" configure </dev/null >/dev/null
    same "configure has nothing against it" "$("$agent" tuning status </dev/null)" ""
    chattr -i "$file"
    fails_to_reload
    "$agent" php count </dev/null >/dev/null 2>&1 || true
    check "PHP did not reload once, and the site answers" up 1
    check "it still checks nothing" saves 1 /documents file marker.php
    reloads_again
    "$agent" php count </dev/null >/dev/null
    check "the next count tries again, and the check begins by itself" is_good
    check "and the server says so" fails says no_file
    check "the server still knows how visitors arrive" cmp "$registry/1.arrival" "$work/arrival"
    "$agent" configure >/dev/null
    check "and so does the web server" cmp "$(site_file acme)" "$work/front"
    check "acme gets its visitors straight again" visitors_come '"direct"'
    check "and the server forgot the proxy" test ! -e "$registry/1.arrival"
    cp -p "$file" "$work/file"

    echo "== The file is damaged, and nobody can replace it"
    sleep 3
    echo '<?php (static function (' >"$file"
    chattr +i "$file"
    check "PHP starts without it" systemctl restart acme-web.service
    check "the site answers" wait_for 30 up 1
    check "and the server says so" says no_file
    "$agent" php count </dev/null >/dev/null 2>&1 || true
    check "the count leaves it so" up 1
    under_load "a deploy goes on" deploy 1 bbbbbbb
    chattr -i "$file"
    "$agent" php count </dev/null >/dev/null
    check "once it can be written, the check begins by itself" is_good
    check "with the right file" cmp "$file" "$work/file"

    echo "== PHP loses the damaged file, and does not reload at that moment"
    in_memory
    echo '<?php (static function (' >"$file"
    chattr +i "$file"
    fails_to_reload
    "$agent" php count </dev/null >/dev/null 2>&1 || true
    check "the pool goes without it" fails names_it 1
    check "PHP still has the check of before" is_checked
    reloads_again
    "$agent" php count </dev/null >/dev/null 2>&1 || true
    check "the next count tries again" saves 1 /documents file marker.php
    chattr -i "$file"
    "$agent" php count </dev/null >/dev/null
    check "once it can be written, the check begins by itself" is_good

    echo "== The file is damaged when Protection goes from Watch to On"
    check "acme goes to Watch" protect 1 "$(settings watch true false)"
    check "a script reaches the app" saves 1 /documents file marker.php
    in_memory
    echo '<?php (static function (' >"$file"
    under_load "acme goes to On" protect 1 "$(settings on true false)"
    check "and PHP refuses at once" is_checked

    echo "== The same when nothing changes for the web server"
    check "acme goes to Watch, with this check alone" protect 1 "$(only_files watch)"
    check "a script reaches the app" saves 1 /documents file marker.php
    in_memory
    cp -p "$(site_file acme)" "$work/front"
    echo '<?php (static function (' >"$file"
    under_load "acme goes to On" protect 1 "$(only_files on)"
    check "the web server has the same file" cmp "$(site_file acme)" "$work/front"
    check "the file on the server says On" grep -q "'mode' => 'on'" "$file"
    check "and PHP refuses at once" is_checked
    check "all settings are back" protect 1 "$(settings on true true '"/plugins/upload"')"

    echo "== Others can write to the file"
    chmod 664 "$file"
    check "a reload repairs it" systemctl reload acme-web.service
    same "only root can write to it" "$(stat -c '%U %a' "$file")" "root 644"
    # The first requests after a reload are slow, and visitors have to be counted.
    check "the site answers" up 1
    chmod 664 "$file"
    chattr +i "$file"
    under_load "Protection can still change" protect_slowly 1 "$(settings watch)"
    check "the site answers" up 1
    chattr -i "$file"
    check "and back" protect 1 "$(settings on true true '"/plugins/upload"')"
    check "the check is good" is_good
    cp -p "$file" "$work/file"

    echo "== Nobody can repair the file, and nobody can take it from PHP"
    live=$(live 1)
    take_right "$file"
    chattr +i "$file" "$units/acme-web.conf"
    check "a reload is refused" fails systemctl reload acme-web.service
    check "and PHP goes on" up 1
    under_load "a deploy fails" fails deploy 1 aaaaaaa
    check "it says why" grep -q "PHP cannot use the file that checks uploaded files" "$work/deploy.log"
    check "and went back" grep -q '^RolledBack {' "$work/deploy.log"
    same "the release before it serves" "$(live 1) $(get 1 /who)" "$live $live php8.5 https 127.0.0.1"
    chattr -i "$file" "$units/acme-web.conf"
    "$agent" php count </dev/null >/dev/null
    check "the count brings all of it back" is_good
    check "and PHP reloads" systemctl reload acme-web.service

    echo "== The same with a damaged file"
    in_memory
    echo '<?php (static function (' >"$file"
    chattr +i "$file" "$units/acme-web.conf"
    check "a reload is refused" fails systemctl reload acme-web.service
    check "and PHP goes on" is_checked
    under_load "a deploy fails" fails deploy 1 aaaaaaa
    check "it says why" grep -q "PHP cannot use the file that checks uploaded files" "$work/deploy.log"
    same "the release before it serves" "$(live 1) $(get 1 /who)" "$live $live php8.5 https 127.0.0.1"
    chattr -i "$file" "$units/acme-web.conf"
    "$agent" php count </dev/null >/dev/null
    check "the count brings all of it back" is_good

    echo "== The agent hangs"
    mv "$agent" "$agent.away"
    printf '#!/bin/sh\nexec sleep 300\n' >"$agent"
    chmod 755 "$agent"
    check "PHP reloads after half a minute" systemctl reload acme-web.service
    answer=$SECONDS
    check "PHP restarts too" systemctl restart acme-web.service
    check "and the site answers" wait_for 30 up 1
    answer=$((SECONDS - answer))
    echo "       after $answer s"
    check "within a minute" test "$answer" -lt 60
    check "the file is still good" is_checked
    mv -f "$agent.away" "$agent"
    check "and is good" is_good

    echo "== It cannot read the file any more in the middle of a deploy"
    release=ccccccc
    pack "$release"
    # As soon as the new release is live, and before PHP is asked for it.
    python3 -Ic '
import os, sys, time
link, new, file = sys.argv[1:]
end = time.time() + 120
while time.time() < end:
    if os.path.basename(os.readlink(link)) == new:
        os.chmod(file, 0o600)
        break' "$(base 1)/current" "$release" "$file" &
    disown
    under_load "the deploy repairs it" deploy 1 "$release"
    same "the new release serves" "$(live 1) $(get 1 /who)" "$release $release php8.5 https 127.0.0.1"
    check "and is good" is_good
    same "everybody can read it" "$(stat -c '%U %a' "$file")" "root 644"

    echo "== The app has a file of its own"
    pack ddddddd own_file
    check "it is deployed" deploy 1 ddddddd
    check "its file is loaded" has "$(headers 1 /who)" "x-first: yes"
    check "nobody looks at what arrives" saves 1 /documents file marker.php
    check "and the server says so" says own_prepend
    check "a release without it" deploy 1 "$release"
    check "the check begins by itself" is_good
    check "and the server says so" fails says own_prepend
    pack eeeeeee wrong_file
    under_load "named through the live release, it does not pass its trial" fails deploy 1 eeeeeee
    check "and the deploy says why" grep -q "the app names in public/.user.ini" "$work/deploy.log"
    same "the release before it serves" "$(live 1)" "$release"
}

cpu() { systemctl show acme-web.service -p CPUUsageNSec --value; }
measure() { # "<ms for the visitor> <microseconds of PHP>" for a photo of 1.4 MB, and the same for a page without one
    local before after page=$work/jar.cost token took
    token=$(get 1 /form -c "$page" | sed -nE 's/.*name="_token" value="([^"]+)".*/\1/p')
    before=$(cpu)
    took=$(for _ in {1..40}; do
        get 1 /photo -b "$page" -F "_token=$token" -F "photo=@$sent/good.png" -o /dev/null -w '%{time_total}\n'
    done | awk '{ sum += $1 } END { printf "%.1f", sum / NR * 1000 }')
    after=$(cpu)
    printf '%s %s | ' "$took" "$(((after - before) / 40 / 1000))"
    before=$(cpu)
    took=$(for _ in {1..500}; do get 1 /who -o /dev/null -w '%{time_total}\n'; done |
        awk '{ sum += $1 } END { printf "%.2f", sum / NR * 1000 }')
    after=$(cpu)
    echo "$took $(((after - before) / 500 / 1000))"
}
cost() {
    local mode _
    echo "== What it costs: a photo of 1.4 MB | a page without a file (ms for the visitor, microseconds of PHP)"
    : >"$work/cost"
    # Each comes once at every place, so that a server which gets slower or faster favours none.
    for mode in off watch on on off watch watch on off; do
        protect 1 "$(settings "$mode")" >/dev/null
        # The first requests after a reload fill the memory of PHP. The reload can close one of them, see `visit`.
        for _ in {1..40}; do get 1 /who -o /dev/null || true; done
        saves 1 /photo photo good.png
        echo "$mode $(measure)" | tee -a "$work/cost" | sed 's/^/       /'
    done
    awk '{ n[$1]++; a[$1] += $2; b[$1] += $3; c[$1] += $5; d[$1] += $6 }
        END { for (m in n) printf "       %-5s on average %.1f %.0f | %.2f %.0f\n", m, a[m] / n[m], b[m] / n[m], c[m] / n[m], d[m] / n[m] }' \
        "$work/cost"
}

goes_off() {
    local file
    file=$(file_of 1)
    echo "== One part alone, and Off again"
    protect 1 "$(settings on false true)" >/dev/null
    check "without the look at what arrives, a script is saved" saves 1 /documents file marker.php
    check "and a drawing still opens without scripts" sandboxed 1 /storage/a.svg
    protect 1 "$(settings on true false)" >/dev/null
    check "the other way round, a script is refused" is_checked
    check "and a drawing opens as before" fails sandboxed 1 /storage/a.svg

    pids >"$work/pids"
    under_load "acme goes off" protect 1 "$off"
    check "blog goes off" protect 2 "$off"
    same "no process was started again" "$(pids)" "$(cat "$work/pids")"
    check "a script reaches the app" saves 1 /documents file marker.php
    same "acme has its old files, byte by byte" "$(state_of 1)" "$(cat "$work/before1")"
    same "blog too" "$(state_of 2)" "$(cat "$work/before2")"
    check "old processes of PHP can still have the file" test -e "$file"
    echo "       waiting a minute, until no process can want it"
    sleep 62
    "$agent" php count </dev/null >/dev/null
    check "then it goes" test ! -e "$file"
    check "and that of blog" test ! -e "$(file_of 2)"
    check "PHP reloads without it" systemctl reload acme-web.service
    check "and answers" up 1

    echo "== Somebody else has a file with this name"
    file=$(file_of 2)
    echo '<?php // mine' >"$file"
    check "the check does not go on" fails protect 2 "$(settings on)"
    "$agent" php count </dev/null >/dev/null
    same "the file is as it was" "$(cat "$file")" '<?php // mine'
    same "and so are those of blog" "$(state_of 2)" "$(cat "$work/before2")"
    rm "$file"
    check "without it, the check goes on" protect 2 "$(settings on)"
}

all() {
    local before='' id
    empty_server
    exec 3>&1
    trap clean_up EXIT
    set_up
    for id in 1 2; do state_of "$id" >"$work/before$id"; done
    arrives
    changes
    gone
    cost
    goes_off

    echo "== Removal, with the check on"
    check "acme goes on once more" protect 1 "$(settings on)"
    check "acme is removed" remove 1
    # As after a power cut: the settings are saved, and nothing else.
    check "blog goes off" protect 2 "$off"
    echo '<?php // mine' >"$(file_of 2)"
    (umask 077 && settings on >"$registry/2.protection")
    check "blog is removed" remove 2
    same "and a file that is not from Sokmo stays" "$(cat "$(file_of 2)")" '<?php // mine'
    rm "$(file_of 2)"
    stop_artifacts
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

clean_up() {
    # Also when a check was cut off while the agent was away.
    if [[ -e $agent.away ]]; then mv -f "$agent.away" "$agent"; fi
    chattr -i "$(file_of 1)" "$units/acme-web.conf" 2>/dev/null || true
    reloads_again
    rm -f "$work/replacing" "$agent.new"
    clean
}

before_reboot() {
    local before=''
    empty_server
    exec 3>&1
    set_up
    check "acme goes on" protect 1 "$(settings on)"
    check "it is good" is_good
    hour 1 refused >"$work/refused"
    # Not counted yet when the server goes down.
    check "one more is refused" is_checked
    rm "$(file_of 1)"
    check "blog goes on" protect 2 "$(settings on)"
    chmod 600 "$(file_of 2)"
    if ((failures)); then result; fi
    echo "One file is gone now, and blog cannot read the other. Restart the server, and then run: $0 $agent after-reboot ${3:-}"
}

after_reboot() {
    exec 3>&1
    [[ -s $work/refused ]] || { echo "Run before-reboot first." >&2; exit 1; }
    trap clean_up EXIT
    check "the site answers" wait_for 90 up 1
    check "its file is there again, and works" is_good
    check "blog answers" wait_for 30 up 2
    check "and can read its file again" refuses 2 /documents file marker.php
    # The one from before the restart, and the one of the line above.
    same "no refused file was forgotten" "$(hour 1 refused)" "$(($(cat "$work/refused") + 2))"
    result
}

case "${2:-}" in
all) all ;;
before-reboot) before_reboot "$@" ;;
after-reboot) after_reboot ;;
clean) clean_up ;;
*) usage ;;
esac
