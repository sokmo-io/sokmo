# 0034: Files that visitors send

2026-12-25. For [#693](https://github.com/sokmo-io/sokmo/issues/693).

**Decision.** [Protection](0033-protection.md) has one more check, `uploads`, with two parts. On a PHP site PHP looks at each file before the app gets it (`arrive`). On every site a file below `/storage` opens without scripts when it can have some (`open`). Both follow the mode of the site, and each can be turned off alone.

**Why.** The web server never runs a file that a visitor sent, so this is a second net. It catches what the first one cannot: a script that waits for a mistake somewhere else, a photo with code in it, and an SVG that runs as a page of the site and acts as whoever opens it.

**When anything of this fails, the file passes** and is counted as not checked.

## When a file arrives

`crates/sokmo-engine/src/uploads/uploads.php` looks at the files of a request. A refused file becomes a failed upload, so the app says it in its own words ("The photo failed to upload."). The file is only read: never run, included or given to a program.

| Reason | Refused | Can be allowed for a page |
|---|---|---|
| `script` | a name that ends like a PHP script | yes |
| `code_in_picture` | a picture with PHP code in it | yes |
| `no_picture` | it says that it is a picture, and is none | yes |
| `server_file` | `.htaccess`, `.htpasswd`, `.user.ini` | **never** |

**PHP loads it with `auto_prepend_file`.** PHP answers **nothing** when that file is missing, so most of the work is about this one file:

- **One file for a site**, `/etc/systemd/system/<site>-web.php`, beside the pool: the library and the settings in one, owned by root. Two files could disagree.
- **It is there before PHP names it, and goes after PHP forgot it.** It is written first and stays when a change goes back. After Off, old processes of PHP can want it for some seconds, so the count of every 5 minutes removes it when the pool has been without it for a minute.
- **The unit of the site is the place where that is certain**, because every start and reload goes through it: a deploy, another PHP version, a package update, a restart of the server, a person. `ExecStartPre` and the first `ExecReload` let the agent put back a file that is gone or changed. The agent can be missing, older, just being replaced or too slow (30 seconds, of the 90 that a start may take), and that stops nothing. The reload is refused in two cases, and the PHP that runs goes on: the agent says that the pool names a damaged file and that it could repair neither, or the site's own user cannot read the file.
- **The pool names the file only while PHP can load it**: root wrote it, everybody can read it, and its text is the new one or the last good one. A damaged file would end every request with an error. One function decides that for everybody who writes a pool (`files::pool` in the agent), so also after a power cut in the middle of a change. Whoever needs the file repairs it first: what is in it, its owner and its mode. When nobody can, for example on a full disk, PHP goes without the check, the page says so, and the count of every 5 minutes tries again. Other changes of the site do not wait for that.
- **A reload that PHP owes is written down.** Before the agent replaces the file or takes its name from the pool, it makes `/var/lib/sokmo/sites/<id>.unloaded`, and only a reload that succeeded removes it. While it is there, every change of the site and every count reloads PHP. A checksum of what PHP has loaded would not do: PHP can load a damaged file, and then the same good text comes back.
- **Visitors and the way back are more important than the check.** Neither a start nor a command of a deploy is refused because of the file. Without the agent, a start makes a file that checks nothing, but only when the pool names one that is not there. When the reload that is owed cannot be written down, such as on a full `/var`, a start and a reload repair the file all the same, because PHP reads it right after. Only when neither the file nor the pool can be written is the reload refused. That ends a deploy as failed, because the next start could not answer. The way back then goes on without the reload, since the PHP that runs serves the older release too.
- **A file of somebody else with this name stays.** The check does not go on, and says why. The agent replaces and removes only what its record or the first lines of the file call its own, and one function alone removes it (`files::remove`). A file that was left out is not remembered as its own. One that is known as its own, and that the agent cannot read for any reason, counts as damaged.
- **On and Off reload PHP, and never restart it.** No worker, scheduler or terminal loads the file.

**An app with a file of its own keeps it.** The pool sets `php_value` and not `php_admin_value`, so a file that the app names in `public/.user.ini` wins, from the first request after a deploy. Then nobody looks at what arrives. The agent says so with its numbers, also while no check is on, and the page shows why. A file that `php.ini` names for the whole server is loaded by ours.

**The trial of a release** has the same pool and loads the file too. It asks only for the health page, which sends no file, so it counts nothing.

## When somebody opens a file

The answer gets `Content-Security-Policy: sandbox`. The browser then runs no scripts in it, and treats it as a page of nobody, so it cannot act as whoever is signed in. The header [cannot stand in the page itself](https://www.w3.org/TR/CSP3/#directive-sandbox), so the web server sends it.

- **By the type that is sent**, not by the name: HTML, SVG and every other XML. So `.SVG` is no way around it. A file without a known ending gets it too when the web server names no type. Nginx sends such a file as a download, with `nosniff`.
- A stored answer (`304`) has no type. There the ending decides, in small or large letters.
- **It is added, and replaces nothing.** With [several policies each one counts](https://www.w3.org/TR/CSP3/#multiple-policies), so a policy of the app can only become stricter. The other security headers stay as they are.
- Pictures, PDF, video and text open as before. So does everything outside `/storage`, and a page of the app below it.
- **Only with On.** There is nothing to count, so Watch changes nothing.

## What is kept

PHP writes lines to `/run/<site>-web/uploads.log`, in memory and at most 256 KB. The agent takes them every 5 minutes, and `ExecStopPost` before systemd removes the folder. A line has the time, the reason, the page without `?`, the ending, the size and the address. **Never the name of the file or what is in it.** The site's user can write there too, so the agent takes nothing from it as it is. Each request ends with the sums of all its files, and only 20 files get a line of their own. The place that is counted is saved together with the sums, so a log that could not be emptied is not counted twice. The agent asks for the lock of the log and never waits for it, because the site's user could keep it for ever. The rows are those of Protection: 14 days on the server, and sums for each hour in the panel, for 90 days and without addresses. The newest 20 refused files are kept one by one, for whoever looks at the page. Each says whether it was refused or only counted, because the panel can have another mode for some minutes than the server.

Files sent = reached + with scripts + not checked + refused. No file is in two of them. **A refused file is not a refused request**: the app gets the request, with a failed upload in it. So the picture counts requests only, and files have a card of their own.

A page that may take scripts is a path, or a path with `/*` for the page itself and everything below it. A path with a `.` or `..` part, `%` or another character that a browser would write as `%…` is never allowed, because it can mean another page elsewhere. PHP, the panel and its page read this in the same way: `tests/uploads/allowed-pages.json` has the examples for all three.

## What it costs

Measured on a server with one processor and 1 GB of memory, in PHP itself, for one request: nothing that can be measured without a file (below 0.001 ms), 0.1 ms for a photo of 100 KB, 0.5 ms for 1.4 MB and 3 ms for 8 MB. Watch and On cost the same. For the visitor the difference is smaller than the noise.

## Turned down

- **A check in the web server.** It sees one body for a whole form, and would have to read every upload twice.
- **An extension of PHP**: a build for each version, and an error in it ends PHP itself.
- **Search in documents.** Zip packs its text, so a search misses nearly all of it, and hits people who send code on purpose.
- **A list of known viruses**: another program, and a daily list for every server.

## To add a rule

One entry in `$rules` of `uploads.php`. Add a bad **and** a harmless example to `tests/uploads/check.php`. When it refuses, the agent has to know its reason too (`refusal` in `protection/files.rs`, `Refusal` in the engine), and a reason that an older agent does not know is not counted there.

## What stays

- When somebody with root takes away the right to read the file, and no visitor came since PHP started or reloaded, PHP answers with an error until the next count, start, reload or deploy repairs it: at most 5 minutes. Once one visitor came, PHP has the file in memory.

## Not in this part

- PHP files that are on the disk already, code that cannot be changed, and commands that PHP may start.
- Files that do not come as a form: in JSON, straight to a bucket, or with a real `PUT`. Files that come in parts.
- Rust and Go apps get their files without a look. Only `open` works there.

`scripts/test-agent-uploads.sh <agent>` proves this on a real server with a Laravel form.
