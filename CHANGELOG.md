# Changelog

All notable changes to Sokmo. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).
The panel has no stable release yet: `v0.2.0-rc.17` is a candidate for tests, with everything under Unreleased up to
its tag. The server agent (`sokmo-agent`, installed as root from apt.sokmo.io) is versioned on its own: every version
has an entry under [sokmo-agent](#sokmo-agent) and a GitHub release, and CI refuses an agent version without one.

## [Unreleased]

**Does your queue keep up?** The Queue page of a site now answers that in one sentence, with at most one button that
helps: restart the workers, change their queues, or see what failed. A picture below shows the way of a job, and its line
breaks where no worker takes the jobs. When Sokmo does not know something, it says so and does not call the queue healthy.
The page refreshes when you open it and shows reserved jobs separately. You can restart workers after the first deploy
([#946](https://github.com/sokmo-io/sokmo/issues/946)).

**Dollar signs and backslashes in database logins.** For Rust and Go sites, the login check now reads `\$` as a dollar
sign outside quotes and fills in `$NAME` from earlier lines in `.env`. For Rust it also reads the other escapes outside
quotes as the app does ([#1464](https://github.com/sokmo-io/sokmo/issues/1464),
[#1466](https://github.com/sokmo-io/sokmo/issues/1466)).

**The Updates page of a server counts less.** It names up to 100 older entries and then says "More than 100 older
entries". The page no longer reads a long history only to count it ([#1436](https://github.com/sokmo-io/sokmo/issues/1436)).

**A new site needs a server that answers.** The form shows which servers do not answer and skips them.
If the site or its database would go on one of them, Sokmo says which one and chooses no other for you. It looks again
every 15 seconds, goes on when the server answers, and keeps what you typed
([#1446](https://github.com/sokmo-io/sokmo/issues/1446)).

**Your choice stays, and no push is lost.** In some rare cases older code could replace a release that you had put live,
or a push started no build, for example when you pushed in the seconds after a rollback. Now Sokmo also uses GitHub's
own time to tell which came first. **Deploy now** offers older code only while that is live
([#808](https://github.com/sokmo-io/sokmo/issues/808), [#809](https://github.com/sokmo-io/sokmo/issues/809),
[#810](https://github.com/sokmo-io/sokmo/issues/810)).

**Choosing a server for a new site.** When you ask over MCP, Sokmo still lists every choice and says which servers
do not answer now. You can choose another or try again later. `list_servers` gives such a server the status
`unreachable`, and `new_site_refusal` says why a server takes no new site ([#1442](https://github.com/sokmo-io/sokmo/issues/1442)).

**Keep references in site settings.** Changing the main domain preserves the path in `APP_URL`. Editing another
setting leaves an unreadable `DATABASE_URL` and the old login alone. Before moving a PHP queue, Sokmo asks for
the retry time if it cannot carry it over ([#1282](https://github.com/sokmo-io/sokmo/issues/1282)).

**The same thing looks the same everywhere.** "Change" is a button with a border on every card, ages are written one
way, and the names of servers stand in the font for code. "Add a server" and "Add sites" on a project are buttons too
([#1443](https://github.com/sokmo-io/sokmo/issues/1443)).

**Keep a server for Sokmo.** On the server that runs Sokmo, an owner or admin can turn off **New sites** in Settings.
Sites already there keep running. MCP still lists the server and shows whether it accepts new sites.
Turn it back on at any time ([#455](https://github.com/sokmo-io/sokmo/issues/455)).

**A change without an answer says so.** When the connection breaks while you save, Sokmo says that it could not confirm
the change, and asks you to check whether it is there before you try again. The message stays until you close it, also in
an open dialog, and what you typed stays too ([#1450](https://github.com/sokmo-io/sokmo/issues/1450)).

**Restoring MySQL by hand says where to run it.** The steps for a backup of MySQL or MariaDB now say to sign in to the
database server as `root`, as those for PostgreSQL do. Without that, the commands ended with "Access denied"
([#1445](https://github.com/sokmo-io/sokmo/issues/1445)).

**Sheets and messages follow your finger at once.** On a phone you can take a sheet while it still opens, or a message
while it slides back, and it goes on from where it is instead of jumping. The dialogs for the branch, the health path,
the main domain and PHP now close as smoothly as the others
([#1435](https://github.com/sokmo-io/sokmo/issues/1435)).

**See what happened to a push.** Did you push, and no deploy came? The Deployments page of a site now lists the last
pushes from GitHub, and one sentence says why a push started nothing. For example: "This push went to next. The site
deploys main." ([#1392](https://github.com/sokmo-io/sokmo/issues/1392)).

**A deploy that waits says why.** After a minute in the queue its page says what Sokmo knows: another deploy runs on that
server, the deploy waits for its turn, or the program that starts deploys has stopped giving signs of life. For the last
one it shows the command that starts it again ([#1393](https://github.com/sokmo-io/sokmo/issues/1393)).

**Sokmo asks a new server for its memory at once.** It no longer waits up to a minute after the server is ready. The
form for a new site then knows whether another database program fits and where your app can be built
([#1384](https://github.com/sokmo-io/sokmo/issues/1384)).

**More pages with one look.** A project shows which deployment serves your site now and which ones it replaced. The
choices on "Add a server" are white like other cards, and "Revoke" for an access token looks like a button. The demo
shows the preview of a status page ([#1416](https://github.com/sokmo-io/sokmo/issues/1416)).

**The form for a new site says what is missing.** When the branches could not be loaded, it says so beside the button. It
shows where your app is built once you chose a server, and for an older agent it says how the new one comes
([#1451](https://github.com/sokmo-io/sokmo/issues/1451)).

**Changing the PHP version says what happens.** The button is now "Change to PHP 8.6" and no longer "Try PHP 8.6". The
dialog shows what Sokmo does: it starts the new version beside the old one, opens the health page, and moves the site
only when that works ([#1414](https://github.com/sokmo-io/sokmo/issues/1414)).

**The light theme looks right on every page.** You can see which option is chosen in logs, filters and charts. Menus stay
inside their card, and cards and messages have one colour and the same space. Redis has its own logo
([#1413](https://github.com/sokmo-io/sokmo/issues/1413)).

**Each icon means one thing.** A cube stands for deployments and releases, a rocket for the button Deploy, a puzzle piece
for packages and extensions, and a hammer for the build. Tooltips of the menu show the name only, without the keyboard
shortcut ([#1412](https://github.com/sokmo-io/sokmo/issues/1412)).

**The steps of a deploy fit on the page.** A site that is built on its own server has 15 steps or more, and they ran out
of the card. The Overview now shows one bar with the longest steps by name, and a running deploy puts its steps in rows
([#1411](https://github.com/sokmo-io/sokmo/issues/1411)).

**The page Deploys is now called Deployments,** the name that it already had in the menu of a site. Its address stays the
same ([#1410](https://github.com/sokmo-io/sokmo/issues/1410)).

**The font for code is for code only.** Commits, addresses and commands keep it. States, times and counts are in the
normal font, so they are easier to read ([#1409](https://github.com/sokmo-io/sokmo/issues/1409)).

**Pages look more alike.** Cards stand the same distance apart on every page, names of rows are in normal letters, and
the buttons on the Security page stand at the right ([#1407](https://github.com/sokmo-io/sokmo/issues/1407)).

**Long names stay readable.** Long domains, server names and commit titles go on in the next line, in dialogs, on
Overview and Projects, under "Down now" and in the DNS record to copy ([#1452](https://github.com/sokmo-io/sokmo/issues/1452)).

**On a phone, a row answers as soon as you press it.** The whole row of a site, a server or a deploy changes colour, not
only the name in it. Two quick taps on a button no longer zoom the page; two fingers still do
([#1405](https://github.com/sokmo-io/sokmo/issues/1405)).

**A deploy says which step it left out.** A server with too little free memory cannot try a new release beside the
live site, so Sokmo checks it right after the switch. The steps of the deploy now show **skipped** there, and a press
on it shows the reason ([#1391](https://github.com/sokmo-io/sokmo/issues/1391)).

**Servers, sites and projects open faster from their lists.** The panel fetches a page when the pointer rests on its
name, so the click only has to show it. When the sidebar folds, its links stay where they are, and search stands below
them ([#1402](https://github.com/sokmo-io/sokmo/issues/1402)).

**The recovery file says what to save when sites run on the server of the panel.** Those sites stop when you switch that
server off, so it names their databases, uploaded files and `.env` first. Choose **Download the file** again to get the
new text ([#1399](https://github.com/sokmo-io/sokmo/issues/1399)).

**Look at a restored database before you switch to it.** While the copy waits, **Backups** shows its name and how to open
it with a personal login. This needs PostgreSQL and agent 0.24.0, and PostgreSQL 16 or later on a database server of its
own ([#1305](https://github.com/sokmo-io/sokmo/issues/1305)).

**Same server as Sokmo** now works with 1 GB of memory, which is enough for a small app. 2 GB stays our suggestion
([#493](https://github.com/sokmo-io/sokmo/issues/493)).

**Sokmo now runs on Laravel for Rust 0.7.** Sign-in, its limits and your sessions stay as they were
([#1380](https://github.com/sokmo-io/sokmo/issues/1380)).

**With one server that also runs the panel, Sokmo opens Sites after you sign in.** A row above the list shows the
server and how it is, and leads to its page. **Overview** stays in the menu
([#493](https://github.com/sokmo-io/sokmo/issues/493)).

**Server and site pages still open after an update goes back.** A database program in a state that only a newer version
knows shows as **Unknown**, and the other programs keep working. Answers for visitors that this version cannot read stay
as they are until you update Sokmo ([#1280](https://github.com/sokmo-io/sokmo/issues/1280)).

**On the server of the panel, the form for a new site suggests PostgreSQL when the app names no database.** It runs there
already, so nothing is installed and memory stays free. You can still choose another one
([#493](https://github.com/sokmo-io/sokmo/issues/493)).

**Sites can run on the server of the panel.** The first question is where your website runs. Choose **Same server
as Sokmo** and Sokmo prepares it in about a minute, without a second server and without a command. **Add a server** asks
the same question the first time, and then goes on to the code of your site. You can add more servers later.
The panel's own server cannot be removed
([#493](https://github.com/sokmo-io/sokmo/issues/493)).

**A restart of the server lets the panel finish first.** With sites on the same server, the panel's workers end their
work before SSH, the web server, the databases and the sites stop ([#493](https://github.com/sokmo-io/sokmo/issues/493)).

**Sites leave room for the panel.** When both run on one server, Sokmo keeps 256 MiB for the panel when it
works out how many PHP sites fit and whether another database program can run there
([#493](https://github.com/sokmo-io/sokmo/issues/493)).

**Server and site pages still open after an update goes back.** A step of the agent switch or a place to build that
the older version does not know shows as **Unknown**. New pushes wait until you choose where to build. Builds that
were sent and deploys that wait go on. An unknown agent switch holds up work for at most 185 minutes, and a first
setup that stopped there can be removed ([#1280](https://github.com/sokmo-io/sokmo/issues/1280)).

**The site page still opens after an update goes back.** A process kind or status the older version does not know
shows as **Unknown** ([#1280](https://github.com/sokmo-io/sokmo/issues/1280)).

**Site Settings still opens after an update goes back.** An unfamiliar main domain change shows as **Unknown**
and holds up only that site for at most 45 minutes ([#1280](https://github.com/sokmo-io/sokmo/issues/1280)).

**The pages of a PHP site still open after an update goes back.** A PHP change the older version cannot read shows as
**Unknown**. Sokmo keeps the version installed, and other sites wait at most two hours after the job was sent
([#1280](https://github.com/sokmo-io/sokmo/issues/1280)).

**Redis still opens after an update goes back.** A change the older version cannot read shows as **Unknown**.
Builds and weekly restore tests of other sites wait at most two hours after the job was sent
([#1280](https://github.com/sokmo-io/sokmo/issues/1280)).

**New site and Project still open after an update goes back.** A server pair that the older version cannot read
shows as **Unknown**. Sokmo still closes unused firewall openings from connection tests
([#1280](https://github.com/sokmo-io/sokmo/issues/1280)).

**Database and Tuning still open after an update goes back.** A change that the older version cannot read shows as
**Unknown** and no longer stops recovery for other sites and servers
([#1280](https://github.com/sokmo-io/sokmo/issues/1280)).

**Deployments, Backups and Notifications still open after an update goes back.** A build that the older version cannot
read keeps the next build on its server waiting for two hours at most
([#1280](https://github.com/sokmo-io/sokmo/issues/1280)).

**A site in a language that this version does not know no longer breaks the other pages.** After going back to an older
version of Sokmo, its page says that Sokmo has to be updated, and nothing works on it until then. Taking away SSH access
still works ([#1280](https://github.com/sokmo-io/sokmo/issues/1280)).

**The deploy log no longer warns about a domain behind Cloudflare.** The line that another server can answer appears only
when the records surely lead somewhere else ([#1350](https://github.com/sokmo-io/sokmo/issues/1350)).

**A connection that breaks no longer fails a deploy.** Sokmo tries to download that part of the release again, up to
three times ([#1343](https://github.com/sokmo-io/sokmo/issues/1343)).

**New recovery codes without a new authenticator app.** Settings → Security has **Get new codes**. The old codes stop
working at once, and the new ones are shown once to copy or download
([#1346](https://github.com/sokmo-io/sokmo/issues/1346)).

**The Memory card names the part of the panel.** When the panel and the sites share a server, the Databases tab shows
what Sokmo's own panel uses, beside the databases and the sites. Needs agent 0.22.0
([#493](https://github.com/sokmo-io/sokmo/issues/493)).

**Sokmo tells you before a certificate ends.** Certificates renew by themselves. When one has a week or less left,
the new alert "Certificate ends soon" says which domain, until when, and what to check. A second message comes when it
is good again. Channels that hear "Site down" get it by themselves
([#1338](https://github.com/sokmo-io/sokmo/issues/1338)).

**DNS records are easier to add.** Name and value have their own Copy button, and the page says what to enter when your
DNS provider adds the domain by itself. A new site behind Cloudflare is no longer told that its domain leads to another
server ([#1336](https://github.com/sokmo-io/sokmo/issues/1336)).

**A site in a language that only a newer version knows no longer stops the others.** After you go back to the previous
version, checks, backups, restores, setups, builds and deploys go on for all other sites. That site is left as it is,
and the daily summary says that it was not checked. Database addresses on its server can be changed again after the
update. Work that waited for it may have to be started again after the next update
([#1280](https://github.com/sokmo-io/sokmo/issues/1280)).

**A server that was set up with other choices says which ones.** When the last step of a setup finds another role or web
server than you picked, it names what is there and says to add the server again with it
([#1298](https://github.com/sokmo-io/sokmo/issues/1298)).

**A panel of your own runs in Docker.** Without `SOKMO_DEMO` the image opens an empty panel, keeps its data in a volume
and prints the link for your account. To add servers it needs an `https://` address in front of it: see
[docs/docker.md](docs/docker.md) ([#851](https://github.com/sokmo-io/sokmo/issues/851)).

**When the PostgreSQL database of a site is gone, Sokmo restores the backup without it.** The failed restore offers
**Restore into a new database**, and after you switch, the site uses that database under its old name. It needs
sokmo-agent 0.22.0 ([#1302](https://github.com/sokmo-io/sokmo/issues/1302)).

**The demo runs on your own computer with one command.** From `v0.2.0-rc.14` on, each version comes with an image for ARM
and x86-64 at `ghcr.io/sokmo-io/sokmo`. It holds the panel and its database, and nothing stays when it stops
([#851](https://github.com/sokmo-io/sokmo/issues/851)).

**A panel can open as a demo.** With `SOKMO_DEMO=true` the example servers and sites open without a sign-in, nothing can
be changed and no server is reached. A panel without the example team still asks people to sign in. Its servers, backups,
logs, databases and queues have a past to look at (`sokmo db:seed demo_past`)
([#851](https://github.com/sokmo-io/sokmo/issues/851)).

**A server that was removed from Sokmo can be connected again.** Sokmo recognises it before anything is installed, says
what stays on it, and replaces the old key only after you agree
([#1298](https://github.com/sokmo-io/sokmo/issues/1298)).

**Restoring a PostgreSQL backup by hand now goes on until your app uses the data.** The steps end with a clear word when
the restore worked, and show how to switch, how to go back and how to remove what is left. Restore also says at once
when the server does not answer ([#1300](https://github.com/sokmo-io/sokmo/issues/1300)).

**After you switch a site to a restored database, the page keeps telling you to deploy.** This happens when a deploy ran
migrations after that backup, and it ends with the next successful deploy. The switch dialog also says what happens to
waiting jobs and, when the site has Redis, to its cache and queue
([#1305](https://github.com/sokmo-io/sokmo/issues/1305)).

**A restore that fails because of the database says so.** When PostgreSQL, MySQL or MariaDB is stopped, or the site's
database is gone or cannot be read, the page names that and what to do, and a weekly test does not count the backup as
broken ([#1302](https://github.com/sokmo-io/sokmo/issues/1302)).

**The recovery file is enough to come back.** It names the settings that you added to the panel, without their values,
and says which to leave out at first and what to do when a passkey does not work at a new address. The card asks for a
new file when those names change, and a restore stops before it changes anything when the panel cannot use its settings
([#1304](https://github.com/sokmo-io/sokmo/issues/1304)).

**A server that lost Sokmo's key can be repaired.** Its Access tab shows owners and admins one command that puts the
public key back, and the alert leads there ([#1301](https://github.com/sokmo-io/sokmo/issues/1301)).

**The page of a server that does not answer says why, and what to do.** A changed host key or a refused key leads to the
Access tab, which warns about a changed key. **Check now** shows the result without a reload
([#1303](https://github.com/sokmo-io/sokmo/issues/1303)).

**After an update rolls back, one server or site no longer breaks the pages.** A server with a status, a role or a web
server that only the newer version understands is shown as "Unknown", and nothing runs on it. A site whose status or
setup is unfamiliar is shown the same way: its health checks and alerts leave it alone, and its queued deploys wait for
the newer version. All other servers and sites go on ([#1280](https://github.com/sokmo-io/sokmo/issues/1280)).

**A deploy that fails because the disk is full says so.** The page and the message name the full disk and link to the
guide. The alert about a stopped database tells you when the disk is almost full
([#1306](https://github.com/sokmo-io/sokmo/issues/1306)).

**After an update rolls back, copies of Sokmo, channels and roles with an unfamiliar name no longer break their pages.**
Sokmo shows them as "Unknown". A channel of an unfamiliar kind gets nothing while all others get their messages, a copy
or an update that only the newer version understands counts as still busy, and a role or an access that Sokmo does not
know allows nothing ([#1280](https://github.com/sokmo-io/sokmo/issues/1280)).

**After an update rolls back, a backup that is still being restored stays.** With a restore that only the newer version
understands, the clean-up of old backups could delete the file before the restore was done
([#1280](https://github.com/sokmo-io/sokmo/issues/1280)).

**After an update rolls back, one deploy no longer breaks the pages.** A deploy with a status that only the newer version
understands could not be shown, and it held up the builds of other sites on its server. Now the pages show it as
"Unknown", and no other deploy starts beside it on its own site
([#1280](https://github.com/sokmo-io/sokmo/issues/1280)).

**After an update rolls back, one backup no longer stops all others.** A backup that only the newer version understands
stopped the scheduled backups of every team, and could count as a good copy. Now only its own site waits. The history shows
it as "Unknown", its file stays, and it never counts as a good copy
([#1280](https://github.com/sokmo-io/sokmo/issues/1280)).

**After an update rolls back, one restore no longer stops all others.** A restore that only the newer version understands
stopped the restores and restore tests of every team, and the Backups page did not open. Now only its own site waits: no
deploy and no other restore starts there until it is over
([#1280](https://github.com/sokmo-io/sokmo/issues/1280)).

**After an update rolls back, a build that failed for a reason only the newer version knows no longer breaks its deploy
page or stops the next push** ([#1280](https://github.com/sokmo-io/sokmo/issues/1280)).

**A queue whose name comes from another setting, such as `DB_QUEUE=$NAME`, no longer loses that name when it moves to
Redis or back.** The Redis page says which name to enter first, and nothing moves before that
([#1282](https://github.com/sokmo-io/sokmo/issues/1282)).

**With a key that is in `.env` twice, Sokmo shows the value that your app reads.** That is the first one for Laravel for
Rust, and the last one for PHP and Go. The Environment page, **Reveal**, a pasted `.env`, backups and the queue now
agree. A value that you save without a change leaves both lines as they are
([#1260](https://github.com/sokmo-io/sokmo/issues/1260)).

**The pages of a quiet site no longer read what the busy sites did.** On a panel with few sites and a long history,
PostgreSQL could read the backups, builds and deploys of all of them to find the last ones of one site. This also held
for the backups of a team and for work that runs in the background
([#690](https://github.com/sokmo-io/sokmo/issues/690)).

**The first backup schedule suggests the storage of your newest backup.** Sokmo suggested the
one that was connected last ([#1279](https://github.com/sokmo-io/sokmo/issues/1279)).

**Notifications stays open after an update rolls back.** The older panel shows messages about events it
does not know and sends those still waiting ([#1276](https://github.com/sokmo-io/sokmo/issues/1276)). It also sends
the ones that no channel had yet ([#1280](https://github.com/sokmo-io/sokmo/issues/1280)).

**A value such as `'#a="'` could stop a PHP app from reading its `.env`.** Save or paste the key again to repair it.
This also works when switching databases. Pasted text such as `it's ${NAME}` stays literal when you save it
unchanged as Config. A new Secret means what you type
([#1260](https://github.com/sokmo-io/sokmo/issues/1260)).

**Sokmo tells you before the Redis of a site is full.** One message comes at 80% of its limit. It says what happens
when Redis is full and how to raise the limit. Another message comes when there is room again. The new event **Redis
nearly full** is on for every channel that hears "Low disk space"
([#1141](https://github.com/sokmo-io/sokmo/issues/1141)).

**Pages that stay open for a long time keep telling the truth.** A limit that you are changing under **Protection**
stays when the other limit is saved meanwhile, and an access token that expires while **AI clients** is open says so.
An old reading of a server also shows its age when the panel cannot be reached
([#1272](https://github.com/sokmo-io/sokmo/issues/1272)).

**Setup of a server no longer shows a step that never ends.** When a server was rebuilt during setup and the check
of your SSH key then failed, **Install base packages** kept showing as running, and the server could not be removed.
The step now waits for the next **Retry** ([#1034](https://github.com/sokmo-io/sokmo/issues/1034)).

**An app that went back to its own database could find its login closed.** This happened when the database
server closed the login and its answer got lost. Sokmo now opens the login again before the app gets the address
back. If it cannot, the app stays as it is, and the **Environment** tab says why
([#849](https://github.com/sokmo-io/sokmo/issues/849)).

**A running app could lose its database when a setup gave it another address or password.** The setup wrote the new
address and ended, and the app kept the old one until somebody restarted it. The setup now restarts the app after
that. If writing the file or restarting the app fails, the setup says so and the next one tries again
([#898](https://github.com/sokmo-io/sokmo/issues/898)).

**The Diary says what became of an interrupted installation of MySQL or MariaDB.** When another program or
version was there already, the entry names it and no longer says that Sokmo installed it. A site keeps the reason
that the server gave, such as a file in the way. The page of two servers names the version that Sokmo found, and a
slow answer no longer ends an installation that runs ([#784](https://github.com/sokmo-io/sokmo/issues/784)).

**A dollar sign, quote or backslash in an Environment value could cut it short or stop the app from starting.**
Sokmo now writes typed and pasted values the same way. Save an affected key again to repair its line. If you put a `\`
before a `$` yourself, leave it out when you type a new value
([#660](https://github.com/sokmo-io/sokmo/issues/660), [#1253](https://github.com/sokmo-io/sokmo/issues/1253)).

**A late answer could make Sokmo say a site or database was back too soon.** Checks now count
in the order Sokmo asked for them, in messages, in the status of a site and on status pages. After a
pause in the checks, the message no longer gives a wrong length, and the daily summary no longer
repeats the same recovery ([#903](https://github.com/sokmo-io/sokmo/issues/903),
[#1258](https://github.com/sokmo-io/sokmo/issues/1258)).

**Sokmo now shows which page it checks when it isn’t `/up`.** You can change the page while creating
the site and see it again before the first deploy ([#913](https://github.com/sokmo-io/sokmo/issues/913)).

**Sokmo now tells you when the browser won’t copy a log.** Select the text and copy it by hand
([#1032](https://github.com/sokmo-io/sokmo/issues/1032)).

**Open deploy pages now pick up a push.** Deploys and a site’s Overview, Deployments and Build
check every 15 seconds while idle. A live release gets its comparison when enough checks arrive.
Its page shows when another deploy takes its place ([#924](https://github.com/sokmo-io/sokmo/issues/924)).

**When two PHP changes followed each other closely, Sokmo could say the wrong one finished.**
It now reports the latest change. A link to add an extension stops offering it once it’s on.
If another change blocks your request, the reason stays visible until you close the question.
If you press **Continue** after allowing an app access and the return fails, Sokmo now waits for you to try again
([#1046](https://github.com/sokmo-io/sokmo/issues/1046)).

**A slow deploy could run out of time with a broken release live.** Sokmo now checks that it has time
to restart the site, check it and go back if needed. If time is short, a deploy or rollback stops before
the switch and the log says which steps took longest ([#778](https://github.com/sokmo-io/sokmo/issues/778)).

**An assistant can now tell you when a build failed before a deploy started.** It can show the commit,
the reason and the link to the failed run. It also sees the advice on the deploy page and can tell you
when the live release is unknown or part of the app still runs another one
([#927](https://github.com/sokmo-io/sokmo/issues/927)).

**Sokmo warns you when SSH works but the agent has not reported its version for an hour.**
The warning and the server’s **Access** page show how to reinstall the agent. The daily summary
lists it under **Needs a look** until the version check succeeds. You hear once when it does
([#607](https://github.com/sokmo-io/sokmo/issues/607)).

**Sokmo warns you when database checks keep failing.** With agent 0.22.0, you get one warning after
10 minutes of failed checks. Work on the server can delay that by up to 10 minutes. When a stopped
database cannot be checked for 10 minutes, its page says so and sites that are down send their own
alert again ([#612](https://github.com/sokmo-io/sokmo/issues/612)).

**Sokmo could give up a job while the server was still starting it.** If the first answer gets lost, Sokmo keeps
the backup upload open, follows a database switch and retries the same PHP installation for a new site
([#729](https://github.com/sokmo-io/sokmo/issues/729)).

**The database tunnel of a PHP site could lead to another server.** This happened when the app used its Sokmo database
through `DB_URL` or the `DB_` settings, while `DATABASE_URL` held the address of another server. The tunnel now leads
only to the site's own database server, and **Copy connection** gives the login that belongs to it. When you change the
address on the Environment tab, the tunnel follows. If the app does not use the address of its Sokmo database, the
Database tab says so, and you can still remove the logins of people. After the update, Sokmo sends the right address to
the servers by itself ([#660](https://github.com/sokmo-io/sokmo/issues/660)).

**A quiet database server could let its certificate expire.** Sokmo now checks it while sites use
the public address. If renewal fails, the server's **Updates** shows the end date and the reason
([#591](https://github.com/sokmo-io/sokmo/issues/591)).

**A restore that was cut off could hold up every job on the server.** When its database program does not answer,
PHP and the other database programs can go ahead, and the page of the restore names the program to check. Backups
still wait up to 13 hours behind a restore on the same server, and no new deploy starts while Sokmo does
not know which database is live. Needs agent 0.22.0 ([#582](https://github.com/sokmo-io/sokmo/issues/582)).

**A failed change of `DATABASE_URL` now says why Sokmo could not write `shared/.env`.** It names a full disk, a
read-only file system or another change that still runs, also when it cannot put the old address back
([#1221](https://github.com/sokmo-io/sokmo/issues/1221)).

**A database login could be gone even when Sokmo said it was still there.** If the server gives no answer,
the Diary says so and the login stays on the list. Choose **Remove** again to confirm it is gone
([#1224](https://github.com/sokmo-io/sokmo/issues/1224)).

**Four weaknesses became known in the tool that builds Sokmo's pages.** It now uses `vite-plus` 1.12.0, which has the
repairs. The tool runs only where Sokmo is developed and built, never in a panel or on your servers
([#1217](https://github.com/sokmo-io/sokmo/issues/1217), [#1219](https://github.com/sokmo-io/sokmo/issues/1219)).

**A damaged site record could stop builds and database work for other sites.** They can now
continue when the agent can check the names and ports. The check after an update counts the sites it
missed ([#701](https://github.com/sokmo-io/sokmo/issues/701)).

**Large backups could stop at part 1,001.** Sokmo now plans at most 1,000 parts for databases up to about 31 GB.
MariaDB needs sokmo-agent 0.22.0 for the larger parts ([#882](https://github.com/sokmo-io/sokmo/issues/882)).

**A database name could stay reserved for good when the server did not answer.** Sokmo checks again
and frees the name when the server says the database is gone. **Kept without a site** shows which
databases the server confirmed ([#1207](https://github.com/sokmo-io/sokmo/issues/1207)).

**The Updates page and MCP show how many sites the server missed after an update or restart.**
The panel’s own checks can find those sites down, so the alert about stopped sites leaves out that count.
The Diary waits up to an hour from the change for the missing results
([#888](https://github.com/sokmo-io/sokmo/issues/888)).

**A setup retry could lose the old database name or list a deleted restore copy again.** When a name
clashes on the app server, Sokmo keeps the old name if the database may still be there. If a later step
fails, Sokmo checks which databases remain before listing them ([#1205](https://github.com/sokmo-io/sokmo/issues/1205)).

**One damaged site record could stop work on every site on the server.** The agent now names the file
to check. Other sites can still restart, and setup and removal can go ahead when the agent can check
all the names and ports and keep the shared rules intact. When the main file of a site cannot be read at all,
an update of the agent still cannot finish, and Sokmo waits with restarts, SSH keys and removals on that server
until the file is repaired ([#701](https://github.com/sokmo-io/sokmo/issues/701)).

**A failed retry could lose track of a database after setup was cut off.** Sokmo now keeps the name
for the site even if the retry closes the old login and stops before asking for a new one
([#1202](https://github.com/sokmo-io/sokmo/issues/1202)).

**The Database tab says what stops the old password going back.** When Sokmo cannot read the app key,
the page and alert say what to fix and name the line when known. After the repair, press **Try again**.
Sokmo also tries every 30 minutes. If you switch databases, Sokmo keeps both passwords until the new settings
take effect and asks you to finish the change on the Environment tab. If a full disk or a read-only file system
blocks the repair, Sokmo says so in place of the old instruction.
Backups explains how to replace a linked `shared/.env`. If Sokmo cannot act as one site’s user, upkeep
continues and tuning no longer waits on that site ([#956](https://github.com/sokmo-io/sokmo/issues/956)).

**Setup could lose track of a database when its server’s reply was lost.** Sokmo now reserves the name
for the next try and checks it when you remove the site ([#1199](https://github.com/sokmo-io/sokmo/issues/1199)).

**Removing a server from the panel could list a deleted database under Kept without a site.** Sokmo now
asks the separate database server first, and leaves the name off when that server says the database is gone.
The Diary also names any restore copy that is still listed ([#1193](https://github.com/sokmo-io/sokmo/issues/1193)).

**Setup frees the space left by an unfinished swap file.** If setup stops while writing the file, the next run
removes it before checking free space, even when swap is already on ([#890](https://github.com/sokmo-io/sokmo/issues/890)).

**Retrying a site deletion could list a deleted database under Kept without a site.** Sokmo now asks the
server, leaves the database off the list when it is gone, and says so in the Diary ([#669](https://github.com/sokmo-io/sokmo/issues/669)).

**The Database tab says when a login is gone.** If the database server’s answer is lost during site removal,
setup checks the logins for people and tools when it reopens the site’s login. Sokmo keeps the name of a login
confirmed gone and writes a line in the Diary. For a login marked **Not confirmed**, owners and admins can
choose **Check again**. Setup also retries the check ([#901](https://github.com/sokmo-io/sokmo/issues/901)).

**The Releases card warns when a command fails after going live.** The warning links to the failed step in
the deploy log ([#1190](https://github.com/sokmo-io/sokmo/issues/1190)).

**Finish deleting a partly removed site.** When the server says it has started removing the site, the page
offers **Retry deletion** alone, and settings that would no longer reach the server are refused with the reason.
If the server cannot say, **Run setup** stays available to bring back the database login
([#900](https://github.com/sokmo-io/sokmo/issues/900)).

**The Updates page says when the server restarts at night.** It shows the planned time. When a restart is
needed but not planned yet, it says that Ubuntu plans it after the next daily update
([#962](https://github.com/sokmo-io/sokmo/issues/962)).

**A choice for visitors without a site is not lost with the connection.** When the connection to the server
breaks during a change, Sokmo keeps the choice and sends it again by itself. Before, the panel said that nothing
changed, although the server could have the new answer ([#596](https://github.com/sokmo-io/sokmo/issues/596)).

**Open a commit from a build or deploy.** The short hash opens the commit in the site's repository in a new tab.
Where the row opens a deploy, use the arrow beside the hash ([#1008](https://github.com/sokmo-io/sokmo/issues/1008)).

**Sokmo stops pinging when the panel or a worker stops.** Before, the pings went on even when nobody could open
the panel or run a deploy. The Notifications page says why a ping was held back. A long queue alone does not stop
the pings ([#1080](https://github.com/sokmo-io/sokmo/issues/1080)).

**An open page follows when you switch the team on another device.** The next time it looks for news, it opens the
overview of the team you work in now. Before, it could show the servers and sites of one team under the name of another
([#1143](https://github.com/sokmo-io/sokmo/issues/1143)).

**The Sokmo agent has the logo of Sokmo.** On the pages of a server it had the same robot as AI clients. The robot now
stands only for AI clients ([#1172](https://github.com/sokmo-io/sokmo/issues/1172)).

**The Updates page explains when a hold stops other updates too.** Even after the first 50 names, the page
says what waits and leaves out the install command. When a source key ends soon, the dialog mentions a hold
on the agent even if it is up to date ([#1157](https://github.com/sokmo-io/sokmo/issues/1157)).

**The clean-up of backups goes on about two minutes after a crash of the panel.** A lost request to remove old backups,
to check their keys, to clean up after a restore or to copy the panel held its place for as long as that work can take.
Two locks still last up to 15 minutes: those of an agent update and of database logins, because the server can still be
at work after the panel is gone ([#1167](https://github.com/sokmo-io/sokmo/issues/1167)).

**Switching a site to a restored database asks once.** The dialog still shows both databases and how much data will be
missing, and the way back stays. The name of the site is no longer typed
([#1169](https://github.com/sokmo-io/sokmo/issues/1169)).

**Laravel security fixes.** The site overview now shows the last day of security fixes as soon as Sokmo knows it.
In the last two months it asks you to update the app. After that day the site shows a warning. Choose
**No more security fixes** in **Sites** to find the apps to update ([#787](https://github.com/sokmo-io/sokmo/issues/787)).

**Backups and restores go on about two minutes after a crash of the panel.** Before, a crash at one exact moment could
make one backup or restore wait for 31 minutes and other backups of the same team for 8.
([#1077](https://github.com/sokmo-io/sokmo/issues/1077)).

**The daily clean-up of old history stays fast with old row counts.** When PostgreSQL last counted a nearly empty table
and many rows came after that, it could choose a slow plan: 3 seconds instead of 20 milliseconds for 2,050 deploys. The
same is repaired for GitHub deliveries, server changes, failed backups, remembered browsers, incidents and the days of
Protection ([#1150](https://github.com/sokmo-io/sokmo/issues/1150)).

**A new server no longer inherits changes from a removed server with the same name.** The Diary leaves
the old entries without a link. "What changed" names the person who started setup with a connection
command or requested the database job that the server confirmed late, even if someone else retried.
Without a record of a sent job, the installation stays under Sokmo
([#1154](https://github.com/sokmo-io/sokmo/issues/1154)).

**The Updates page says when a package is on hold.** Before, it promised that such a package installs by itself.
Now it names the package and shows how to lift the hold, and the list of servers says that the fix waits for you.
It needs sokmo-agent 0.20.0 ([#1138](https://github.com/sokmo-io/sokmo/issues/1138)).

**Going back to a backup clears the old update report.** A restored panel can no longer mistake that
report for proof that the newer version is running ([#634](https://github.com/sokmo-io/sokmo/issues/634)).

**An alert in Telegram is easier to read on a phone.** The title is bold, one link opens the page in Sokmo, and
a path such as `/up` is no longer a link. The line about a recent change ends with who made it and when. An alert
about many outages names all that fit and counts the others; Discord showed the first ten and Slack cut the end
([#1149](https://github.com/sokmo-io/sokmo/issues/1149)).

**A Servers page that stays open says when the health checks stopped.** So does the page of one server. Before,
both went on showing every site as healthy. The bar of a server with many sites now counts the ones that nobody
checks, and a server that does not answer no longer says that its site is not down when nobody knows
([#668](https://github.com/sokmo-io/sokmo/issues/668)).

**Two servers with the same name keep their own changes.** "What changed" shows who asked for each change,
and the Diary links to the right server. Older entries with only a name count when just one server in the team
has that name ([#1063](https://github.com/sokmo-io/sokmo/issues/1063)).

**The list of servers says less, and what it says is for you.** A card speaks of updates only when you have
to act. A server in setup shows where its site and numbers will be. The top bar no longer repeats the title
below it ([#1134](https://github.com/sokmo-io/sokmo/issues/1134)).

**Every message is proofread.** Each one says what happened, what it means and what to do, in full sentences
without HTTP words. All dates look the same, and what the title says is not repeated below it. Some alerts have a
clearer name, such as "Low disk space" and "No recent backup" ([#1135](https://github.com/sokmo-io/sokmo/issues/1135)).

**Horizon, Octane and Reverb have their own logos** in the list of what an app is made of.

**A server with 1 GB of memory is enough to build a React app.** The form no longer asks for 2 GB. Vue and
Svelte still get that advice ([#1136](https://github.com/sokmo-io/sokmo/issues/1136)).

**The form for a new site does not add a second database to a server that nobody measured yet.** It suggests
the one that is there. What the app names in its files still comes first, and you can choose another
([#1137](https://github.com/sokmo-io/sokmo/issues/1137)).

**Deploy messages say why a release was rolled back or kept.** If the check after a rollback fails, the
message and site card say so without guessing why. If the command after going live fails, the message and
the deploy list link to that step ([#926](https://github.com/sokmo-io/sokmo/issues/926)).

**A failed public check names the public address even with an older agent.** The finding says what to check
when the address gives no answer or stops answering, without blaming the app. If it returns 204, the finding
explains that a deploy needs a 200. The deploy banner keeps the migration warning beside the finding
([#827](https://github.com/sokmo-io/sokmo/issues/827)).

**The Queue page leads to the Redis page, which counts the jobs.** It said that Sokmo does not count them,
also with the Redis that Sokmo added ([#1127](https://github.com/sokmo-io/sokmo/issues/1127)).

**Main domain changes and live site setup wait their turn to restart the app.** If the server stops answering
during a restart with the old database, you can retry the change ([#1122](https://github.com/sokmo-io/sokmo/issues/1122)).

**After a move, see where GitHub sends pushes.** If they still go to the old address, an owner or admin can
send them here from **Connections > GitHub**. Restoring a backup never moves them by itself
([#1128](https://github.com/sokmo-io/sokmo/issues/1128)).

**Saving the environment waits for both the web process and the workers to restart.** If the server stops
answering during a save, the next restart waits for a minute and a half. If a save fails and the file may hold
the new database address, the change stays open for you to retry. After a long health check, Sokmo waits its turn before putting
the old address back ([#774](https://github.com/sokmo-io/sokmo/issues/774)).

**Downloading a release from a fast store no longer takes the processor away from the sites.**
The deploy log shows how many parts arrived or why the download failed ([#1114](https://github.com/sokmo-io/sokmo/issues/1114)).

**A link to a page in another of your teams offers to switch.** You see the team’s name and can open the
link with one press. Only members see the offer ([#883](https://github.com/sokmo-io/sokmo/issues/883)).

**The time a release went live agrees with the site log.** Overview, the rollback window, the last hour of answer
times and the deploy page all use the minute visitors got the release ([#925](https://github.com/sokmo-io/sokmo/issues/925)).

**The server page names database updates you need to install yourself.** They still count as security updates
and keep their names even when nightly updates are off ([#770](https://github.com/sokmo-io/sokmo/issues/770)).

**See the error goes to the first error Sokmo recognises in the command that failed.** Without a clear error
line, the page keeps the explanation and links to the start of the step ([#923](https://github.com/sokmo-io/sokmo/issues/923)).

**Calmer Settings of a site.** The card at the side that repeated the page is gone, each setting takes one line, and
the fields stand side by side. Notifications lost its side card too ([#224](https://github.com/sokmo-io/sokmo/issues/224)).

**Visitors of a Laravel site no longer wait at a deploy.** PHP gets a new release before your visitors do, and after the
deploy it reloads only when it has to. Before, it compiled the release twice while they waited. The log of a deploy says
whether PHP reloaded, and why. It needs sokmo-agent 0.19.0 ([#1108](https://github.com/sokmo-io/sokmo/issues/1108)).

**A project in the Diary no longer leads to a site with the same name.** Old deploys still lead to the site
when their own record is gone ([#1024](https://github.com/sokmo-io/sokmo/issues/1024)).

**Next and Previous in a log move from the match you see.** Choosing a time or a message starts the search at
the first match in that part of the log ([#1023](https://github.com/sokmo-io/sokmo/issues/1023)).

**The command palette finds the first five sites that fit both the name and the action.** A search for PHP settings
now skips over sites that do not run PHP ([#1022](https://github.com/sokmo-io/sokmo/issues/1022)).

**First steps on Overview wait for the database login.** If removing a site stopped after its login closed, Overview
links to the site so you can finish setup before its first deploy ([#1039](https://github.com/sokmo-io/sokmo/issues/1039)).

**A failed PHP deploy names the command that stopped it.** If optimization or the storage link fails, the deploy page,
the message, the Diary and the log for agents say so, and that `php artisan migrate` ended well before it
([#912](https://github.com/sokmo-io/sokmo/issues/912)).

**A warning from the server no longer makes a running worker look stopped.** After a restart or deploy, Sokmo reads
the state of each service separately from warnings ([#889](https://github.com/sokmo-io/sokmo/issues/889)).

**A Laravel app with a React, Vue or Svelte frontend builds on its own server.** Such an app no longer needs GitHub
Actions. Sokmo reads the Node.js version and the package manager from your code, and takes Node.js 26 and npm when it
finds nothing. You can change both, and the two commands, in **Settings → Build**. The deploy page shows the two new
steps with their times, and a failed build says the one thing to do. Values that begin with `VITE_` go into the build,
and the Environment page says which ones every visitor can read. The server needs sokmo-agent 0.19.0 and 1 GB of
memory for a build ([#1082](https://github.com/sokmo-io/sokmo/issues/1082)).

**Back stands at the same spot on every page below another one.** The page of a deploy and the pages inside the
settings of a site had it only in the menu of the site ([#1103](https://github.com/sokmo-io/sokmo/issues/1103)).

**The page of a deploy says why its build was quick or not.** One sentence each for PHP and JavaScript packages: the
server used those of an earlier build, or this build had to install all of them, and why. When a package is missing
or acts oddly, **Build without kept packages** in the **⋯** menu installs them all again. The memory that Sokmo names for a
build now follows the last five good builds, not only the last one. Before the first build of a Vue or Svelte app, a
server with 1 GB says that such an app needs 2 GB ([#1082](https://github.com/sokmo-io/sokmo/issues/1082)).

**The page of a site says first how it is.** Its first card has the typical answer time of the last hour, whether that
is as usual, and a bar for each check. When the site is down, it says for how long and what the check got. The words
p50 and p95 are gone. On Overview, "Needs a look" shows whether it is a site, a server or a database, and "Answer
time" says when the sites answer slower or faster than before. Part of
[#224](https://github.com/sokmo-io/sokmo/issues/224).

**A site can have a Redis.** Press **Add Redis** on its new page, or choose it on the form of a new site, and there is
nothing to type: Sokmo installs it, writes the settings and starts the app again. If the site does not answer then, the
old settings go back. The form suggests it when the code asks for Redis, such as `laravel/horizon`. The page shows how
full it is, moves the queue once it is empty, and says what a removal deletes. It needs sokmo-agent 0.19.0
([#49](https://github.com/sokmo-io/sokmo/issues/49)).

**Laravel Horizon can run the workers of a site.** An app with `laravel/horizon` has the choice **Who does the jobs** in
its settings. The usual workers stay until you choose Horizon. It needs the queue in the site's own Redis, and the page
leads you to what is missing. The page **Queue** says how many processes run, and after a minute without one, why every
job waits. While Horizon does the jobs, no setting can lead the queue out of that Redis. It needs sokmo-agent 0.19.0
([#49](https://github.com/sokmo-io/sokmo/issues/49)).

**The installer says what its PostgreSQL is for.** It is for Sokmo's own data. Sites can use MySQL, MariaDB or PostgreSQL.

**Adding a passkey says that the old one comes first.** "Confirm it's you" names the passkeys that you have, and that the
new one is saved after it ([#1086](https://github.com/sokmo-io/sokmo/issues/1086)).

**When Sokmo cannot check your sites, it says what that means and what to do.** The line at the top of each page names
one command, and no longer only parts of the panel ([#1084](https://github.com/sokmo-io/sokmo/issues/1084)).

**Before the first deploy, a site says which settings are done.** The step "Environment" shows what Sokmo filled in, what
only you know, and a way to paste a `.env`. It is open until the first site of a team is live, and closed
for later ones ([#992](https://github.com/sokmo-io/sokmo/issues/992)).

**The log of a good deploy has no warning any more.** It counted the rollback that was not needed
([#1081](https://github.com/sokmo-io/sokmo/issues/1081)).

**A passkey from LastPass works.** Sokmo takes RSA keys from 2048 to 4096 bits. When a passkey is refused, the page always
says why ([#1078](https://github.com/sokmo-io/sokmo/issues/1078)).

**A backup or restore goes on about two minutes after the panel is back, when the panel's server lost its power in the
middle.** Before, that could take 31 minutes at its start and 13 minutes later on. No other backup of that server could
start until then, and the page gave a wrong reason ([#1074](https://github.com/sokmo-io/sokmo/issues/1074)).

**"Get told when Sokmo is down" takes the place of "Sign of life".** It is one row below the alert channels. Its dialog shows with
a picture who warns you then, and says in three steps how to set it up
([#1069](https://github.com/sokmo-io/sokmo/issues/1069)).

**Slack, Discord and Telegram have their own colours** where alert channels are shown
([#1070](https://github.com/sokmo-io/sokmo/issues/1070)).

**A release says which changes close a security problem.** Its notes on GitHub begin with them, in the same words as the
red notice in the panel ([#259](https://github.com/sokmo-io/sokmo/issues/259)).

**A page instead of nothing while the panel restarts.** The web server says that Sokmo is not answering yet, tries again every
5 seconds, and names the command to look with. An installation or an update puts it in place
([#1062](https://github.com/sokmo-io/sokmo/issues/1062)).

**Small faults from the rehearsal.** The Diary no longer marks a request in amber, and says "asked to" instead of "provisioned".
Password managers leave the fields for storage keys and tokens alone. "What changed" no longer mixes two servers of one name
([#1061](https://github.com/sokmo-io/sokmo/issues/1061)).

**A deploy says what really happens.** The live release, deployed again, no longer reads as the first deploy of the site
([#1056](https://github.com/sokmo-io/sokmo/issues/1056)). The dialog of a PHP site says that Sokmo tries the release first
([#1057](https://github.com/sokmo-io/sokmo/issues/1057)).

**A server at Google Cloud gets a short name.** Its host name holds the zone and the project. Sokmo now takes only the first
part, such as `web-1` ([#1059](https://github.com/sokmo-io/sokmo/issues/1059)).

**Every command of the agent is in one table.** [Commands of the agent](docs/agent-commands.md) says who calls each one,
what it changes and checks on the server, and whether it is safe to send twice. A test compares it with the code
([#733](https://github.com/sokmo-io/sokmo/issues/733)).

**One page says who trusts whom.** [Who trusts whom](docs/trust.md) draws the parts of a panel you host yourself, what each
may do on your servers, and what somebody has who gets one of them ([#733](https://github.com/sokmo-io/sokmo/issues/733)).

**Known weaknesses in what Sokmo is built with are found by themselves.** Every pull request, and the code every day, is
compared with the public lists for Rust crates and npm packages ([#1045](https://github.com/sokmo-io/sokmo/issues/1045)).

**An answer of GitHub that Sokmo does not know is an error.** Until now it read as "the branch does not have this
commit" ([#1036](https://github.com/sokmo-io/sokmo/issues/1036)).

**Large parts of the code only get smaller.** Every pull request is measured: a new component over 300 lines, a Rust
function over 100 or a file over 1,000 is refused, and what is larger today keeps its size
([#1026](https://github.com/sokmo-io/sokmo/issues/1026)). The tests of the pages run there too; until now they ran only
on the computer of the person who made the change.

**The pages say what is true.** The Diary no longer reads "deployed" for a deploy that waits or was rolled back
([#1018](https://github.com/sokmo-io/sokmo/issues/1018)). The dialog that removes a site names the restored database and the
other sites, whichever way you came to Settings ([#1017](https://github.com/sokmo-io/sokmo/issues/1017)). A test message shows
its own result, also when an alert went out right after it, and stops waiting when none comes
([#1019](https://github.com/sokmo-io/sokmo/issues/1019)). A temporary address follows the name again after the name was cleared
([#1020](https://github.com/sokmo-io/sokmo/issues/1020)). A site that lost its database login is asked to finish its setup
before a first deploy ([#1021](https://github.com/sokmo-io/sokmo/issues/1021)).

**One failure no longer holds up the others.** A backup, a restore or a new site that Sokmo cannot go on with is written
to the log, and the ones after it have their turn ([#1014](https://github.com/sokmo-io/sokmo/issues/1014)). The alert about failed
backups gives the reason of the schedule, also when a backup to another storage failed after it
([#1016](https://github.com/sokmo-io/sokmo/issues/1016)). A switch to a restored database is called off five minutes after
it was confirmed, however long the preparation took ([#1013](https://github.com/sokmo-io/sokmo/issues/1013)). Changed
settings of a site are in the Diary also when the queue is down ([#1015](https://github.com/sokmo-io/sokmo/issues/1015)).

**Coming back on a new server is safer.** A restore that finds the wrong app key stops, says which lines of the
recovery file belong into `.env`, and leaves the panel as it was
([#1006](https://github.com/sokmo-io/sokmo/issues/1006)). Afterwards Sokmo makes a new copy of itself at once, and
Backups no longer says in red that there is none ([#1007](https://github.com/sokmo-io/sokmo/issues/1007)). The recovery
file has the panel and the day in its name ([#1003](https://github.com/sokmo-io/sokmo/issues/1003)).

**Restore by hand says how the app gets its data back.** For MySQL and MariaDB, the page and the guide show how to put
a backup back under the name of the old database, so that the app keeps its login and the backups go on
([#1004](https://github.com/sokmo-io/sokmo/issues/1004)).

**A wrong email no longer costs the certificate.** The installer refuses example addresses such as `me@example.com`,
which Let's Encrypt does not take. When it refuses another address, Nginx gets the certificate without one, and Caddy is
not given an address whose ending does not exist. `--email ''` removes a saved address ([#1005](https://github.com/sokmo-io/sokmo/issues/1005)).

**A key that may too little says what to change.** For a Space, Sokmo names the choice in DigitalOcean, and no longer a
right of S3 that is not on that page ([#998](https://github.com/sokmo-io/sokmo/issues/998)).

**A bucket shows whose it is and what it holds.** Storage and Backups show the logo of the provider, such as
DigitalOcean, Cloudflare or Backblaze, with the city where it is known. Each bucket says how many sites have copies there,
how large they are and how old the newest is ([#999](https://github.com/sokmo-io/sokmo/issues/999)).

**The GitHub page says where you are.** It asks whose repositories you deploy, an organization or your own account, and
shows the one step that is next. When GitHub is connected, you see the repositories that Sokmo reads and which have a
site. An app that was deleted or removed on GitHub is noticed when you open the page, and a new app gets a name that is
not cut in the middle ([#987](https://github.com/sokmo-io/sokmo/issues/987)).

**A deploy is named by the first line of its commit.** The page of a running or failed deploy and the lists of deploys no
longer run the whole commit message together. The full message is the tooltip
([#991](https://github.com/sokmo-io/sokmo/issues/991)).

**The second factor is one clear step.** An owner or admin without one no longer lands on a settings page where every
menu item leads back to it. They see one page with two ways, Touch ID or a passkey first and an app on the phone second,
save the recovery codes, and go on to the page they asked for
([#984](https://github.com/sokmo-io/sokmo/issues/984)).

**A key can be checked before it is sent.** The secret key of a bucket, the DigitalOcean token and the bot token of a
Telegram channel have the same eye button as a password: it shows what you just pasted, never a saved one
([#994](https://github.com/sokmo-io/sokmo/issues/994)).

**DigitalOcean Spaces work on a droplet.** DigitalOcean can give a droplet a private address for the Spaces of its
region, and the panel refused it as an address inside the network. It now accepts one for Spaces alone, over HTTPS. All
other private addresses stay refused ([#995](https://github.com/sokmo-io/sokmo/issues/995)).

**Appearance shows one chosen theme, and has a way back.** While the panel follows your device, only the theme that shows
now is chosen, and the two that take turns are marked "Day" and "Night". Reset brings back the look Sokmo starts with.
Your own themes stay, and Undo takes it back ([#985](https://github.com/sokmo-io/sokmo/issues/985)).

**The first day with Sokmo is clearer.** Overview shows a server that needs a look, such as a full disk, also while the
first steps are still there. The bars of an open server page follow each reading, and a new server says that it has not
looked for updates yet instead of blaming apt ([#982](https://github.com/sokmo-io/sokmo/issues/982)).

**The releases of the panel have a signing key of their own.** The `Sokmo Release Signing Key` signs what is on GitHub,
and the installer and the panel accept no other. The key of apt.sokmo.io stays for the agent, so nothing changes on your
servers. `v0.2.0-rc.1` was built but never published, because it could not be signed
([#980](https://github.com/sokmo-io/sokmo/issues/980)).

**Every page has the same look.** Cards, their titles and icons, margins, dialogs and the marks for a state are the same
everywhere: a failure is a cross, or a red diamond where the mark is very small. A button keeps its width while it works,
and a long name wraps in its card instead of pushing the button beside it out. A check reads all pages on a desktop and a
phone, and names each place that looks different ([#970](https://github.com/sokmo-io/sokmo/issues/970)).

**The Backups page of a site answers at a glance.** Its first card says in one sentence whether the data is safe, with a
picture of the way from the server to the bucket that shows where it stops, and one button that leads out. When the
bucket refused a copy, that is the way to Storage, because another backup would be refused too. Below it stand the last
14 nights as large marks that also say their state without colour, the copies, what each backup holds, and one row that
opens both recovery keys. People who may not start a backup, restore one or download a key now read why
([#969](https://github.com/sokmo-io/sokmo/issues/969)).

**Where you may be stuck, the page leads to its guide.** An empty page, something that does not work and a choice that is
hard to undo now have **Read the guide** under their text. It opens the right part of the guide on sokmo.io in a new tab.
The panel itself asks nothing there ([#82](https://github.com/sokmo-io/sokmo/issues/82)).

**The owner can download the app key of a site.** An app encrypts some fields with its own key, such as two-factor
secrets. Sokmo kept a copy of that key and showed it to nobody, so a database that you restored by hand had fields that
nobody could read. Now the Backups page of a site has "Download app key" under "Recovery keys". The file has `APP_KEY`, with
`APP_PREVIOUS_KEYS` and `APP_CIPHER` if there are any. Only the owner gets it, after confirming who they are, and the
Diary has a line without the key. When the server had or may have other keys, or the app did not restart since a change
of them, the page and the file say so. The guide [Restore by hand](docs/backups.md#restore-by-hand) says where the key
goes ([#532](https://github.com/sokmo-io/sokmo/issues/532)).

**A restart right after a deploy no longer hangs.** A deploy tells PHP to load the new release. When a restart came in
the last few milliseconds of that, PHP lost the signal to stop. The restart then took 30 seconds, and the requests that
PHP had in hand at its end were cut off. Now PHP is asked again until it stops. Your PHP sites get this with sokmo-agent
0.17.0, and PHP does not restart for it ([#917](https://github.com/sokmo-io/sokmo/issues/917)).

**The sign-in belongs to the exact address of the panel.** A cookie can be set for a whole domain, and the panel cannot
see who set it. So a page at a neighbour's address, such as another name below `sslip.io` or a site below your own
domain, could put its own session into your browser, and you worked in somebody else's account without seeing it. Over
HTTPS the cookie now has a name that browsers accept only from the panel's own address. Two panels on one computer no
longer sign each other out. After this update, everybody signs in once more. Over HTTPS, a browser that stays signed in
for 30 days does that by itself. Over plain HTTP, and with a port in the address, it asks once too
([#871](https://github.com/sokmo-io/sokmo/issues/871)).

**Sokmo names the setting at Cloudflare that keeps visitors away.** With the encryption mode "Flexible", visitors see "too
many redirects" although the server and the app are fine. Only the Domains card said so. Now "Where it stops" on the page
of the site, the "Site down" message and `site_status` for AI clients say it too, with the setting to change. The same goes
for a server without a certificate behind Cloudflare and for a DNS record that leads to another server. `dns_status` no
longer calls Cloudflare's own addresses wrong ([#939](https://github.com/sokmo-io/sokmo/issues/939)).

**A new version stays live when going back repairs nothing.** A deploy whose app worked on its server was taken back also
when only the way to it was broken, such as a setting at Cloudflare. The version before had the same problem. Sokmo now
keeps the new one and says why in the log of the deploy, the Diary, the message to the team and for AI clients. Everything
else goes back as before ([#939](https://github.com/sokmo-io/sokmo/issues/939)).

**A value for the browser says that it needs a new build.** A key that begins with `VITE_` is written into the JavaScript
at the build, so a restart changes nothing for visitors. The Environment page now marks such keys. After a change it says
where the value has to stand for the next build: in the build file on GitHub, or, for a site that its server builds, where
you run `npm run build`. A name such as `VITE_STRIPE_SECRET` gets a warning, because everybody can read what is in a
build ([#860](https://github.com/sokmo-io/sokmo/issues/860)).

**The installer says what is ready and what still waits.** "Sokmo is ready" stood at the end also when nobody could
open the panel yet, and nothing was said when the DNS did not answer. Now the end has a second line for the address:
it leads to this server, it does not lead here yet, or Sokmo could not check it, with what to do. An address that the
server cannot judge, for example behind NAT, is one to compare at your provider, not one to remove. The certificate
usually takes a minute, and the end names the log that says why it takes longer. The question for the web server says
in two sentences what differs, that it is only for the panel, and that it cannot be changed later. Sentences now also
fit a terminal with fewer than 80 columns ([#909](https://github.com/sokmo-io/sokmo/issues/909)).

**The installer refuses a server with a PostgreSQL of your own before its first question.** It found one only in the
middle, after it had updated Ubuntu and installed packages, and then suggested to run it again, which could not help.
Now it looks before it changes anything, with questions and with `--domain`, and says so. A PostgreSQL without a
cluster counts too, and so does another program on port 5432, such as one in a container. The programs that only
connect to a PostgreSQL are fine, and a run that was cut off still goes on. The panel now says the same about a server
that you add for databases: before, it let you agree to a program on port 5432, and the setup stopped in the middle.
A server that cannot say what runs on it is no longer taken for an empty one
([#908](https://github.com/sokmo-io/sokmo/issues/908)).

**The Queue page works with every queue connection.** It showed jobs only for the `database` driver. Now it names the
connection of the app, such as Amazon SQS or Redis, and lists the failed jobs with **Retry**, wherever the jobs wait.
With `sync`, `deferred` or `background` it says that no worker gets the jobs and that failed ones are in the logs. After
a change of the connection it shows what is left in the database, and which failed jobs a retry would send where no
worker looks. Sokmo does not count the jobs that wait outside the database. An app that keeps its failed jobs in another
table or place gets no **Retry** and no **Delete**, because they would change jobs that the page does not show. Queue
names can have 80 characters, as in Amazon SQS. More than 64 need sokmo-agent 0.17.0 ([#935](https://github.com/sokmo-io/sokmo/issues/935)).

**Before its first deploy, a site says which keys only you know.** Sokmo reads the names in `.env.example` on the branch
of the site and shows those that have no value there and are not on the site yet. A press on a name opens the editor for
it. Some may be optional, so nothing stops the deploy. Values of the file are never shown. When Sokmo cannot read the
file, the card says what it said before ([#868](https://github.com/sokmo-io/sokmo/issues/868)).

**The first deploy asks for the build file.** An app that GitHub builds needs a file in its repository. Whoever left
it out in the form for a new site met it again only as "Sokmo found no build". Now the card "Get … online" has the
step **Build file on GitHub** until there is a build. It says what is there: no file, a file that a push does not
start, no run yet, a run that goes on, or one that failed, and leads to the right page on GitHub. The message about
the missing build has the same buttons. A site that is built on its server has no such step
([#911](https://github.com/sokmo-io/sokmo/issues/911)).

**A deploy says when the domain does not lead to the server yet.** The check at the end of a deploy opens the public
address, so the first deploy failed for everybody who had not set the DNS record yet, and the site was "down" with an
app that worked. The window before the deploy now says it, with the record to add and **Check again**. You can deploy
all the same. When such a deploy fails, Sokmo looks at the domain once more, and the reason is the domain and not the
app. When only some records lead to another server, it names the ones to remove. Nothing warns behind Cloudflare or
your own proxies, for an address at sslip.io, for a site that is up, or when the DNS does not answer
([#907](https://github.com/sokmo-io/sokmo/issues/907)).

**A private link of the installer that no longer works says so.** The link for the first account works once, for 24
hours. Whoever came back the next day saw "Page not found" and looked for a fault in the domain. Now a page says that
the link no longer works. It has the command that shows the newest link, and the one that makes a new link. It looks
the same for a link that was used, is too old, was replaced or never existed, so it tells a stranger nothing about the
panel. In a browser with passkeys a good link was refused now and then. The sign-in page now waits until the link is
open, and a tab that shows this page already opens it too ([#910](https://github.com/sokmo-io/sokmo/issues/910)).

**Three gaps in the first day with Sokmo are closed.**

- After **I saved them** the page of the recovery codes shows the next step at once: **Add a server**, or what comes next
  for you. Before, it came only after loading the page again
  ([#904](https://github.com/sokmo-io/sokmo/issues/904)).
- "A database somewhere else, or none" can be closed again without losing the choice. The closed row says what you
  picked, such as "On db-east". Before, closing it put the database back in its usual place, and nothing said so
  ([#905](https://github.com/sokmo-io/sokmo/issues/905)).
- **Add to environment** on a failed deploy opens the editor with the name of the missing key filled in, so only the
  value is left to type. When the key is there by now, its own editor opens. For `APP_KEY` there is no such button:
  Sokmo makes that key on the server, and another one could not read what the app encrypted with it
  ([#906](https://github.com/sokmo-io/sokmo/issues/906)).

**Adding `APP_KEY` by hand no longer replaces a key that the server has.** The first deploy makes that key on the
server. When it failed later, Sokmo did not know the key, and one that was added then took its place: what the app had
encrypted could not be read any more. Now Sokmo reads the server's key each time before it writes `.env`. When the server
has one that Sokmo has never seen, that key stays, everything else is saved, and the Environment page asks: **Keep it** or
**Replace it**. A deploy that fails after it made the key brings it to Sokmo too. Replacing a key that Sokmo knows needs a
confirmation on the page, in a pasted `.env` and over MCP, where `set_env` has `replace_app_key` for it. The answer counts
only for the key that the question was about, and for one write: when the server's answer gets lost, Sokmo asks again.
When the server does not answer, `.env` is not updated. The same goes for a line that not every app reads alike, such as
`APP_KEY=abc#note`: Sokmo says which line it is. `export APP_KEY=…` and a comment behind the key are read, also by the deploy, which made a
second key before ([#915](https://github.com/sokmo-io/sokmo/issues/915)).

**A pasted `.env` no longer takes the log away.** Laravel's example file has `LOG_CHANNEL=stack`. Pasted into a site, it
sent the errors to a file that grows without a limit, and the Logs tab stayed empty. Now the paste leaves such a channel
out and says why. A person can still tick it. An app in Rust does not start with a channel that it does not know, and the
paste says that too. When a site writes its log elsewhere, the Logs tab says where, how large the file is, and
**Show errors here** brings it back. Until the app uses the new settings, the tab says so. The same place
says when mail is only written to the log and reaches nobody
([#856](https://github.com/sokmo-io/sokmo/issues/856)).

**Sokmo copies itself every night, and gives you a recovery file.** When the panel's server is lost, these two bring Sokmo
back on a new one ([#35](https://github.com/sokmo-io/sokmo/issues/35)). For the owner of the panel, on **Backups**:

- **Copy Sokmo every night** sends the panel's own database to your storage. It is encrypted before it leaves the server,
  with a key that no team has, and never lies on the disk. A copy counts only after Sokmo read it back and found it whole.
- **Download the file** gives you the recovery file, after you confirm who you are. It has the keys and the steps on one
  page, and not the access key of your storage. Until you download it, the page says that you are almost safe. When the keys
  or the place of the copies change, it says that you need a new file, and why.
- Copies stay for 14 days, and always the last three good ones. When a night fails twice, the alerts for backups say so.
- After any restore, work that was unfinished in the copy does not go on. Before, a panel with an older database could
  delete a good backup of a site or put an old database password back. Look at the server before you start it again.
  The protection of a site also waits until you send it.
- The way back is by hand for now, with the steps in the file. The first start of Sokmo on a new server from a copy, without
  these steps, comes later.

**One message for a site that goes up and down.** One good answer was enough to say that a site is back, so a site that
came and went sent "down" and "back" again and again. Now "back" comes after three good checks in a row. The page of the
site says at once that it answers again, for whoever repairs it. Another failure in this time belongs to the same outage:
it keeps its start and who is on it. The message says how long it lasted, up to the first good answer that stayed, and
how often the site went away. A time in which the panel was stopped does not count as good checks. Servers and databases
follow the same rule, and a server that just came back is asked every minute until it is sure
([#861](https://github.com/sokmo-io/sokmo/issues/861)).

**A lost password or second factor no longer locks you out.** Run `sudo sokmo-rescue alex@example.com` on the panel's
server. It prints a link that works once, for 15 minutes, and lets that person choose a new password. With
`--second-factor` it also removes their passkeys and authenticator app. Nothing changes before the new password is saved;
then every session of the account ends. The Diary says when a link was made and used, and the person and the other owners
get an email. The sign-in page shows the command under **Can't sign in?**
([how it works](docs/lost-sign-in.md), [#855](https://github.com/sokmo-io/sokmo/issues/855)).

**PostgreSQL is in UTF-8 on every server.** On a server whose language is `C`, the PostgreSQL that Sokmo installed kept
text as SQL_ASCII: nothing checked it, `length('Zoë')` was 4, and sorting was wrong. On a server with a language that is
not installed, the setup stopped at the database. Now the language of the server does not count. On a server that has
such a PostgreSQL already, a new database for a site is in UTF-8 too, from sokmo-agent 0.17.0, and so is the one of the
panel when you install it there. Sokmo never changes a database that exists: its page says when it is not in UTF-8, and a
restore gives a new one with the same encoding, so that every old backup still comes back
([#880](https://github.com/sokmo-io/sokmo/issues/880)).

**When the first address of a name does not answer, Sokmo tries the next one.** Before the panel calls an address that
somebody typed, it checks every address behind the name, but it then used only the first. A panel with an IPv6 address and
no working way out over IPv6 could not reach a backup storage, a webhook, the sign of life, a site's icon or the domain of a
status page, although IPv4 worked. Now it tries up to three addresses of each kind, all of them checked, and the time for
the connection is shared between them. One private address still refuses the whole name
([#881](https://github.com/sokmo-io/sokmo/issues/881)).

**A server that does not see its own public address connects with the same command.** On clouds such as Google Cloud the
server has only a private address, and the command stopped with "Assign a public IP to the server". Now Sokmo shows the
address that the command called from, and an owner confirms it. Sokmo then signs in there once and goes on only when the
SSH host key is the one of this server. Before that it connects to nothing. When there is no public address at all, the
command and the page say which addresses were found, and the page offers to enter the details by hand. Details entered by
hand now also end a command whose checks failed ([#879](https://github.com/sokmo-io/sokmo/issues/879)).

**The installer says how to set Cloudflare.** When the domain of the panel goes through Cloudflare with the mode
"Flexible", the panel goes in circles and does not open. The installer now says what to do there, and in which order:
the record on "DNS only" until the panel opens, then "Full (strict)" under SSL/TLS, Overview, Configure, and then the
proxy. A domain that does not go through Cloudflare shows nothing about it
([#869](https://github.com/sokmo-io/sokmo/issues/869)).

**Sokmo names the likely setting at Cloudflare when visitors go in circles.** With the mode "Flexible", Cloudflare asks the
server over HTTP, the server answers with HTTPS, and the browser stops with "too many redirects". Sokmo then said that the
domain leads somewhere else. Now it says "Goes in circles" and what to do: set SSL/TLS at Cloudflare to "Full (strict)",
or look for a redirect rule there. It says so only when three answers show it, from Cloudflare and from the server itself,
so a circle that the app makes gets no wrong advice. Under the domains of a site that goes through Cloudflare stands which
mode it needs once the server has a certificate, before anything breaks. A domain counts as one that redirects here only
when the answer has the status of a redirect ([#869](https://github.com/sokmo-io/sokmo/issues/869)).

**The owner account is one form and not two.** After the private link of the installer and "Create account", the panel
asked for the same password again. Now this person is signed in at once, and the next page is the second factor. While
one is required, which is the default, every other page stays closed until it is there. The session is a new one and starts
empty. The link still works once: when two people send the form at the same time, there is one owner, and only that person
is signed in
([#870](https://github.com/sokmo-io/sokmo/issues/870)).

**Behind Cloudflare, a certificate renews on Nginx with "Always Use HTTPS" too.** That switch also sends the certificate
authority to HTTPS. Nginx answered it only over HTTP, so the certificate did not renew, and when it expired visitors got
error 526. Now every server of Nginx that has a certificate answers there itself: sites, redirecting domains, the panel
and status pages. The app never sees these questions, and no limit or rule of a site counts for them. Sites that exist
get it with sokmo-agent 0.17.0, without a restart of an app, and the panel with its next update. An expired or missing
certificate still cannot come through Cloudflare with the switch on. Sokmo now says so under **Domains** and names the
way out: set the record to "DNS only" until the certificate is there. On a server that Sokmo sets up from now on, an expired
certificate is ordered again within a minute after that ([#940](https://github.com/sokmo-io/sokmo/issues/940)).

**After an update of the panel that was cut off, PostgreSQL gets its security updates again.** During an update the
database packages are on hold, so that the database does not restart. When the power went in between, the hold stayed, and
nothing showed it. Now it ends however the update ends, at the latest at the next start of the server. When another
program uses `apt` at that moment, Sokmo tries again every 10 minutes. A package that you put on hold yourself stays on
hold. An update also no longer stops because the page with the signing key of the web server is away, which it does not
need, and the panel's scheduler no longer runs twice after an update that was cut off
([#635](https://github.com/sokmo-io/sokmo/issues/635)).

**A site never gets ready with a closed database.** When a setup failed, Sokmo closed the login on the database server
again. When the answer to that was lost, the next try took the login for open, called the site ready, and the app could
not reach its database. Now Sokmo saves that the login is not sure before it asks the server, and the next setup makes it
again with the same password. The site page says that the database may still be open, beside whatever stopped the last
try, until a setup is done or the server confirms that it is closed. When a deletion stops after it closed the database,
the page says that the site has none and offers the setup, and a first deploy waits for it. `site_status` for agents says
so too. A setup never brings back a database that the app has left, and never closes a login that a running app may be
using. When such a login is open at another address, the setup stops and says what to check. A Laravel PHP app that reads
`DB_HOST` and the keys beside it gets its login there, and another `DATABASE_URL` stays as it is ([#826](https://github.com/sokmo-io/sokmo/issues/826)).

**The panel has themes, and a new look at the start.** Settings, Appearance shows five, each as a small picture of the
panel: Raised, Dark, Harbour, Light and Paper ([#228](https://github.com/sokmo-io/sokmo/issues/228)):

- **Raised is the default.** Its cards have layers and clearly stand out from a dark page. Whoever chose Light, Follow
  this device, Dimmed or Black before keeps it; the two tones are now a theme of your own. Dark was the default, so
  Sokmo cannot tell who chose it: pick it again under Appearance. It looks as before, only its fields, quiet texts and
  "no data" marks are easier to see.
- You pick an accent, a style for the cards, the corners (sharp, normal or rounder) and the colour of the side menu, or
  make your own theme from three colours. The menu stays quiet, gets a deep shade of your accent, or has any colour of
  your own, also a dark one beside a light page; on a phone the bar at the bottom has it. Sokmo works out the rest, so
  that every text can be read, and says when a colour had to move. The main button stays neutral in the five themes,
  and has your accent in a theme of your own or after you change the accent.
- **You can have up to 20 themes of your own, and share them.** Export gives a small file or its text, on a phone
  through the share sheet when the browser has one. Import takes a file, a dropped file or pasted text, and shows the
  theme before it is added. A file holds only a name, colours and the style; everything else in it is left out and
  named. An imported theme never takes the place of one that you have. You can rename, copy and remove your themes, and Undo
  brings a removed one back. The one that you made before is the first in the list.
- **"Surprise me" makes a theme for you.** Each press shows another one, with page, accent, cards, corners and menu that go
  together, and every text in it can be read. It only shows in this tab until you press Keep and give it a name. Undo
  brings back the theme from before the first press, and so does loading the page again
  ([#943](https://github.com/sokmo-io/sokmo/issues/943)).
- **Your theme follows your account.** A new browser has it from the first page after you sign in, and a change on one
  device comes to the others with their next page. "Follow this device" is part of it: each device then goes by its own
  day and dark. When a browser and the account had different themes before, nothing changes until you choose one under
  Appearance. With "Same on all your devices" off, a browser keeps its own; when you turn it on again, Sokmo asks your
  account for its newest theme first. After you sign out, the browser has the default look, so the next person on a
  shared computer does not see your theme.
- The light mode is new: a grey page, white cards with a soft shadow, and stronger colours for the states.

**Sokmo asks the server which copies of a database there are, and which restore made them.** This needs sokmo-agent 0.17.0
and PostgreSQL ([#819](https://github.com/sokmo-io/sokmo/issues/819),
[#831](https://github.com/sokmo-io/sokmo/issues/831)):

- When you delete a site with its database, the page names every copy on the server with its size of now, also one that
  Sokmo had lost sight of. If there is a copy that you did not see, the site stays as it is, and the page names that copy.
  You agree to a copy and not to its name: when another restore made the database that has the name by now, nothing is
  deleted. Sokmo deletes at most 1,000 copies at once, and says so when there are more.
- The Diary names the databases that the server really deleted with a site.
- A removal goes by the agent version that each server says at that moment, the database server too. When one is older or
  does not say it, nothing is removed. A site whose database server is gone can still go without its database.
- When nobody heard how a restore or a switch ended, Sokmo finds that out for a database on another server too.
- A database only counts as the one of a restore when the server has the mark of this site and this restore on it. The name
  alone was enough before. This part works with an older agent too, for a database on the site's own server. When another
  database has the name, the page says so, and **Stop** leaves that database alone.
- A restore or weekly test that was cut off can leave a temporary database and login. Sokmo now remembers it, also after
  **Stop**, and asks the server until both are gone. **Backups** says when they are still there, and why.
- When nobody heard whether a restore made the database that you remove, the server compares that first. With an older
  agent the removal waits, and the page asks for the update. Restore tests on that server go on meanwhile.
- **Stop** does not remove the copy of a restore while the server still works on it. The page says so, and you can press it
  again.

MySQL and MariaDB have no such mark on a database. Sokmo says there that it does not know.

**An installation of updates no longer stands still for up to an hour.** Sokmo's check of the sites could wait for the
installation while the installation waited for that check, also at night. This needs sokmo-agent 0.17.0
([#852](https://github.com/sokmo-io/sokmo/issues/852)).

**The updates page also says what waits for the web server, and what no server does by itself.** A waiting Nginx or Caddy
counted as "other packages", and the page said that no security update waits. Now both count, with their version. The
page has a row for each program: its version, whether the server installs it by itself, what is wrong with its source,
and the command where a person has to act. The overview and the list of servers say the same. A source of packages that
could not be read at the last look makes the server "unknown" at once, and no longer only after 48 hours. The page warns
60 days before the key of a source ends. This needs sokmo-agent 0.17.0, except for the source that cannot be read
([#225](https://github.com/sokmo-io/sokmo/issues/225)).

**A server whose agent is newer than Sokmo no longer looks broken.** The agent can be newer than the panel, and then it
may say something that the panel does not know. Sokmo took that for a refusal or for a server that is away, and could end
a build, an installation, a backup or a deploy that went on there. Now it says that the agent is newer and that Sokmo
needs an update, ends nothing, and shows the rest of the answer. A job that ended in an unknown way is never a success.
An agent with a newer protocol number is only asked for its version until Sokmo is updated, and the page of the server
and every action on it say so. When the server counted something that Sokmo does not know, Protection says that instead
of "Nobody was refused". The real answers of the agents 0.16.0 and 0.17.0 are kept as files, and a test reads all of
them. [Which panel works with which agent](docs/supported-versions.md#which-panel-works-with-which-agent) is written
down now ([#734](https://github.com/sokmo-io/sokmo/issues/734)).

**A security release of the panel shows at once, and as urgent.** A release can say that it closes a security problem:
since which version, and what could happen, in one sentence. The panel believes it only when the signature of the release
covers it, with the same key that an update checks. A panel that has the problem then shows a red notice with the way to
update, until the update is there, and its owner's team gets one message. **Remind me tomorrow** hides the notice for one
person and one day. When the release is taken back, the warning stays without a way to update. A panel that never had the
problem shows a normal new version, and one that skips versions hears of every fix in between. The panel now looks for a
new version every three hours instead of once a day, each panel at its own minute. The steps for publishing such a release
are in [ops/README.md](ops/README.md#publish-a-security-release) ([#723](https://github.com/sokmo-io/sokmo/issues/723)). A
notification channel also keeps working when it names an event that only a newer version knows.

**A domain says why its certificate does not come.** Under **Settings → Domains**, in the place of "Certificate on its
way", you now read what stopped it and what to do: a `CAA` record that does not allow Let's Encrypt, too many
certificates for the domain and until when, a name that still leads to another server, a closed port 80 or 443, a proxy or
redirect that gives a wrong answer, or Let's Encrypt itself is away. Below it stand the last try and the next one. A
reason that Sokmo does not know is shown in the words of Let's Encrypt. The own domain of a status page says the same when
the panel's server uses Nginx. Sites need sokmo-agent 0.17.0 on their server
([#680](https://github.com/sokmo-io/sokmo/issues/680)).

**Going back to a backup of the panel is one command, and it leaves your other sites alone.** The guide had a block to
paste, which started the panel also when the backup was only half restored.

- `restore.sh`, which the installer puts on the server, restores a backup beside the panel's database while the panel goes
  on. Only a whole one takes its place, in one step, and the version of the backup has to work with it before anybody
  reaches the panel again. When anything fails, the panel runs as before, also after a power cut in the middle or
  when the connection to the server is lost. When Sokmo cannot make sure of that, the panel stays off and the script says
  what to do. The database from before stays, and the script says how to remove it. An upgrade over SSH that is stopped
  also goes back when more than one signal comes
  ([#839](https://github.com/sokmo-io/sokmo/issues/839), [#853](https://github.com/sokmo-io/sokmo/issues/853)).
- After that, the panel can know a site by a number that another site on the server has by now. Every command that changes
  a site by its number now names whose site it means, and the server refuses it for another one. Removing such a site
  changes nothing on any server and takes it out of the panel only, and the Diary says so. A removal needs
  sokmo-agent 0.17.0 ([#837](https://github.com/sokmo-io/sokmo/issues/837)).
- A password change that goes on after a restore no longer writes an older `.env` over a newer one. It stops, says that the
  server has other settings, and changes nothing there ([#838](https://github.com/sokmo-io/sokmo/issues/838)).

**An update of the panel that goes wrong no longer leaves something behind:**

- The backup from before the first failed try stays until an upgrade works, also on a panel that had no saved settings
  ([#840](https://github.com/sokmo-io/sokmo/issues/840)).
- When the disk is full, the last whole report of an update stays. A report that cannot be read ends the update after an
  hour, so deploys go on ([#841](https://github.com/sokmo-io/sokmo/issues/841)).
- `--domain` with another domain on a server that has the panel also changes `APP_URL`, so you can sign in there.
  When that run is cut off, the next one finishes the change ([#842](https://github.com/sokmo-io/sokmo/issues/842)).
- When the network is away for a moment during a step, the update ends at once as failed, and deploys no longer wait for
  an hour ([#843](https://github.com/sokmo-io/sokmo/issues/843)).

**Restore tests and second tries survive an interruption.** A restore test that Sokmo stops for a deploy, an
installation or your own restore goes back in line, also when the server's answer gets lost. It has four hours again to
start, for up to a day. A test that you stop stays stopped
([#830](https://github.com/sokmo-io/sokmo/issues/830)). A scheduled backup counts as failed twice only when both
tries went to the bucket that the schedule uses now, and a new bucket gets a second try of its own. When you remove a
failed backup from the list, the second try still comes. The card **The first copy failed** shows why the schedule's own
copy failed, not one that you sent to another bucket ([#835](https://github.com/sokmo-io/sokmo/issues/835)).

**Sokmo knows better which code was live.** A release whose deploy failed because of the server, after the switch, was
live too. Sokmo forgot that as soon as another release went live, so a late message could bring its code back after a
rollback. A deploy that never began, that failed before the switch, or whose build you stopped, no longer counts as one
that may be live. While Sokmo asks the server which release is live, an older build waits in more cases than before, and
**Deploy now** offers no new build of GitHub Actions and says why. A site that its own server builds still gets a new
build of the newest commit. When the server was away for more than a day, opening **Deploy now** asks it again. A release
that you pick under **Deployments** still goes live. The reason of a skipped build says how to deploy it all the same:
start its run again on GitHub. On a site that its own server builds, a late push from before a deploy by hand no longer
builds an old commit when the branch has a newer one, and the second of two pushes in one second after a rollback is no
longer lost (part of
[#809](https://github.com/sokmo-io/sokmo/issues/809) and [#810](https://github.com/sokmo-io/sokmo/issues/810)).

**A push is no longer lost while you put an existing release live**, on a site that its own server builds. When you set
the branch back to an old commit during that deploy or shortly after it, Sokmo took the push for one it knew. Now it is
built after your deploy, and a late or repeated message about code that the site had already still does not undo a
rollback. The same holds for a push back to an old commit just after you changed from GitHub Actions to builds on the
server. When a branch is deleted on GitHub while Sokmo asks which push is newer, an older push that waits ends too. An
older build of GitHub no longer replaces newer code that is live although its deploy failed, and waits while Sokmo asks
the server which release is live. **Deploy now** no longer offers a build from before the live release. **Settings →
Build** says when Sokmo still asks GitHub which commit is the newest, and the button for more memory works on very small
servers too ([#799](https://github.com/sokmo-io/sokmo/issues/799), [#801](https://github.com/sokmo-io/sokmo/issues/801),
[#802](https://github.com/sokmo-io/sokmo/issues/802), [#803](https://github.com/sokmo-io/sokmo/issues/803),
[#804](https://github.com/sokmo-io/sokmo/issues/804), [#805](https://github.com/sokmo-io/sokmo/issues/805),
[#807](https://github.com/sokmo-io/sokmo/issues/807)).

**Error messages say what to do next**, from the install of the panel to the first live site. Each says what happened, then
one thing to do, and only what Sokmo knows at that place. A download that fails tells a missing file, a full disk and a
network problem apart. A connect command that expired says so: with `wget` it ended without a word. A build on your server
names what it could not get: the code, a package or Composer. A database on another server says whether it was not finished,
could not be opened, or gave no answer. When Sokmo cannot clean up after it, the message adds that the access may still be
open, and on which server. When only the public address of a site fails, the deploy says that the app itself answered, and
no longer sends you to the log of the app ([#796](https://github.com/sokmo-io/sokmo/issues/796)).

**Work that was cut off comes to an end, and the page says what is true.** The panel could stop at a bad moment, or be off
for some days, and then some things waited for ever or said something wrong:

- A new site with PostgreSQL gets its first setup also when the panel stopped just after you made the site
  ([#812](https://github.com/sokmo-io/sokmo/issues/812)).
- A new server at DigitalOcean that Sokmo asked for more than a day ago is looked for again. You can then go on, try again
  or remove it. When a droplet only looks like the one that Sokmo asked for, the page shows it to you. Sokmo then takes over
  nothing and orders nothing until you say which it is ([#813](https://github.com/sokmo-io/sokmo/issues/813)).
- A change of the main domain that waited for 45 minutes is over, as the page says. It no longer happens later
  ([#814](https://github.com/sokmo-io/sokmo/issues/814)).
- When the DNS of a status page's own domain gives no answer for three hours, visitors see the page at the panel's address
  until the domain works again. The domain keeps its certificate, and it stays in use when only the panel's own name has no
  answer ([#815](https://github.com/sokmo-io/sokmo/issues/815)).
- Deploys and setups go on after you cancel an update of the panel, also when the panel was just holding them back. They
  still wait when a newer update has begun meanwhile ([#816](https://github.com/sokmo-io/sokmo/issues/816)).
- A restore whose record on the server is damaged no longer stops the backups and tests of all sites on that server. It
  stays on the page until its end is known, and **Stop** removes the database that it may have left. When you delete
  the site and keep its databases, that one stays too ([#817](https://github.com/sokmo-io/sokmo/issues/817)).
- Sokmo says that a switch to a restored database never started only when it knows that. Without a record of the server it
  looks at the names of the databases, so **Go back** stays when the switch did happen. When it cannot tell, it says so,
  marks neither database as the one in use, and names both when you delete the site. You can still take away a person's
  database login then. For a database on another server it cannot look yet
  ([#818](https://github.com/sokmo-io/sokmo/issues/818)).

**Five places where two features met** and one of them lost:

- **Restore by hand** makes the new database and reads the backup into it with one command. If there is a database with
  that name already, the command stops and changes nothing. Before, a second command went on, and for MySQL and MariaDB it
  replaced the tables that were there. If you wrote down the old commands, use the new ones
  ([#821](https://github.com/sokmo-io/sokmo/issues/821)).
- **A rollback or a deploy** first lets the pages of that release through. An app with an admin page such as `/adminer`
  could answer 404 there for some minutes, because the protection still went by the release before
  ([#825](https://github.com/sokmo-io/sokmo/issues/825)).
- **A backup that you send to another bucket** no longer ends the alert of a schedule whose own bucket fails. The schedule
  makes its own copy, also its second try, and Sokmo deletes no old ones until that works. This holds for old copies too
  that were about to be deleted ([#822](https://github.com/sokmo-io/sokmo/issues/822)).
- **MySQL and MariaDB** are installed also while a restore test runs. The test stops and runs again later. When the server
  is installing a PHP version, the installation waits up to 30 minutes for it, not only that of a new site. During a
  backup, your own restore, the removal of a PHP version or a change of a site's PHP, Sokmo still says at once that you have
  to try again later ([#823](https://github.com/sokmo-io/sokmo/issues/823)).
- **A build on a web server** no longer holds up the restore tests, and with them the first backups, of every site on its
  database server
  ([#824](https://github.com/sokmo-io/sokmo/issues/824)).

**A server knows the panel's address by itself.** Setup turns on a guard that blocks an address after failed SSH logins,
and it must never block the panel. Until now the owner had to write the address into the panel's `.env` and restart it.
Now each new server takes the address that the panel comes from. `SOKMO_PANEL_IP` stays for a panel with several addresses
or one that changes, and always wins ([#795](https://github.com/sokmo-io/sokmo/issues/795)).

**Composer on your servers stays up to date by itself.** Once a day a build looks for a newer version of Composer 2, takes
it and keeps the one from before. The log says so. When getcomposer.org does not answer, the build goes on with the version
that is there. You can still go back to the one from before: the server then stays with it until you press **Keep up to
date**. The **Updates** page of the server says which of the two holds
([#788](https://github.com/sokmo-io/sokmo/issues/788)). An update and going back install exactly the version that the page
showed, also when a build or a new release changes the versions while your change waits. When a build brought a newer one
by then, that one stays. It needs sokmo-agent 0.17.0.

**The panel installs with one short line**, `curl -fsSL https://sokmo.io/install.sh | sudo bash`, once the first release is
out. It looks at the server, asks for the domain, the email and the web server, and says at once when the domain does not
lead to this server yet. Each part of the work has one line with its time, and the full output is in
`/var/log/sokmo-install.log`. At the end stands the private link that creates the owner account. On a server that has the
panel, the same line asks nothing and updates it. All options work as before, and with `--domain` nothing is asked. The
first screen shows the logo of Sokmo where the terminal has colours and room for it.

**An installation of MySQL or MariaDB that is interrupted** ends with what the server really has. When Sokmo finds the
other program there, it says so on the sites that wait and in the Diary, and does not say that it installed that one. When
it finds another version, a new try and the page of the two servers take that version. The reason why an installation
failed, such as a file that is in the way, reaches the page of the site also when Sokmo hears it later. A slow answer of
the server no longer counts as the end of an installation, and a new site no longer waits for one that ended at that
moment ([#784](https://github.com/sokmo-io/sokmo/issues/784)).

A Laravel PHP app can be **built on its own server**. You push, the server gets the code of that commit, installs the
packages and puts it live, without a workflow file in the repository. New sites without such a file get this suggested. Each
site has the choice in **Settings → Build**, and GitHub Actions goes on for every site you have. An app with a build script
in `package.json` needs Node.js, so it stays with GitHub Actions for now, and the page says why. Your sites come first: a
build has limits for memory, disk and time, one runs at a time, and when something gets short the build ends and no site
does. The page of the deploy shows each step while it runs. When a build fails, it says why in one sentence and has a button
for what helps, such as more memory or a missing PHP extension. You can stop a build, and the live release is not touched. A
build runs the app's own code and that of its packages on this server, so only build code you trust. It cannot read your
sites, their `.env` or their databases. See [Builds on your own server](docs/builds.md). It needs sokmo-agent 0.17.0.

On the same page you can write commands that run before and after a release goes live, also for a PHP site that GitHub
Actions builds. When the first one fails, the old release stays. The **Updates** page of a server shows its Composer, with
the newest version and the way back. Agents use `get_build` and `set_build`, and `deploy_site` builds the newest commit.

**Watching a backup or a restore** keeps no worker of the panel busy any more. Sokmo looks at it for a moment, does other
work, and looks again after two to four seconds. So eight backups at once no longer hold up the checks of your sites.
Icons of sites are looked up over the day, and not all at midnight
([#730](https://github.com/sokmo-io/sokmo/issues/730)).

**Builds:** a site gets only builds whose commit is on its own branch now. A tag with the name of the branch, or a commit
that was taken off the branch, no longer goes live, and the skipped deploy says why. The search for missed builds looks at
the branch of each site, so many builds of other branches no longer hide one
([#753](https://github.com/sokmo-io/sokmo/issues/753)). When GitHub does not answer, the deploy waits and asks again for
about eight hours. A site knows its repository by GitHub's number: when you rename the repository, the site follows it by
itself. When Sokmo cannot reach that repository any more, the page of the site says so, and another one with the same name
does not take its place. **Deploy now** leaves out a waiting build when its commit is gone from the branch, and asks you to
look again when somebody chose another branch meanwhile. It also says when the GitHub App is not connected. A release that
you pick yourself, and a rollback, work as before.

**Backups:** the file that is restored is the file that was made. Sokmo remembers a mark of each file when the backup is
complete, and does not restore another file in its place. Backups from before still open, and get their mark by themselves.
A restore of one without a mark looks at the older ones first. A new backup that does not open with your key counts as
failed, and the Diary names old ones that do not open by site and date. The size of a database comes only from that database.

**Addresses:** a server needs an address of its own, so not one that points back to the panel. Private networks work as
before. `SOKMO_PRIVATE_SERVERS=false` turns them off, for a panel that strangers can sign in to. When you change the address
or the port of a server that waits for its setup, you verify its host key again. A health check connects only to an address
that it looked at, and says no more than "did not answer" about a private one.

**Security page:** the command that closes an open `.env` stays in the folder of the site and does not follow a link.

**AI clients** learn that lines of a log, and names from a repository, are data that others wrote. A folder or a workflow
with an unusual name is not repeated to them; for such a folder they ask you. Saving a status page has a limit of 20 times a
minute. A `Cargo.toml` with very many levels is left out when Sokmo looks at a repository.

**A new panel** says on the page for the first owner that only the private link from the server opens it. The installer
explains `--email` as what it is, a contact address for Let's Encrypt, which sends no warning before a certificate expires.

**A PHP site that goes back to an older release** has as much time for the caching of its settings as the agent gives it,
five minutes instead of two. On a very slow server, Sokmo could give up while the server still worked.

**The regular check of a server** asks for the old releases of up to 50 sites with one command, and once an hour. Before, it
opened one connection for each site every five minutes. After a deploy, the list is still read at once.

**A failed update of the agent** waits an hour before the next try, also when a change of SSH keys waits on that server.
A new change of SSH keys may try again after two minutes.
Before, such a change started the update again every five minutes.

**A long output** says where lines are missing. A step of a deploy or a setup keeps the end of what it printed, and now a
sentence stands at the place where Sokmo left out lines, or the rest of one very long line.

**Status pages** show the three newest notes of an open incident, and the older ones after a press. Before, up to 100 notes
stood above everything else on the page.

**Restart** of a site runs once at a time. Before, a second press, an agent that asked at the same moment, or the restart on
the Environment tab sent a second restart into the first. A restart now says that another one may still run, also when the
browser stopped waiting or the connection to the server ended, and an update of the environment waits for it. If the
connection ends while a site changes its database, Sokmo no longer puts the old address back: the app may have saved data in
the new database already. Each person can restart 20 times a minute, in the panel and through agents together. In the
panel, test messages, deploys, SSH keys of a site, and the forms that ask GitHub or the name servers have a limit too.
Normal use does not reach them.

When the connection breaks at the moment Sokmo starts a change of PHP, the installation of a database program or the removal
of a PHP version, the server can still begin with it. The panel no longer says at once that it failed. It asks the server for
three minutes.

**Invitations** have a new page. It shows who invites you, to which team, and what you may do there. Someone new types a
name and a password, then the six-digit code that Sokmo sends to the invited address. The code works for 10 minutes and
five tries. The page says nothing about whether an address has an account until the code is right. Without a mail server
there is no code, and the link alone makes the account, as before.

Emails have a design now. An alert about a site shows its last checks and what happened around the first one that failed,
the daily summary draws when something was down, and an invitation says what you may do in the team. They stay readable when
a mail program turns them dark, load nothing from the internet, and carry the same words as plain text.

**Confirm access**, the last question before a server is set up, is one list now: the keys on the server, another key, or
your provider's console. Every key has the whole width, also on a phone, with its full fingerprint and the command that shows
the one on your computer. One button goes on and says what it does.

A dialog no longer opens on top of another one. When an action asks you to confirm that it is you, the same window changes to
that step, and **Back** returns to what you were doing with everything still filled in. "Confirm it's you" shows what you are
about to do and one way to confirm it, with the others below. The security settings, where you add a
passkey or a 2FA code, open in a new tab from there.

Every password field has a button that shows what you typed and hides it again. The first owner of a panel, and a person who
joins by invitation, now type their new password twice, so a typing mistake no longer locks them out. `sokmo:install` asks for
it twice too.

**Signing in** has a limit for each network too: 30 failed tries in a minute and 200 in an hour, for all email addresses
together. A browser that signed in to your account before has its own count, so tries from somewhere else do not keep you
out. The code page waits 10 minutes after the password, and ends when your password changes or you sign out everywhere. The
QR code of a new authenticator app shows for 15 minutes, only in the browser where you started. Then the page takes it away
and offers a new one. When you have to confirm it’s you in between, the same setup goes on. A setup that you did not finish
before this version has to be started again.

**Confirm it’s you** now also comes before you save or remove a value in **Environment**, before you save a pasted `.env`,
and before you keep backups for a shorter time, because that deletes older ones. What you typed stays. When a paste names a
key twice, the last line counts.

**The Diary** no longer shows the email address of a person who signed in, signed out everywhere or changed two-factor
sign-in. Rows from before lose it too, and the name stays. A search uses the first 200 characters and 10 words.

**AI clients:** an app that asks for something Sokmo does not support, and that Sokmo does not know, no longer sends you to
its address at once. A page names the app and the address, and you choose. Apps that register and are never allowed go after
3 days, and not after 7. The tools for repositories, branches and DNS need a person who is an owner or admin now.

**What a setup step printed** and why it stopped is only for owners and admins. Everybody in the team still sees the steps,
how they went and how long they took.

A key that you choose on a server that waits for its setup counts for that server only, and no longer adds the key to your
account. It counts while you are an owner of the team. The page shows the whole fingerprint, and the Diary has a line. Keys
that came into your account this way before stay there: look at **Settings → SSH keys** and delete the ones you do not know.
A droplet that Sokmo made has to report from its own address. A report from another one waits for an owner.

Secrets are hidden in more places and in more forms. A value stays hidden in logs after you replace or remove it, also when
the `.env` has it in single quotes, when it is made of other keys, and when the app prints it as JSON or in an address. The
MCP tool `app_log` hides the same as the Logs page, and each of its lines begins with the time. It needs sokmo-agent 0.7.4
on the server, and says so when the agent is older. The Diary hides a value also when you mark it as a secret later. The
upgrade cleans the reasons of deploys that are in the Diary already.

Reading a log has a size limit, and so has every other answer of a server. A log that writes very many short lines no longer
slows the panel down. A log entry shows 2,000 lines at most. The output of a deploy step keeps its end, as before, and the
steps themselves are never lost.

Storage that answers slowly no longer holds up the other work of the panel. Sokmo asks again less and less often, for a day
as before, and only a few backups wait for such an answer at the same time. The same goes for what a stopped or
interrupted backup left in storage. The test of a storage connection ends after a minute at the latest.

Answers of webhooks and files of a repository are read up to a limit. An incident can have 100 notes, and you can always
close it. Status pages show the newest notes and keep their pictures in a fixed amount of memory.

A site can have its database in **MariaDB**, on its own server or on a database server: version 12.3, or 11.8. It stands
beside MySQL, PostgreSQL and SQLite in the form for a new site, for a new pair of servers and on the Databases page of a server.
An app whose files name MariaDB gets it as the suggestion. Backups with their tests, updates, logs, the security checks and the
messages about a database that stopped work as with MySQL and say MariaDB. A server has MySQL or MariaDB, not both, and the
other one is off with the reason. MariaDB needs sokmo-agent 0.17.0, and a Laravel PHP app needs Laravel 11 or newer for it.
Your AI client can choose it too, and is asked which database when a Laravel PHP app does not say.

**When Sokmo loses a server while it installs MySQL or MariaDB**, that choice stays until the server answers again, also when
you try again before that. Then Sokmo looks what is there and goes on by itself. The project page says meanwhile that Sokmo
waits for the server. An installation that ended halfway, for
example because the power failed, can only go on with the same program and version, and the form offers just that one. This
needs sokmo-agent 0.17.0. Two servers that wait for their connection keep the choice of their database too, and both need
that agent for MariaDB before Sokmo connects them.
The command that restores a backup of MySQL by hand works for a name with a dash.

A new site on PHP that does not say which database it uses gets **MySQL** as the suggestion, because most Laravel apps on
PHP use it. Rust and Go apps still get PostgreSQL. When the files of the app name a database, that one is suggested as
before, and you can always choose another one.

The form for an app server and a database server has room for the name beside "Suggested" on a small laptop. The form for
one server says that MySQL can be added later.

The Diary says what changed in **Protection** of a site and in how its visitors arrive. Until now it called some of these a
new main domain.

**Protection** now looks at files that visitors send. On a PHP site it refuses a PHP script, a photo with code in it, a file
that only says it is a photo, and files such as `.htaccess`, before your app gets them. The app shows its own error for a
failed upload. SVG, HTML and XML files below `/storage` open without scripts on every site. **Watch** counts and refuses
nobody. Both checks have their own switch, and one page can be allowed to take scripts. The page shows how many files
reached your app, how many open without scripts and how many were refused. Press **Look** to see what a refused file said it
was, what it is, and which page and address it came from. An app that loads a file of its own before each request keeps it,
and then the first check does not run. The names of files and what is in them are never kept. When the server cannot keep
what checks the files, your site goes on without it and the page says so. Refused files have their own numbers, apart from
refused requests: the app still gets the request. It needs sokmo-agent 0.16.0. See
[Files that visitors send](docs/protection.md#files-that-visitors-send).

A push goes live also when GitHub's message about it never arrives, because the panel was away or the message was lost.
Every ten minutes Sokmo asks GitHub for builds that it did not hear about, and deploys the newest one of each site. The
Diary says when it found a build this way. It never deploys a build twice, and it leaves alone what is older than a
rollback, than a change of the branch, or than seven days. For sites that are there already, it starts with this version.

Visitors of a Rust or Go site behind Caddy no longer get an error when you deploy while the old release still works on a
long request. Caddy now lets them wait for up to 30 seconds, and it was 10. The old release may take 20 seconds to finish.
When an app is really down, its visitors also wait 30 seconds for the error, and Caddy needs more memory while many of
them wait. Nginx waited long enough already. Your sites get the new file with sokmo-agent 0.17.0, without a restart of the
app.

Two migrations of a Rust or Go site no longer run at the same time. When the connection broke or the time was over, a
migration could go on while the panel called the deploy failed, and the next deploy started a second one beside it. Now
that deploy stops and says that another command of the site is still running. A migration that reaches its 15 minutes is
told to stop. For PHP sites the step now has time for the migrations and for the caching after them.

A deploy whose connection breaks while the new release goes live no longer says that the old one is still there. The panel
says that it does not know, asks the server, and shows what is really live. It also asks when the panel itself stopped
before it could. The server can still be busy with that switch. Going back now waits for it, up to 50 seconds, and until
it is over the panel does not take an answer about the live release. A release in which a migration still runs is not
deleted or downloaded again. When the restart after a switch fails, the old release can still answer, so the panel no
longer says that the site is healthy and asks the server what runs. A late message no longer says that the old release is
live when the new one is, and the messages name the health page of the site instead of `/up`.

An upgrade of a panel with a long history no longer stops at a large index. The panel ends every question to its database
after 30 seconds, and the upgrade had the same limit. It has 40 minutes now. Pages keep their 30 seconds.

Each server has a new page, **Tuning**. It shows how the memory is shared, which values are right already, and what can be
better. The first such value is the way to the database: sites from before still reach PostgreSQL on their own server over
the network address. **Use the plan** gives them the direct way that new sites have. Sokmo changes one site after the
other and checks each one. A site that stops answering gets its old address back, and the rest stays as it is. When the
server does not answer meanwhile, Sokmo tries again until the old address is back. **Go back** brings the old addresses
back later. PHP sites reload, Rust and Go sites restart for some seconds, and the page names them before you press. No
other site changes. An address that you wrote yourself stays, also when you wrote it on the server, and the page says why a
site is left out. Agents use `server_tuning` and `apply_server_tuning`. It needs sokmo-agent 0.10.0.

A Backups page that stays open no longer reads the whole history of the team again and again. On a panel with a long
history PostgreSQL could change its way of answering after a few minutes, and then read every backup each time the page
asked for news. The page of a deploy and the list of deleted backups had the same weakness.

A rollback that could not begin, because the server did not answer, no longer takes its release out of the list. You can
choose it again once the server is back. Until now only a new deploy of that release helped.

**Retry setup** leaves you on the tab where you pressed it. The steps are shown there too.

A new release of a PHP site now has to answer before visitors get it. Sokmo starts it beside the live one, on the same
server, and asks its health page. Only then it goes live. A release that fails is never shown to anybody: the deploy ends as
failed, the live release goes on, and there is nothing to roll back. The log says why, also when PHP itself could not load
the code. Going back to an older release starts with the same step. Migrations run before it and are not reversed. When the
trial or the live release fails after them, the deploy says so. When the server has less than 90 MB of free memory, or runs
out of it during the trial, the deploy goes on as before and says so. This needs sokmo-agent 0.16.0. Rust and Go sites
deploy as before.

Every site has a new tab, **Protection**. It refuses pages that only scanners ask for, such as `/.env`, or `/wp-login.php`
on a site without WordPress, and visitors who sign in or ask far too often. It is off at first, and then no file of the
site changes. **Watch** counts for 7 days what it would refuse and stops nobody, then you turn it on. The tab shows how many
requests came through, what was refused and why. Choose how many sign-in tries and requests one visitor may make in a
minute. Allow an address, a page or a kind of page, and take that back. When a limit refuses far more than usual, your team
hears it once, and the limit stays on until you decide. **Protection** on the Sites page shows the state of all sites. The
limits need Nginx, on Caddy only the scanner check works. Behind Cloudflare or a proxy they wait until the site says how its
visitors arrive. The panel keeps sums for each hour and no addresses. Protection does not repair a weakness in your app.
Agents use `get_protection` and `set_protection`. It needs sokmo-agent 0.16.0. See
[Protection of a site](docs/protection.md).

A page that was open before a deploy still finds its scripts and styles. Until now they were gone with the old release, so
the next click in a React or Vue app could fail. A release that goes live now also gets the built files of the releases that
Sokmo keeps, when their name has a hash. They are links and take no space. This works with the agent that your servers have.

Asking for a restore while a deploy of the same site starts no longer ends in an error page. Both waited for each other,
until PostgreSQL ended one of them. No data was lost.

A site now says how its visitors arrive: straight to the server, through Cloudflare, or through your own proxies. Your app
then gets each visitor's own address, without a change in its code, and no longer locks everybody out when it limits
logins. A header that somebody makes up and sends straight to the server changes nothing. In the settings of the site,
under Domains, **How visitors arrive** shows when all visitors come with one address, and sets it up. Sokmo sees when a
domain leads to Cloudflare, suggests the right choice and says "Live, behind Cloudflare". Before, it called such a domain
wrong. Cloudflare hides which server a domain leads to. To make such a domain the main one, set its record there to "DNS
only" until the change is done. Agents change the setting with `set_arrival`. It needs sokmo-agent 0.16.0.

The app of a new site reaches PostgreSQL on the same server over its socket, which is a shorter way than the network
address: `DATABASE_URL` ends with `?host=/var/run/postgresql`. Laravel for PHP, Rust and Go all read it. PostgreSQL lets each
site only into its own database there, as before. Sokmo tries it during the setup, and keeps the network address when it does
not work. Sites that you have, databases on another server and MySQL stay as they are.

Sokmo understands such an address everywhere: the login for your computer, **Change password** and the check that a backup
is of the database that the app uses. When the address names another host or database in its options, the login for your
computer now shows that one. Before, it offered the SSH tunnel to the site's own database. **Change password** also signs in
with the new password at the network address, because PostgreSQL does not look at it over the socket. It says no, with
the reason, when `DATABASE_URL` has the password with `%` signs or names a user or a password after the question mark: Sokmo
could not replace it there. The login for your computer uses such a user and password, as the app does.

The first backup no longer waits for the night. When you turn backups on, for one site or for all, the first copy starts at
once, and Sokmo restores it right after that to see that it works. The page shows each step while it happens, and you can
close it. It then says whether the database is safe, what is not in the copy, and what to do when something is missing.
Copies and tests run one at a time on each server, so your sites stay fast.

The lists of sites find the last health check of each site directly. For a short time after the first checks of a panel
they could end with an error after 30 seconds, because PostgreSQL had not counted the checks yet.

The menu with the three dots stands only on the first page of a server. It was the same on every page, so **Copy SSH command**
or **Re-trust host key** also stood over a list of databases. **Add MySQL** is a button on the Databases page now, and
**Re-trust host key** is on the Access page, as before.

The page of a deploy reads only the last deploys of its site for the usual time of each step. On a panel with few sites
PostgreSQL could read every deploy of the others too, when this site had none for a while. The same goes for every page
while a site is not being checked.

Sokmo now says what happens to open requests when PHP reloads: they may finish for up to 10 seconds, and longer ones are
cut off. Before, it said that no request is lost. The setting **Time for one request** says it too when it is above 10
seconds. Long work, such as an export, belongs in the queue.

**Restart** on the Updates tab no longer reloads PHP sites while the server installs packages, because PHP could start
without one of its extensions. It says so, and you try again a few minutes later. A PHP site that reloads at such a
moment for another reason, such as a deploy, reloads once more when the packages are done. This needs sokmo-agent 0.16.0.

When Sokmo cannot read its record of one PHP site, the PHP numbers of the other sites on that server go on. Before, they
stopped, and the server slowly lost memory. When the record is good again, the failures of that site count from then on.
This needs sokmo-agent 0.16.0.

A worker that needs minutes to finish its job no longer holds up the other sites on its server when a deploy or a person
restarts it. Only its own site waits. A change of the site's domain still holds up the others. This needs sokmo-agent
0.16.0.

A new site refuses a health path with `..` in it, such as `/api/../up`, and says so at the field. Before, the site was saved
and its setup failed. One site with a wrong value no longer keeps Sokmo from noticing that the scheduler of another site on
the server stopped.

Restart on a site without a release says that there is nothing to restart yet, also after a first deploy that was cut off
before it made one. A server that Sokmo still reaches as root and that has sites switches only to sokmo-agent 0.17.0 or
later. With an older one its sites stay as they are.

A server with hundreds of sites keeps getting new readings, and the warning about a full disk comes. Sokmo saves the
reading before it asks for the sites. It asks for the services of all sites with a few commands instead of one for each
site, and the lists of kept releases take turns: the next run goes on where the last one ended.

When the server cannot start the trial of a PHP change, Sokmo says so. Before, it named an extension that works.

The sentence at the top of the Overview and of Backups is as small as the rest of the page. It was as large as the
page's own title. A server that is not connected yet has no copy button without an address any more.

A site with its database on another server uses the private network only after a test shows that the two servers share one.
Without that the connection goes over the internet, encrypted. The setup can take a minute longer for the test. Laravel for
Go needs the private network for MySQL, and now says whether the network or port 3306 is missing. The form for a new site
says so before the setup.

When you switch teams on another device, a page that still shows the old team changes nothing any more. The panel opens in
the team of now and says so: "Nothing was changed: you work in Client now. Switch back to Studio to do this." Joining a team
through an invitation tells the other tabs of the browser too. A page that was open before this update asks to load again
when you save there. **Cancel** keeps what you typed, so you can copy it.

Storage that holds your backups cannot be given to a site any more, and backups do not begin in storage that a site uses.
The same key counts, and so does the same bucket with another key. "Use storage" offers only the other buckets, and a
change of the `.env` follows the same rule. Where a site shares storage with your backups already, the backups go on, and
the **Storage** page names the site and says what to do. A change of the `.env` that was not in use yet at the time of this
update has to be finished before backups get new storage.

The registration of a GitHub App belongs to the team that started it, also when you switch teams before GitHub sends you
back.

Sokmo suggests **Nginx** for a new server, in every form, over MCP and in the panel's installer. In our measurements it
answers more requests on one core and needs less memory than Caddy. Caddy stays a choice: it has HTTP/3 and certificates
built in. Servers and panels that run keep the web server they have.

Deleting an SSH key no longer waits for the servers. Sokmo saves at once that its sites lose it, says that it is taking it
off them, and tells each server right after that. While a server does not answer, Sokmo keeps trying. The same holds for one
key on one site.

With this update, each server gets the current SSH keys of its sites once more. The usual check of the server does it, one
site after another. Until a site had its turn, the **Team** page names it. Where a site loses a key by this, its open SSH
sessions end. On all other sites they stay.

When a site is removed and its database is on another server, Sokmo closes its login there until that server says that it
is closed, also when the server does not answer for days. The **Databases** page of that server names each login that may
still be open, and the dialog names it before you remove anything. The data stays.

The sizes of databases come again on a server with hundreds of sites. The question for all of them had become too long for
one command. One slow database no longer keeps the sizes of the ones after it away.

Sokmo remembers that the login of an old database on another server is still open until it is closed. Before, it forgot
this when a third address was tried and failed, or when the app server was away during a retry. The next change of the
`.env` closes the login now, with one restart of the app.

An address of PostgreSQL that has its host after the `?`, such as `postgres:///shop?host=10.0.0.8`, no longer closes the
login that the app uses. For a Rust site, a MySQL address with `unix_socket`, which its driver ignores, no longer hides
that the backups are of another database.

A new setup of a site with its database on another server over the internet keeps the options in the address, such as
`dbname`. For PHP it also works when the address stands only in `DB_URL` or in the other `DB_` keys, and it leaves a
`DATABASE_URL` of another database alone.

A setup that was cut off while it made a database on another server works on the next try. Before, it tried other names,
and none could work.

The Environment tab says that a PHP app keeps the access to its old database while `DB_URL` or another `DB_` key still
leads there.

Each change of the agent now makes a real MySQL backup and reads it back, with MySQL 8.4 and with 9.7. Before, no
automatic check did that, and a mistake would have shown only on a server.

A backup that you delete no longer comes back as a good one when storage did it but its answer was lost. Sokmo now asks
storage whether the file is gone. Until storage says so, the backup stays on **Deleting**, and Sokmo tries again within
the hour.

The database page of a server now lists every database that stayed without its site: also the second one that a restore
kept, and one of a site whose setup failed. A database that was deleted before the removal of its site failed is no longer
listed as kept.

Removing a server that does not answer now shows every database login that closes, each with its server. Before, the dialog
named three and counted the others.

A deploy now ends before its first step when Sokmo cannot stop a running backup of the site, and says so. Before, it went
on, and its migration could wait for the backup and hold up every page. Sokmo tries twice. A rollback always goes on.

A restore that takes long is no longer given up after a day without an answer. The server may have finished it, and the
copy then took disk space without any page showing it. Sokmo now asks until the server answers. **Stop** also reaches a
restore that was sent to the server a moment before.

No deploy starts while the site changes to restored data or back. Before, it waited two minutes and could then run its
migrations in the database that the site was about to leave. A push waits until the switch is done, for about 4 hours.
After that Sokmo says that it was not deployed.

Going back to the old data shows the deploys since the switch, and says that the site needs a deploy after it. Only the
restored database had their migrations. The **Backups** tab keeps saying it until the site was deployed again.

Going back to the old data shows the right time that will be missing. After a lost connection, Sokmo counted from the
moment when it heard of the switch, and said 5 minutes when it was 5 hours. Now it counts from the switch.

**Delete site** can go on when a database server stops answering after **Also delete the database** was ticked. The dialog
kept that choice without a way to take it back. Now the database stays, and the dialog says so.

**Caddy, Nginx and the database start again by themselves after a crash**, first after 2 seconds and then after longer
pauses. A web server goes on once a minute until it runs. A database stops after about five tries, because each start can
repair data. What a person stopped or turned off stays off. Servers that you have get this with agent 0.15.0, and nothing
restarts for it.

The open Backups page reads only the sites with news while a backup runs. Before, it read two weeks of backups of all sites
every 10 seconds. When a day begins or somebody deletes a backup, the page gets everything again.

Open lists of sites and the page of a running deploy no longer read the whole history of deploys every few seconds. The
usual time of a step now comes from the last 30 deploys of the site.

The PHP page counts requests that ran out of memory or time only since the values changed last. Before, one new failure
brought all the old ones back, as if the change had not helped. When the server's log could not be read, the page says so,
and not that all is well. The number needs sokmo-agent 0.15.0. With an older one the page leaves it out after a change.

The summary above the logs puts a deploy at the moment when visitors got it, not when somebody asked for it. Two workers
that fail in the same moment now count as two errors.

The page of a site that is down also finds a PHP parse error in the app's log. When there is none, it says "No error found",
and how far back it looked. To find the parse error it needs sokmo-agent 0.15.0.

A site whose health checks stopped is no longer shown as healthy. After five minutes without a check it says "Not checked",
with the time of the last one, also in the MCP answers. When no site is checked any more, every page says so, with the
command that shows why. An alert about an outage no longer counts the time in which nobody looked,
and neither does the message that a server or a database is back.

A deploy whose health check fails goes back when the site has its database on another server, in a file, or has none.
Before, Sokmo found no PostgreSQL on the app server, called that the cause and left the broken release live. An error of
another service, such as a search server, no longer counts as PostgreSQL either. This works with every agent.

A change of domains, workers or the port is no longer lost when a setup of the site has just ended. It is sent again within
two minutes, and the Settings page says that it is on its way.

The Backups page no longer says that the app key is saved while the server may still have the old one, also when the last
setup of the site failed.

A release that fails its health check no longer costs you a good one. Sokmo removes old releases after the check, and one
that never worked does not count as a good one, also when it was live for a while.

Two saves of a `.env` at the same time can no longer mix. The second one waits on the server until the first has ended.

An older build that somebody started again on GitHub does not replace a newer one that went live while it waited. A build
that Sokmo skipped is no longer the one that **Deploy** offers.

A server that stops answering no longer uses up the hourly upkeep: Sokmo asks for its app keys again the next time.

The Backups page of a site notices when somebody else took its database away.

Sites that do not answer no longer delay the health checks of the others. Each answer is saved at once, 100 sites are
asked at a time, and a round of 400 silent sites takes 40 seconds. Before, it never ended, and the panel kept showing the
old state.

After a deploy that was cut off, Sokmo also asks which release the app really runs. When it is not the live one, Sokmo
restarts the app once. If that does not help, the site page names both releases and has a button to restart. It asks too
when the connection broke during the restart, and no deploy can start while it restarts the app.

A deploy only succeeds when the new app itself answers on its own server. Before, an old server that the domain still led to
could make a broken deploy green. The log says who answered, and when the domain leads to another address. A rollback checks
the same. This needs sokmo-agent 0.15.0. Older ones keep the check of before.

A Laravel PHP site that deploys its live build again migrates with its new settings. Before, the migrations still used the
settings from before the change, for example the old database. Such a deploy needs sokmo-agent 0.15.0, and says so.

**You choose the names of a site's Linux user and of its database user before the site is created.** Both fields are
filled in already, with the name of the site. A name that is taken on the server gets a number. The database has the
same name as its user.

A new site can also run as a **Linux user that is there already**. **Use an existing user** lists the users that Sokmo made
for the sites of that server, each once, with its sites. It says what sharing means. Users that cannot be used are not in
the list.

The list of branches has a search as soon as there are two of them, when you create a site and in its settings.

**Restart** on a server's page leaves a MariaDB alone that was there before Sokmo. Before, it restarted with the other
services, and its apps lost their connections. The page still names it when it uses files from before an update, and you
restart it yourself. It also no longer makes Sokmo offer a restart of its own MySQL. This needs sokmo-agent 0.15.0.

An update of the agent that did not reach all sites no longer looks finished. When the disk was full or the power went in
the middle, the sites that were left kept their old files, and the page said that all is well. Sokmo now sees that and tries
again after an hour. The same goes for an installation that Ubuntu did not finish. This needs sokmo-agent 0.15.0.

A new password for a database on another server can no longer lock a site out of it. When that server refuses the change,
the site keeps the access and the password that it had. A site that is locked out already gets in again with the next try.
The same goes for MySQL. This needs sokmo-agent 0.15.0.

A site that uses a database server over the internet keeps its way there when PostgreSQL restarts. When the removal of the
last such site was cut off, or somebody took the address out of the files, the next one worked only until that restart. The
sites in the private network keep their way too. A setup that was cut off no longer asks for a restart that Sokmo then
refuses. This needs sokmo-agent 0.15.0.

Sokmo finds out sooner, and more exactly, what a server did while it was away. Work on another site no longer puts off the
look at a change of PHP that lost its connection, and such a change gets the time when the server did it. Another try of
an extension that worked is no longer called failed, and Sokmo asks until the server says how it ended. The site shows what
it has at once. A setting that this Sokmo cannot read yet counts only for its own site, and a site that the server does not
have keeps what you chose.

A database that stops soon after something else is no longer kept quiet. When an update stopped one service and the
database stopped some minutes later, the message about the first one hid the second. Each program is now told once.

The setup of a server no longer turns off SSH passwords for a key that nobody used. A key on the server shows only its public
half, and somebody with a password could lock themselves out. Sokmo now asks the server's own log who signed in during the
last 7 days. If an owner did with a key that is on root, the setup starts by itself as before. If not, the page asks to sign
in once and goes on by itself after that. **I have console access** stays as the other way.

The alert that an environment update or the removal of a site failed can no longer get lost. What happened is saved
first, so nobody waits for the site, and the alert follows within a minute, also when somebody has tried again by then.
Trouble with one alert does not hold up the others.

An extension of PHP that the live release needs cannot be removed any more, also when a newer release that failed does
not need it. The server asks Composer before it changes anything, and the page names the extension. When Composer gives no
answer, nothing is changed. This needs sokmo-agent 0.15.0.

Two people who remove the same database login at the same time can no longer remove a new one with its name. Only one
change of a site's logins runs at a time, and the second person is told to wait. One that took more than 15 minutes to begin
changes nothing.

A weekly restore test starts within its hours of the night, or the next night. When the queue stood still, it could
start almost eight hours late, in the middle of the day.

Nothing of a schedule starts after somebody turned it off. A backup or a restore test that was about to start in that
moment ends as stopped, and turning the schedule on again does not bring it back.

A backup is now as old as its data: Sokmo counts from when it began, not from when storage had it. A backup that is late
does not make the next run disappear. The run waits for it, and a new backup starts when the late one is too old to count
for it. When several runs waited, the newest of them decides. The server gets a rest only after as much work as there is time
between two runs, and a first try that failed at once is no work.

Trouble with one bucket no longer stops the other backups of a server. Once the server has sent its part, it is free for the
next one. A bucket that refuses the key ends the backup after about 5 minutes instead of a day, and **Stop** ends one that
only waits for storage. If the backup was done first, the page says that. The test of a storage connection now also tries an
upload in parts and looks for unfinished ones, and names the right that is missing.

The alert that Sokmo cannot put an old database password back can no longer get lost. If it cannot be saved, Sokmo tries
again within a minute. It does not touch the app again for that, and a deploy can start meanwhile.

Every deploy that ends gets its line in the Diary, also when the panel restarts in that moment, and its message unless a day
has passed. The minute's check catches up on what is missing, once. When a newer deploy has run since, the message says so.
Trouble with the message about one deploy no longer keeps the check from the other sites.

A message to a channel that was lost on its way is marked as failed after 30 days. Before, it stayed in the list as waiting
for good.

A failed installation of MySQL that is tried again never deletes a file of somebody else. When `/var/lib/mysql` has a file
that MySQL did not make, Sokmo stops, deletes nothing and names the file. The same goes for the folders in it, such as
`mysql`. Before, each name with a dot counted as MySQL's own, so a dump `shop.sql` that was put there between two tries was
gone. This needs sokmo-agent 0.15.0.

The sizes of databases stay when one program of the server is down. With MySQL down, the page still shows what PostgreSQL
says, and counts "2 GB in 3 of 4". Each program has its own time limit. Before, one that did not answer hid the sizes of
all.

The Database and Queue pages no longer hang while a migration holds a table. After 3 seconds they say "A table is in use,
for example by a migration. Try again in a minute." When the database on another server says nothing at all, they stop
waiting after 20 seconds instead of 60. On a database server, a deploy or a removal no longer waits for such a question.
That needs sokmo-agent 0.15.0 there.

The page of a database server says when its sites cannot reach it: "MySQL does not listen on 10.0.0.5." That happens when
the server starts before its private network is there. A restart of the program helps, and the page now offers it. Before,
the page said that all was well and refused the restart. When two programs restart at the same time, each takes away only
its own warning. This needs sokmo-agent 0.15.0.

When `www.shop.com` and `shop.com` change places, regular visitors no longer go round in circles. Sokmo suggests that the
old domain shows the site too, and says why, also when the redirect was turned off long ago. The redirect of `www` now
tells browsers to ask again each time, as the other redirects do. A server gets this with sokmo-agent 0.15.0. See
[The domains of a site](docs/domains.md).

A site no longer stays away after a setup that was cut off. When the agent was ended right after it wrote the web server's
file, **Retry** ended well and the web server had still never loaded the site, or still had its old domain. The next run now
sees that and loads the file. The same goes for the PHP settings of a site. This needs sokmo-agent 0.15.0.

The timers of the agent come on again by themselves. When an installation was cut off right after a timer's file was
written, that timer stayed off for good, and the list of waiting updates grew old without a word. The agent now asks at
each installation whether its timers are on. This needs sokmo-agent 0.15.0.

A power cut during the first connection from another server can no longer keep PostgreSQL down, or without TLS. Its
certificate and its key are now set together, in one file. When a file of your own decides about the certificate, Sokmo
names that file and changes nothing. Before **Restart PostgreSQL** does its work, Sokmo checks that the two belong together,
and says so when they do not. When the key has a password, Sokmo cannot check it and does not restart, and it shows the
command to do it yourself. This needs sokmo-agent 0.15.0.

A site can go back to its old domain after a change that was cut off. When the last write fails, the old files go back by
themselves. If the disk has no room for them either, the next change works once there is room. Before, every later change
of that site ended with "Unmanaged or modified file". This needs sokmo-agent 0.15.0.

"Nothing was changed" after a switch to a restored database is now always true. When PostgreSQL stops answering in the
middle of a switch, or still writes it to a slow disk, Sokmo waits and then says what happened. The same goes for the way
back to the old data. Meanwhile the page says that PostgreSQL has not answered yet, and no longer that the server is away.
A time limit that you saved for the database no longer ends a switch. This needs sokmo-agent 0.15.0.

Removing a server or a site closes a database login only when the dialog showed that login. A dialog that stayed open for a
while could close another one, that of a new site with the same domain. Now nothing happens then, and the dialog shows what
would go. A page that was open during the update of Sokmo asks you to reload it, also for a site whose server does not
answer.

Removing a server that does not answer now says which sites stop. When a site keeps its database on another server, Sokmo
closes its login there, and a site that still runs stops working. The dialog names these sites and their database servers.
If some sites still answer, it says first that probably only SSH is blocked. **Delete site** says the same. When more logins
would be closed than the dialog named, nothing happens and the dialog shows them.

**Delete site** no longer deletes files that the dialog said would stay. When a server did not answer and came back before
you confirmed, the site went with its uploads. Now nothing happens, and the dialog shows what would go. The same holds
when a server stops answering in the meantime. A page that was open during the update of Sokmo asks you to reload it.

A restore no longer starts from a backup that is being deleted. Sokmo marks the backup first and deletes its file then, so
a restore either comes first and keeps the file, or is told to take another one. When the storage does not delete the
file, the backup is a good one again. The hourly clean-up looks for restores after it has locked a backup, not before.

The security page now says when the backups of a site do not restore. A failed restore test is there at once, with its
reason, until a test works. Before, every failed test started the 3 weeks again, and the check stayed fine. A site that
never had a test is found 3 weeks after its schedule was turned on, there and on its **Backups** tab.

Old backups stay while the restore tests of a site fail. They may be the only ones that still work. The **Backups** tab
says so.

The page no longer says that a switch to restored data did not start when the server is doing it. That could happen when
the database of the panel was away for a moment. **Go back to the old data** was gone then too. A backup that runs is no
longer thrown away for the same reason.

A switch to restored data happens within minutes, or not at all. When the queue of Sokmo stood still, a switch could start
hours after somebody confirmed it, and take the new orders of a shop away. Now it is called off after 5 minutes, nothing
is changed, and the page says why. The same goes for going back.

Deleting a site shows the second database that a restore left on the server, with its name, date and size. It goes only
when you saw it. Before, **Also delete the database** took it along without a word. The Diary names both. A site
that still restores a backup waits until that has ended, so no copy is deleted or left behind unseen.

Removing a database after a restore removes the one that you saw. When somebody switched the site in the meantime, an old
page could remove the other one, with the newest data in it. Now Sokmo refuses and asks you to look again.

Servers that do not answer no longer hold up the deploys of others for long. When a server stays silent twice in a row
during a change of PHP, the removal of a PHP version or the installation of a database program, the worker goes on with
other work, and the minute's check asks again.

A server can have hundreds of PHP sites. From about 100 on, the answer of the agent was too long for the panel: new PHP
sites could not be set up, and the numbers of PHP stopped. The server needs sokmo-agent 0.15.0 for it. When an answer is
still too long, the panel says so.

A full disk or a power cut during a panel update can no longer take the panel off its domain. The installer writes the web
server's file for the panel beside the old one, and keeps the old one until the web server took the new one. What a
stopped run left is put back by the next run, or when the server starts. When the web server refused the new file at that
start, it is started again with the old one. This already holds for the first update that brings this repair. A copy
that you keep beside the panel's file, such as `sokmo-panel.caddy.old`, is left alone.

After a long outage the panel finds out which PHP version and values a site has. When a server finished a change that the
panel had given up, the regular look corrects the site and writes it into the Diary. This needs sokmo-agent 0.15.0. The
panel gives up after two hours without an answer, no longer two hours after the start, and a change that the site has
already counts as done.

A server can no longer be removed between two steps of its setup, or while an old server moves to the agent. Before, the
setup went on alone on a server that Sokmo did not know any more.

The setup asks once about the programs that run on a server. When another one starts after your answer, the page shows all
of them again and marks the one that is **New**. Before, the setup could ask in turns, about the old ones and the new one,
without an end.

Sokmo now keeps a copy of the app key that the first deploy of a site makes on its server. A restored database needs that
key to read its encrypted data. Before, a site that was deployed once and then left alone had its key only on the server.
The Backups page of a site says where the key is, and has a button to save it.

Failed builds no longer fill the disk or push out good releases. A release that never went live does not count as one of the
five that Sokmo keeps, and at most two of them stay on the server.

A site no longer ends its setup without the address of its database. When the panel fails between the two, the next setup
gives the database a new password and saves the address.

A connection that breaks while Sokmo saves a `.env` can no longer leave an empty or half file on the server. The server
counts what arrived, keeps the old file when a part is missing, and the page says so.

Nobody can roll back to a release that never worked, also not an AI agent. The answer says at which step its deploy failed.

A change of domains or settings no longer gets lost when a deploy starts at the same moment. It waits and reaches the server
right after the deploy, and the Settings page says so.

An older build can no longer go live after a newer one when both waited for the same deploy.

The **Backups** tab of a site says that it reads the backups until they are there, and asks for them once. Before, it said
"No database" for a moment, also for a site with one, and loaded everything twice.

An alert that waits for its next try is never deleted. Before, more than 100 newer messages on the same channel could push
it out before anybody got it. A channel that always fails keeps its last 100 messages too.

A new site gets the first free port from 8001 on. Before, with one site on port 65535 or 33059, its server refused every new
site that named no port of its own.

An open site page shows a deploy that started and ended while you looked away. The overview and the **Deployments** tab now
ask for deploys once a minute. A hidden tab does not ask, and catches up when you come back to it.

The port, the workers and the queues of a site can no longer be saved while a deploy, a setup or an environment update of
the site runs. The page says what to wait for and keeps what you typed. Before, they were saved and never reached the
server.

Saving one setting of a site sends only that setting. Before, it also put back the old values of the others, so a new name
could stop the workers that somebody else had just added.

In **Paste a .env**, the box of a group no longer ticks the keys that Sokmo held back, such as `APP_KEY` and `APP_DEBUG`.
Each of them has only its own box. The dialog now also says what happens when you replace the address of a database on
another server.

A site that is down gets its alert also while its database comes and goes. Before, each short stumble of the database set
the count of failed checks back to zero, so the alert could stay away for ever.

A site can be created again when its old database was kept. The panel remembers a database that stays without its site, and
the new site gets another name, such as `shop_2`. Before, the setup failed each time. For a database that was kept earlier,
the setup takes the next free name by itself, and the site keeps its files and its SSH access. **Databases** on the page of a
server lists those that are kept.

Sokmo says when an app uses another database than the one in the backups. The Backups pages and the security check name the
site, and it does not count as safe. This looks at `DATABASE_URL`, and for Laravel PHP at `DB_URL` and the other `DB_` keys.
Options in an address count too, such as `?dbname=orders`.
Before, a site stayed green while nobody backed up its data.

A new `DATABASE_URL` for a database on another server closes the old login last. The app starts with the new address first
and has to answer. If it does not, the old address comes back and the app goes on. Before, the old login was closed first,
so a wrong address left the app without a database. When this change is cut off, Sokmo never puts the old address back by
itself, because the app may have saved data in its new database already. The old login stays open while Laravel PHP still
uses it, through `DB_URL` or the other `DB_` keys. Sokmo looks at all keys of an update together, and once more right before
it closes the login. While it does not know which release is live, it takes no new address. When the old login could not be
closed, saving the same address again closes it.

A deploy never replaces a `.env` that it cannot read. It stops and says so. Before, it wrote a new one with only an
`APP_KEY`.

A command of Sokmo no longer gets lost while somebody guesses SSH passwords on the server. The SSH server then hangs up on
new connections at random. Sokmo tries again, up to three times, when the server hung up before the sign-in. A command that
may have started never runs twice.

A new site stands on the database server that belongs to its app server: the one it is connected to, or else the one that its
newest site uses. The list says which one that is. Before, the form took the first one by name.

A second server that you add no longer takes the place of the first one that still waits for its command. Both commands
work. Before, the first one stopped working without a word.

**Connect them** and **Test again** are there in a project with many servers too, and the page says so when both servers of a
pair wait for an answer. A new pair stands once on that page, in its own cards.

**Connect two servers that you have.** **App and database on two servers** now works for servers that you own already, from
any provider. You get one command for each. Run them in any order: each server has its own command, checks and setup on
one page, and a new command for one leaves the other alone. One of the two, or both, can be in Sokmo already. What runs on
it stays.

When both are ready, Sokmo looks for a private network between them. It counts only when the app server brings back a word
that the database server alone knows. Without one, the connection goes over the internet, encrypted. Put both into one
private network later and press **Test again**, as long as no site uses the connection.

A database server with an old MySQL gets PostgreSQL beside it. The port of the old MySQL stays open for your app server,
unless you untick it, and the new firewall closes it for everybody else.

Two servers of one project that are not connected have a button for it: **Connect them**.

**A server that is in use is safe to connect.** The install command first says the name and the kind of the server in
Sokmo. Then it looks for web servers, databases and other programs that answer on the network. When Sokmo did not install
one of them, the setup waits until you answer. The page says what happens to each program: which one keeps running, which
port the new firewall closes, and which sites would stop. **Use another server** leaves the machine as it is and takes
Sokmo's key off it again.

Sokmo never touches, takes over or upgrades a database that it did not install. A setup beside an old MySQL leaves its
packages at their version. When PostgreSQL is on a server already, Sokmo says so before it changes anything.

**A new server is ready without a restart to do.** Setup installs the updates of Ubuntu, and some of them ask for a restart.
A server that nobody has used yet now restarts once by itself, inside step 2 and before anything of Sokmo is on it. The page
shows it, and setup goes on when the server is back. When it does not come back within 10 minutes, the page says what to do,
and **Retry** goes on without a second restart. A server that was in use is never restarted by setup.

The words about updates say what they mean. "On old files" is now **programs need a restart**, and the server's overview and
its page **Updates** say why a restart helps and what to press.

One machine can be in Sokmo only once. A second command on the same machine is refused, and says which name it has there.

Every server has a page **Security**, and **Servers → Security** shows all of them together. Once an hour Sokmo looks at 14 things:
who can sign in and how, which ports are open, whether fixes arrive, whether each site keeps its files to itself, and whether
backups are there and tested. One sentence says whether something needs you. Each finding says what was seen, since when, why
it matters and who recommends it, and shows the page or the command that changes it. Sokmo changes nothing by itself. A risk that
is there on purpose can be accepted with a reason and an end of at most a year. Members who may not manage servers see only that
there is something. AI agents have `server_security`. The server needs agent 0.15.0 for this. See
[The security checks of a server](docs/security-checks.md).

A site can no longer get the address of the panel itself. The form says that it is already taken.

Sokmo sets up as many as four servers at the same time. Before, the second server waited until the first was ready, and its page
said "running" all that time. When a setup does wait for its turn, the page says so. An installed panel gets this with the
next update.

When a setup step fails, the page shows the line that says what to do. Before, it could show a warning from just before it.

The **PHP** page of a site on an app server says "System" for the memory that stays free, not "System and database". **Add a
server** and the search say that a server can have MySQL too.

The icon of the scheduler is a calendar with a clock now, so it is no longer taken for a plain date.

**Deploy again** on the page of a site opens the review again. It always answered that the build was not found, because it
asked for a shortened commit instead of the release.

A site with its database in **MySQL** has the same backups as one with PostgreSQL: by hand and by schedule, encrypted for your
key, in the same buckets, and with the weekly restore test. The plan for new sites counts for it too. A backup says which MySQL
it is from, and names tables that are not in InnoDB, which MySQL cannot hold still while an app writes. A test leaves out
scheduled events of MySQL. The panel cannot restore such a backup yet: you can download it, and **By hand** shows the commands.
It needs sokmo-agent 0.15.0. See [backups](docs/backups.md#mysql).

Sokmo notices within minutes when **MySQL or PostgreSQL stops** on a server. Before, a site whose `/up` page needs no data
stayed "Up" while its other pages failed, and the panel said that everything works. Now the server says "MySQL does not run",
names the sites that need it, and has **Start MySQL**. When it does not start, you see the last lines of its log. The project
shows the broken line, and a site says that it is up but its database does not answer. You get one message for the server and one
when it is back, not one for each site. Nothing is reported while Sokmo or Ubuntu updates the database, or just after a restart of
the server. AI agents read it from `site_status` and `list_servers`. It needs sokmo-agent 0.15.0.

**Create a site** lets you choose the database: **MySQL**, **PostgreSQL** or **SQLite**. The one that your app uses is
suggested, from `DB_CONNECTION` in its `.env.example`. Each card says what the program needs in memory on that server, or that it
runs there already. When the server has no MySQL yet, you pick 9.7 or 8.4, and Sokmo installs it first. The setup of the site
waits for it, and the page of the site shows both. When the installation fails, the site says why, and **Retry setup** does both
again. The database can also be on a database server of the same project: the page shows what each of them runs. When MySQL cannot
work on a server, its card says why. SQLite is one file in the `shared` folder of the site, so a deploy never replaces it.
Sokmo does not back up SQLite yet, and it cannot make logins for people in MySQL; the pages say so. AI agents choose
with `database_kind` and `database_version` in `create_site`, and read `setup` from `site_status`.

When the first deploy of a site fails, **Deploy now** offers the same build again and says at which step it failed. Before, it
only said that there was no untried build, also after you had added what was missing. The page of the site has **Deploy again**.

**Visitors without a site** is a new card in the settings of a server. You choose what people see who open its IP address, and
what they see at a domain that points to the server but has no site: a short page with your own title, text and logo, one of
your sites, another address, or no answer. Before, they got an error page of their browser. New servers show the short page; a server that
you have already keeps its answer until you choose. The site you choose carries the mark **Default site**, and before you delete
it, Sokmo asks what visitors see instead. AI clients can read and change this too. It needs sokmo-agent 0.15.0.

The page of a new server stays on the screen when the setup finishes. Before, it went blank at that moment until you loaded
it again. A server without databases no longer says "Loading sizes…" for ever.

**Connect your server** is easier to read. A picture shows your server, Sokmo and the line between them: dashed while Sokmo waits,
solid once the server answers. Below it stands one command, with `curl` or `wget` to choose, and how long it still works. The
steps are a list at the side: the checks with what your server has, then the programs that Sokmo installs, with their logos. The
same picture and list stay while Sokmo sets up the server, so nothing jumps. Every command that Sokmo gives you to copy has
colours now, for the program, its options, addresses and `sudo`; what you copy is the same as before. The title of a page no
longer gets a frame when the page opens.

The page of a **project** shows its servers as one picture: app servers on the left, their database server on the right, and
the line between them. The line says how they are connected, **Private network** or **Encrypted**, and whether it works. Each
site stands beside its database, with the size of that database, and every server shows its memory and storage in GB. When a
database server does not answer, the first sentence names it and says how many sites use it. One server that does everything
looks as simple as before, and a project with many servers shows them as a list. The page never waits for a server: it shows
the last known values. The size of each database is read once an hour.

**App and database on two servers** is a new choice on **Add a server**. Sokmo makes both droplets in your DigitalOcean account in
one step: you pick the region once, a name and a size for each, the web server, and MySQL or PostgreSQL. You see the price of each
and of both before anything is made. The page of the project shows the steps of both side by side. When one of them fails, the
other goes on and stays, and the page says why, with **Try again** for that one.

Both ask for the same private network, and Sokmo looks afterwards whether both are in it. When they are not, sites use an encrypted
connection. The line between the two becomes solid only when the app server has reached the database server. That test needs an
agent that can open the firewall for it, which is not released yet; until then the page says "Not tested yet", and a site can still
be created.

Releases download in up to 32 parts at once, one for each 256 KB, and also when they are small. On a server in Singapore the
download of a PHP app of 5 MB took 20 to 39 seconds, most of the time of a deploy, and took 4 in the same test now.

The page **Logs** of a site or a server shows when the lines came, with errors, warnings and the rest in their own colours, and
marks when a deploy went live. Press a bar or drag over some to see only that part; the arrow keys and Enter do the same. Below it,
**The same message, counted once** lists each kind of error and warning as one row: how often it came, when it was first and
last there, and which parts differ. A press on a row shows its lines, with the stack traces. When one error is new and came
often, the page says since when. All of it counts the lines that are on the page, and says how many. A short log
shows only its lines. When a log cannot be read, the page says why and offers one step.

The logs read the level that an app gives its own line. A `CRITICAL` or `EMERGENCY` line of Laravel for PHP is an error now;
before, it looked like any other line. An `INFO` line that only mentions an error is not one, and neither is a request to a page
with "error" in its address, unless the answer is 500 or more.

After a server installed updates by itself, or was started again, its agent asks every site whether it still answers. When
sites stop at that moment, the team gets one message instead of one for each site: "3 sites stopped answering at 06:12, right
after Nginx was updated from 1.30.1 to 1.30.2." When every site answers, there is no message. A new event, **Service did not
come back**, tells about a service that no longer runs while the sites still answer. The page **Updates** of a server lists what
was installed, from which version to which, and how the sites took it. The Diary, the list **What changed before it** of a site
that is down and `server_metrics` for AI agents have the same facts. The server needs agent 0.15.0 for this.

A server can have **MySQL** beside its PostgreSQL. Owners and admins add it on the **Databases** page of the server: you pick
MySQL 9.7 or 8.4, see how long each version gets fixes, and see the memory of the server with it before you start. The page
follows the installation, also after you closed it, and says why when it fails. After that it shows both programs with their
version, memory, connections and the month of their last fixes. Sokmo says at once when MySQL does not fit: too little memory, a
server with an Arm processor, or an agent that is too old. Its log is on the page **Logs** of the server, and **Updates** names
its updates and has a button for a restart that it waits for. It needs sokmo-agent 0.15.0. AI agents
read the programs of a server from `list_servers` and the kind of a site's database from `list_sites` and `site_status`.

A site can have its database in MySQL, on its own server or on a database server. Every site has a database and a login of its
own there, and no other site can read it. A new password, the size and the largest tables, the queue, **Where it stops** and the
removal of the site work as with PostgreSQL. On a database server Sokmo uses the private network when there is one. Otherwise the
connection is encrypted and the app checks the server's certificate. When MySQL must restart for it and other apps have data
there, Sokmo waits until a person restarts it. Restores and logins for people are not there yet for such a site, and
Sokmo says so. It needs sokmo-agent 0.15.0.

The page of a site that is down shows **Where it stops**: visitors, the web server, the app and its database in a row, with a
cross on the part or on the line between two parts that does not work. The frame of the server is around what lives on it. For
this the panel asks the server when somebody opens the page: whether the web server and the app run, what the app answers there,
and whether the app's own login gets into the database. What Sokmo could not find out is grey and says "Not known". **What the
app says** shows the newest error of the app's log, how often it came and since when, with secrets taken out. The sentence at the
top names the reason when a fact shows it, such as "The database refuses the login of the app", and AI agents get it from
`site_status`. The server needs agent 0.15.0 for this. With an older one the page shows what the last health check says.

The page of a deploy that went live says what was in it: the commits since the release before, the migrations that ran, the
names of the environment keys that changed with who and when, changes of PHP, and how many files. Sokmo asks GitHub for the
commits once, after the deploy, and keeps them; when GitHub does not answer, the deploy is not touched and the page says that
the list is missing. The page also compares the answer time and the failed checks with before, and shows the steps by how long
they took. **Roll back** says what goes away and what stays. A deploy that runs or failed looks as before.

When a site goes down, its page shows **What changed before it**: deploys, changes of the environment, PHP, domains, the
database and the server in the 2 days before, the nearest first, with how long before it was and who did it. The names of
environment keys are shown, never a value. Above the list are the health checks, with a mark where each change was. The page
says what came before and not that it was the cause, and it also says when Sokmo knows of no change. The alert that a site is
down names a change of the last 30 minutes, and AI agents get the same list from `site_status`.

One click copies the address of a server wherever it is shown: in the menu beside every page of a server, on the cards and in
the table of **Servers**, and while a new droplet starts. The menu of a server also copies the command to sign in over SSH.

The list of sites can be filtered by **PHP extension** and by **PHP values**: the sites that use ImageMagick, or the ones where
somebody changed the memory or the upload size. There each site says in one word what was changed, and the address
of the list can be shared. The filters show only when the PHP sites differ. On the **PHP** page of a site, an extension
says how many other sites on the server use it and links to them.

The question **Confirm it’s you** before a sensitive action says what it is for, such as "Show the database password". It
offers a passkey, a 2FA code and your password beside each other, whichever your account has. The passkey comes first, and the
next time it opens with the way that you used last.

The page **Database** of a site shows how the app gets in: the app, its database and the login between them, which Sokmo made.
Owners and admins can look at the password with **Show password**, or take the whole login with **Copy connection** for a
database app on their computer. Both ask for your password or passkey again when you confirmed it a while ago, and each look
is in the Diary. The page also shows how much of the server's disk the database takes, how many of its 31 connections are busy,
and the largest tables as bars.

The **Database** page of a site has a button **New password** for owners and admins. Sokmo makes a new password for the login
of the app, sets it in PostgreSQL and in the environment, and restarts the app. When the app does not answer with it, the old
password comes back in both places and the page says why. When the database is on the same server as the app, that server
needs sokmo-agent 0.15.0.

When a repository has no build workflow, Sokmo writes one for the app it found: with its PHP version and extensions, its
package manager and Node.js version, the name of its program, and without a frontend when there is none. A button opens the
file in the editor of GitHub, where you commit it or start a pull request. Sokmo itself still only reads your repositories. The
same file is offered when you change a site to a branch without a workflow.

The build workflows for Rust and Go no longer need a `public` folder in the app. The one for PHP no longer asks you to add
the web server as a trusted proxy: a PHP site gets the address of the visitor and HTTPS without it.

On a phone and a tablet the filters of a list open in a sheet from the bottom: the states are equal tiles with their counts,
and the other filters are rows. The button at the end says how many are left. Below the search stands which filters are on, and
one tap takes one off.

A site shows the logo of its language beside its name, in the list of sites, on the page of its project and on its own page.
With more than one framework in the team, the list can be filtered by it.

An AI client can make a site with only a repository and a domain. Sokmo fills in the rest as the page does, and asks when a
person has to choose, for example between two servers. The new tool `inspect_repository` says what the app in a repository is
and what is still missing.

On a window of about 1200 pixels, the columns of the list of sites and of the tokens on **Agents** stand under their own heads
again. Before, the time of the last deploy ran into the name of the server.

A repository that is not a Laravel app gets a clear answer before you choose a server: what it is, for example "This is a
Next.js app", and what Sokmo runs.

When the app is in a folder of the repository, or there are several apps, the page lists them and you choose one. Sokmo cannot
build from a folder yet and says so. Such an app can go live with a build workflow of your own that packs only that folder.

When you choose another branch, Sokmo reads the app again and keeps what you typed. One line names the values that changed
with the branch.

After each deploy Sokmo compares the app with the site. When the app now asks for another PHP version, or began to use a
queue, the page of the site says so in one line. Sokmo changes nothing by itself.

On wide screens, the card at the top of the menu of a site or a server says more at a glance. A site has its favicon or the
mark of its language, and a line down to its server, which opens it. A server has the logo of its provider, and three bars
for how full its processor, memory and disk are. The state sits on the corner of the mark. The list that
opens from it is narrower, and shows each site and server the same way.

A server has a page **Logs**, for owners and admins. It shows the log of its web server, of PostgreSQL, of Ubuntu and of the
Sokmo agent, and of each site on it, live and with search and only the errors, like the log of a site. It opens at the newest
problem that Sokmo knows of: a site that is down, a queue worker that failed, a scheduler that stopped. The logs of the server
itself need sokmo-agent 0.15.0; those of its sites are there with older agents too.

On the page **Database** of a site, owners and admins can give a person or a tool a login of its own: **Read only** or **Read
and write**. The password is shown once and Sokmo does not keep it. A login also reads the tables that later deploys make,
and cannot make, change or drop one. It never gets into the database of another site. You can remove it at any time, and the
app does not notice. A site can have five. This needs sokmo-agent 0.15.0.

On a server with Nginx, each new site gets its certificate within seconds. Before, it could wait a minute for it when the site
was added shortly after another one, and its first deploy failed.

A **Laravel PHP** site has its own page, **PHP**. It shows the version, and six values that you can change: the memory for one
request, the number of processes and whether they always run, the largest upload, the time for one request, and the fields in
one form. Beside them stands the memory of the server, with what this site can take of it. Too much is marked, with a number
that fits. Sokmo tries new values beside the running site first, as it does for a new version: visitors get them only when the
health page answers, and no request is lost. The old values are one press away. This needs sokmo-agent 0.15.0.

Three more things stand on that page. **Block system commands** keeps web pages from starting programs on the server; workers,
the scheduler and the terminal go on as before. **Most memory a request may ask for** stops an app that gives its own pages
more and more memory, with PHP 8.5 or later. And **More PHP settings** is a list with a search for the values that few apps
need, such as the number of files in one upload.

**Background work** on the same page sets the most memory that one job of a worker or one scheduled command may take. It is off
at first, so nothing changes by itself. The commands that the scheduler starts get it too, and web pages keep their own limit.
Only the workers restart for it, after the jobs that they hold. This needs sokmo-agent 0.15.0.

The page also shows what the site really used in the last 7 days: the largest page, the most processes that were busy at once,
the largest upload and the slowest request, each inside the line of its limit. When visitors ran into a limit, it says how
often and when, and suggests values that help and still fit the server. When none did, one sentence at the top says so.

The first page of a PHP site says when requests ran out of memory or time in the last seven days, with a button to the page
where the limit is. It goes away when the limit changes.

The PHP page says when the app gave one of its pages more memory than the limit. From PHP 8.5 it suggests a limit
that leaves room for that page and still fits the server. The question before saving names the largest page of the last days
when the new values are too small for it.

A site can have **PHP extensions** of its own, such as `imagick` for pictures or `soap` for older web services. The page PHP
says in one sentence whether the app has everything it needs, from its `composer.json` and `composer.lock`, and adds what is
missing with one button. When a deploy stopped because the app lacks one, its page names it and has the same button. The list
has a search and says what each extension is for and which package needs it. Sokmo tries an extension beside the running site
first, and the other sites on the server do not get it. One that a package of the app needs cannot be removed. Xdebug and PCOV
turn off by themselves, after 5 minutes to 24 hours. Another PHP version brings the extensions along, and one that lacks them
cannot start. When a deploy brings an app that needs an extension the site lacks, the page of the site says so. This needs
sokmo-agent 0.15.0.

When PHP does not load an extension of a site, **Try again** installs its newest package and tests it beside the running site.
This also works while the site is down because of it, and the site never ends worse than before. When the app needs the
extension, the page of the site says it too, with the same button. Sokmo notices a broken extension within about
15 minutes. Xdebug and PCOV can get more time while they are on, and the Diary says when they turned off by themselves.

On a phone the PHP values are a short list, and each opens a sheet with large buttons and the picture of the memory. The other
pages of a site start higher on the screen, and the deploy buttons no longer stand over the forms.

On a phone Sites, Servers and Projects show twice as many rows on a screen. Search, filters and sorting stand in one or two
lines above the list, and each site or server is a row of two lines.

On a phone the lists of Deploys, the Diary, Backups, Notifications, Storage, Team and AI clients have rows of two lines, and a
press opens the rest with its buttons. The filters stand behind one button, and explanations are one row that opens.

On a phone a site and a server have one bar at the top: the page, the state and the menu. The settings of a site are short rows,
and each opens a sheet: a domain with its DNS records, the branch, the port, the workers. The overview of a site is
shorter, and **Deploy now** on Environment, Logs and Queue is in the ⋯ menu.

The ⋯ menus have an icon for each action, and mark only the one under the pointer. On a phone they open as a sheet. An action
that is off says why in readable words.

The Diary says which PHP version a site had and which one it got, and which PHP settings somebody changed.

A new server can have PostgreSQL 15, 16, 17, 18 or 19. Sokmo suggests 18, and the list shows until when each version gets
fixes. 15 and 16 need sokmo-agent 0.15.0. On the day after its last fixes, a version is no longer offered, also on a panel
that was not updated. What Sokmo suggests, and what is new, has the same badge everywhere.

Versions of PostgreSQL and PHP now stand under each other, each with a bar for how long it still gets fixes. **Add a server**
shows the database that the server gets in one line, and opens the list when you want another version. For PHP, the bar also
shows from when on a version gets security fixes only.

A server can hold many more **Laravel PHP** sites. Up to a number that follows its memory, 8 sites on 4 GB, the PHP
processes of each site always run. With more sites they start with a visitor and end after a quiet minute. **Create a site**
says when a server has no room for one more, and suggests another. PHP also keeps more of the code of large apps ready, and
does not look for changed files at each visit. If you run `config:cache` by hand over SSH, it now counts from the next deploy
or restart. The app that already has a request does not get it again when it breaks off in the middle: before, Caddy repeated
such a request for up to 10 seconds. Servers need sokmo-agent 0.15.0.

With a single server, its card on the **Overview** is as high as the list of sites beside it: where the server is, how busy and
how full it is with larger bars, and when that was measured. With two or three servers they share the height.

A line that names a problem opens the list of exactly the sites it counts. "2 sites are down" on a server's card leads to the
sites of that server, and "stopped on 1 site" beside the queue workers leads to the queue of that site. The list of sites has
the filter **Queue workers stopped** for this. A short list that was opened with a filter now shows the filter, and one press
on **All** brings back the other rows.

**Servers** with a single server shows it over the whole width: how busy and how full it is, and its sites by name. Up to four
servers stand on the page without a heading. Pointing at one of the usage charts of a server changes the numbers beside all
four, with the time once under them, instead of opening four boxes. Fields and buttons now have the same height in the
alert limits, the log search, the sign-in pages and "Confirm it’s you" as everywhere else.

**Settings → About** links to two new pages: [what your panel sends out](docs/connections.md), with every connection to the
outside and how to turn it off, and [what your panel keeps](docs/data.md), with how long each kind of data stays and what is
left after a site or a person is removed. Each release now comes with a signed list of its parts, with versions and licences,
and the panel shows the licence text of each part: see [versions that get fixes](docs/supported-versions.md).

When the panel loses its connection to its database for a moment, a deploy, backup, PHP change or removal that was just
starting goes on, an alert is not lost or sent twice, and saving a form once makes one server or channel. A server whose
agent updates and key repairs had stopped for that reason gets them again. Sign-in limits count one IPv6 network as one
visitor. The panel now runs on Laravel for Rust 0.5.

The build workflow for Laravel for Rust puts the app's translations (`lang/`) in the release. An app that already has the
workflow and adds translations needs one more line, which is in the [guide](ops/README.md#app-build-workflows).

**Change PHP version** knows which versions the app that is live accepts. It reads them from `composer.json` and
`composer.lock` when the dialog opens, and a version that the app or one of its packages refuses cannot be chosen and says
which one it is. Before, such a version was installed and tried first, and then refused. The progress of a change comes into
view when it starts.

While PHP is installed, for a new site or for a change of version, the page shows what the server prints: each package that is
unpacked and set up, and the error when one fails. Servers need sokmo-agent 0.15.0 for this. When a change of version fails,
the site's settings say that the new version is still on the server and nothing uses it, and **Remove PHP 8.5** takes it away
with one press.

Deleting a site takes two steps, as for a server. The first is a picture of what is deleted for good and what stays, and the
database moves from one side to the other when you choose to delete it too. The second asks for the site's name. Rolling
back shows the release that serves now beside the one that comes back. Deleting a project shows that its servers and sites
have to move first.

A site has its own menu on wide screens, as a server does. The main menu folds to icons, and beside it stand Back, the name
and state of the site, and its pages, with a mark where something needs a look. The site's pages start higher, the menu stays
when you scroll, and it is there on the page of a deploy too. Another site from the menu opens on the same page. Each page has
its own address, such as `/sites/{id}/logs`; old links with `?tab=` still work.

A server's own pages now hold everything about it. **Sites** and **Backups** are the lists from the main menu with only
this server in them: the same search, filters, order and actions. **All** goes to the same list of every server and keeps your
search and filters; on a phone it is in the menu with the three dots. **Databases** says whose each database is, and on a
database server how large it is and where its site runs. A page is there once it has something to list. **Add a site** and
**Add a database** know the server and do not ask for it. Another server from the menu opens on the same page, or on its
Overview when it does not have that page. Back still leads to the server that you came from after you reload a site. Search
(`⌘K`) opens these pages: "web-1 backups", "shop deployments", or "server backups", which asks which server. In the lists of
sites, a site whose last deploy failed says so and has a filter of its own.

On a phone and a tablet the row of tabs of a site or a server is one button now. It names the open page and says when another
one needs a look. It opens a sheet from the bottom with every page and what is on it. A site's sheet has a search that also finds what is
inside a page: "php" and "domain" lead to Settings.

The releases of a site start with a timeline: how long each deploy took, how it ended, which release serves, and an arrow where
Sokmo went back. A site that is up says so in calm green, also after a deploy that failed; yellow is only for what needs you.
A site that is down no longer calls its release "Serving". Tables and logs are rounded cards like the rest.

On a phone the top of a site's page takes less room: one line says what it runs on and which server has it, and **Details**
opens the rest. A PHP site now shows the PHP version it runs on, not the one its release was built with.
On a computer the same facts stand on one line: what the site runs on, its server and its repository. The port is beside the
web server under **Processes**.

Saving the environment of a Laravel PHP site, going back, or deploying the live release again no longer gives a visitor an
error now and then. Installing a PHP version waits while Ubuntu updates its own packages. Servers need sokmo-agent 0.15.0.

A server with both IPv4 and IPv6 connects when the panel has no IPv6 of its own. Behind a proxy such a server can call the
panel over IPv6, and the panel kept that address and then could not sign in. It now tries the address first and uses the
IPv4 one when nothing answers. While a server is set up, the checks that passed fold into one line, so the live output is on
the first screen, and the step that runs grows on the clock beside the others.

Removing a server takes two steps. The first shows what Sokmo forgets and what stays on the machine, and says that the
provider may still bill you. The second asks for the server's name. A server that nothing is connected to yet has nothing
to lose and needs only the first.

Sokmo tests your backups by itself. Once a week, at a quiet hour, it restores the newest backup of each site with a schedule
into a temporary database on the server, checks every table, counts the rows and removes it again. The site is not touched.
Its **Backups** tab says when a test last passed, what it found, how long it took and how the last 8 weeks went. A backup that does
not restore sends the new alert "Restore test failed", and one message when it works again. A test that was skipped for lack
of disk space, or that could not run because the server was away, is shown as just that and alerts nobody. Deploys and your own
restores always go first. **Test now** starts one at any time. Channels that hear "Backup failed" hear the new alert too.
Servers need sokmo-agent 0.15.0, as for a restore.

**Add a server** asks which web server you want, Nginx or Caddy. Both have the same HTTPS,
redirects, headers and restarts without lost requests. You can change your mind until the set-up starts, not later. The
server page says what a server runs, and **Create a site** does too when your servers differ. The MCP tool
`create_connect_command` takes `web_server`. Nginx needs sokmo-agent 0.15.0: when only an older one is out, the set-up ends
before it changes anything on the server and says so.

The installer can put the panel itself behind Nginx or Caddy with `--web-server`, also with own domains for status pages.
Only the first install can choose. Updates keep the web server that is there.

Choose a repository and **Create a site** shows what the app is: the logo and version of Laravel for Rust, Laravel for Go
or Laravel PHP, and a mark for each thing it uses, such as React, npm, PostgreSQL, the queue and the scheduler. A guess has
a dashed edge and the word "guess". **See details** opens the full list, with the file each answer comes from, the program,
Node, and the names in `.env.example` that only you can fill in. Above the form stands only what needs you: a guess to
check, a database that Sokmo does not set up, something it cannot run yet, or a file it could not read. A repository without
Laravel shows which files Sokmo looked for and what is missing, and asks you what the app is built with. Sokmo reads only a
short list of files, never an `.env`, and runs nothing. For a Laravel PHP app it also suggests one PHP version and names the
package that holds a newer one back.

The long rows of dots that `php artisan` prints are one mark in a deploy log, so each step stays on one line.

The temporary address on **Create a site** starts with the site's name, such as `shop.203-0-113-8.sslip.io`. Before, a second
site on the same server got the address of the first one and was refused.

Create and run Laravel PHP sites from the panel. Sokmo reads which PHP versions your app accepts and suggests the newest one
that fits, with the reason; you may choose another. There is no port and no binary name to fill in. The setup installs the
version when the server does not have it, as a step of its own with live output, then prepares the site, its database, a
worker and the scheduler. The page gives you a build workflow for GitHub Actions, with Node only when the repository has a
`package.json`. Deploys, rollback, migrations and queue restarts then work as for other sites, with `php artisan`. Needs
sokmo-agent 0.13.0; the page says so when a server has an older one.

Change the PHP version of a live site under **Settings**, **What it runs**. The web part, workers, scheduler and terminal
always share one version. Sokmo installs the new one if it is missing, tries it beside the running site and moves the site
only when its health page answers. Otherwise the site stays where it was, and the page says why. If the build still uses
another version, the page shows the line to change. Only owners and admins can do it. Needs sokmo-agent 0.14.0. AI agents
can create a PHP site and read its version over MCP. See [Rust, Go and PHP versions](docs/build-versions.md#php).

The list of servers on that page shows the free memory and disk of each one and how many sites it has. Sokmo suggests
the server with the most free memory when at least two have a fresh reading and room left, and one has more than the
others. An old reading is not shown as if it were new, and database servers, which cannot host a site, are named as left
out. The server now comes before the web address, because the DNS record depends on it. Beside the form, a small picture
of what Sokmo will make fills in while you choose.

Restore a backup from the panel. On a site's **Backups** tab, choose **Restore**. The server makes a new database beside the
one the site uses, with live output, and checks it: the file is whole, every table is there and every row is counted. The
site notices nothing. Then you see both databases side by side, and whether every table is there, and may switch. Sokmo first says what will be missing, how
often you deployed since and that waiting jobs run again, and asks for the site's name. The old database stays under a dated
name until you remove it, and you can go back to the old data. A damaged file, a wrong key, a missing PostgreSQL extension, too little
disk or a server restart ends in one clear sentence and leaves nothing behind. Only owners and admins can do it, and the
Diary has every step. A backup that was restored once says "tested". Needs sokmo-agent 0.15.0, which the panel installs by
itself. See [restore a backup](docs/backups.md#restore-a-backup).

Backups you can see. A site's **Backups** tab says in one sentence whether it is safe, and shows the last 14 nights as
marks: saved, tested, failed or missed, with the size of each copy. The list has one calm line per copy. A press opens its
details: the way from the database to the bucket and where it stopped, its size beside the ones before, and whether it was
tested. Restore says up to when the copy has your data, and leads to an older one if you lost something before that.
Switch, go back and remove each show what they do: which database the site uses, how much disk it takes or gives back, and
which part of your data will be missing. The **Backups** page of a team says how many sites have a copy
from last night, puts sites with the same cause together with one action, and shows every server by night. See
[is everything safe](docs/backups.md#is-everything-safe).

The panel stays fast when it gets old. With 400 sites, 100,000 deploys and 82,000 backups, Backups, Storage, Deploys, the
search in the Diary, the server pages and the job that finishes GitHub builds read whole tables; now they read what they
show. A test opens every page with a year of history and fails when one reads more. Releases that nothing needs any more
and failed backups go after a year, failed background jobs after 30 days. `docs/data.md` says what is kept and for how
long. The search in the Diary uses `pg_trgm`, a part of PostgreSQL; where that is not allowed it still works, only slower.

A server now has pages, each with an address of its own: **Overview**, **Sites** (with more than five), **Access**,
**Updates** and **Settings**. On a wide screen they are a menu beside the main menu, under the name and state of the
server, with a number only where something needs a look; the main menu folds to its icons there and opens again on the
other pages if you had it open. On a phone or tablet they are tabs.

The overview starts with one sentence about the server and the one thing to do: which site is down, slow or failed its
last deploy, that no reading came for a while, or that all is well. Under it load, CPU,
memory and disk are four lines on one time: point at one and the others show the same moment. Beside them, from the top
of the page, stands what the server carries: sites by language, databases, how many are backed up, and queue workers. The
same card says what the server is: Ubuntu, web server, agent, cores, memory and disk, provider, the city it stands in
with the flag of its country, its price where Sokmo made it, and uptime. The server knows its place from its provider;
you type nothing. Then every site as a mark, with the
names of those that need a look, how fast they answer, and the deploys of the last 14 days. The overview of the team
also shows the use of its servers, answer times and deploys. When the disk fills steadily, the page says around which day it is full; without at least
three days of steady growth it does not guess. The words beside the name, such as "Works, 1 site is slow", are the same on every page, and the
list of servers, the search and the switcher show the same state: a server with a site that is down is never green there.
SSH access and the host key are under Access, which starts with the command to log in yourself; restarts under Updates; the provider, the project, the alert
limits, the setup steps and Remove under Settings. While a server is being set up nothing changes. Old links still lead
to the right place.

Updates has one list of what needs a restart: the server, PostgreSQL, PHP sites, services, and Rust and Go sites. Its
number counts only what a person must do. What Sokmo cannot do itself yet, such as a restart of the server, says so and
gives the command first. A site whose last deploy failed has its own mark, a cross, in the squares and lists. The warning
that servers may ban the panel's own address is now shown once, in Settings under About, to the owner of the panel.
Memory is shown in GB, as servers are sold.

Pages stay fast when there is a lot of history. With 400 sites, a million deploys and 390,000 backups, the overview used to
wait 144 ms for the database and now waits 21 ms, the list of sites 707 ms and now 54 ms, and the backups 581 ms and now
44 ms.

The menu is shorter and has no headings, only a thin line between its groups. What Sokmo works with outside your servers
has one page, **Connections**: GitHub, storage, AI clients and DigitalOcean, each with its state. What needs you comes
first and says what is wrong, and what is not connected has a Connect button. GitHub, storage and AI clients open from
there and lead back to it. "Agents" is now called **AI clients**, so nobody takes it for the Sokmo agent on a server. All
addresses and shortcuts stay the same, and search still finds each page by its name.

The **Logs** of a site come as one live stream. A line is on the page a moment after the site writes it, where the page
used to ask every 3 seconds with a new SSH connection each time. The panel follows a log once, however many people watch
it, and stops a few seconds after the last one leaves. Pause it to read, and the new lines wait. After a lost connection
the log goes on where it was; when lines are missing, the page says so. A hidden tab rests, and a tab that nobody
touched for 30 minutes stops until you press Continue. Secrets are now also hidden when a program writes one in two
pieces. This needs sokmo-agent 0.15.0 on the server; with an older one the page works as before.

A server can have two addresses, IPv4 and IPv6, and Sokmo now knows both. It learns the second one when the server
connects and from the regular measurement, shows it on the server's page with its own copy button, and tries from
outside about once a day whether it answers. A domain is right when each of its records leads to one of the two, so a
site with a right A and a right AAAA record is ready. When a record is old, Sokmo names it and says what to do: "The
AAAA record points to 2001:db8::9. Change it to 2001:db8::5 or remove it." The records to add show A first, then AAAA as
optional, and only when that address answers. AI clients get the same facts. The Diary says when the second address
changes.

While Sokmo sets up a server, the running step shows what the server prints, at the newest line, and counts its time.
Scroll up to read and it holds still; one press goes back to the newest line. A finished step folds its output away, and
a failed one stays open. The output has the colours of the deploy log, and among what apt prints the packages stand out.

Every choice from a list, such as a project, server, site, branch or time zone, opens the same way. On a phone it is a
sheet that rises from the bottom, with rows for a finger; on a wider screen it is a menu under its button. A list with
more than seven choices has a search that also finds a site by its domain and a server by its project. The filter by
project now goes from one project to another in one step. Buttons, filters and fields that stand side by side have the
same height on every page, and on phones the buttons of a dialog are as tall as they were meant to be.

Change a site after you made it, in its Settings. **Domains** is one list: the main domain and the others, which redirect
to it or show the same site. Each says what a visitor meets now: waiting for DNS, with the record to copy; certificate on
its way; live; or what is wrong. Make main moves the site to another of its domains. Sokmo changes over only when the new
one answers, keeps the old one, can change `APP_URL` too, and puts everything back when it fails. For seven days there is
an Undo. **What it runs** has the branch and the health path. A new branch says what the next push does and which line to
change in the build workflow; the live release stays. A new health path is tried on the live release first. The Diary
finds a site by the domains it had. The main domain changes only on servers with the Sokmo agent, and domains that
redirect need sokmo-agent 0.13.0.

The charts tell the truth about time. A server that did not answer for five hours used to look like a small step in the
line; now those hours are hatched, as wide as they were long, and say how long. The lines go straight from reading to
reading, the values and the alert limit stand beside them, and the arrow keys and a table give the same numbers. A
server's page shows the 7 days that Sokmo keeps, next to the last hour and 24 hours. A site's page shows its answer time
for an hour, 24 hours, 7 and 30 days: the typical time, a band up to the slowest 5%, and a mark for each deploy, red
when it went back. Sokmo keeps these times from this update on, from the checks it already makes, for 30 days.

A message that cannot leave the panel is never called "sent". Without a mail server, an email channel says "needs a mail
server" in the list, the form and the alert settings, a test says that nothing was sent, and the history shows the
message as failed with the reason. The panel suggests a channel that works at once, such as Slack or Telegram. The update
also corrects old emails in the history that were marked as sent. See [send email from the panel](docs/mail.md).

Search (`⌘K`) knows everyday words. "ssl", "cron", "logs" or "disk" lead to the right part of a site or server, and
"password" or "invite" to the right page. With more than five sites, an action such as "restart" first asks which site,
or you type "restart shop". Where Sokmo has no such thing, such as billing or FTP, one line says so. Words match exactly
now, so "user" no longer finds a theme; only names of sites and servers forgive missing letters.

A status page for a project or server with more than 50 sites starts with none ticked and says why, with a count while
you choose. On a site that is down, "Tell visitors" in the Uptime card opens the incident on its published status page.

Storage is tested before it is saved. When the test fails, the form stays open with the reason at the field it is about,
and "Save anyway" keeps the connection as it is. A new project opens at once, with "Add sites" to move sites into it.
When an app asks for access, you see only what it asked for and how to allow more. After "Set up an authenticator app",
the keyboard focus goes to the setup. Overview says in words what an app may do, without ids.

The first day is easier. Until the first deploy, a site's page shows a short list of what is left (setup, environment, domain,
first deploy) instead of empty tiles, and there is no deploy button before the setup is done. The setup card says what it
really waits for: the queue, the server, or you. A message says "Started" for work that only began, and where to follow it;
"Done" now means done. Create a site asks for the web address first, with the temporary address and the DNS record right below.
When the panel has no HTTPS address yet, Add a server says so as soon as it opens, with the setting, the file and the
commands. In empty lists the next step is a normal button.

Paste a whole `.env` on a site's Environment tab. It reads comments, quotes, `export`, values of several lines and repeated
keys, then shows which keys are new, changed or the same before anything is saved, never the values you have. One save, one
restart. Keys that a live site should rather keep, such as `APP_KEY`, are not ticked, with the reason. Sixteen plain settings
such as `APP_ENV` and `LOG_LEVEL` show their value; those already marked Secret stay hidden until you choose Show them.

A failed deploy now says first how your site is: up on which commit, down, or nothing live yet. Then the cause, then one
next step as the main button, such as rolling back, adding the missing key, or the line of the log with the error. It only
offers what can work now and what you may do; when there is no earlier healthy release to go back to, it says so. The page
of a site has one such banner instead of two, and one line of it on the other tabs. A build that failed on GitHub no
longer goes unnoticed: the site and Deploys show it, with the commit that is still live and a link to the build, until a
good build comes after it. The page of a deploy shows its steps once, and on a phone they fold into one line, so the log
is near the top. Search (`⌘K`) can restart the web server, the worker, or everything of a site.

Every page below another one has a Back button at the start of the top bar, where it takes no room from the page and stays in
reach. It says where it goes when the path beside it does not, and returns to the page you came from, with its filters and scroll position; after a direct visit it goes one level up.

Give a status page your own domain, such as status.example.com, under Details in its editor. The panel shows the one DNS
record to add, ready to copy, says what it sees now (not found yet, points somewhere else, behind a proxy, ready) and
looks again by itself or with Check now. HTTPS comes by itself, and the old address then sends visitors to the new one.
The domain gives the page, its history, JSON, badge and pictures, and nothing of the panel: no sign-in, no API, no
cookie. The update sets up the panel's web server for this and puts the old configuration back if the new one is
refused; with your own web server in front, add the domain and its certificate there. The panel now answers only at the
address in `APP_URL`; every other name that leads to it gets "not found", and `/up` answers there and on the server
itself. See [your own domain](docs/status-pages.md#your-own-domain).

Projects are for sites too. Every site now has its own project, which can differ from its server's: the project is the
product or client, the server is where it runs. Sites you have start in the project of their server. Each project has a
page that begins with what is wrong, then shows its sites, servers, latest deploys and status page. The project
switcher is gone. Instead you filter Overview, Sites, Servers and Deploys by project; the filter is in the address, so
you can share it, and the numbers in the menu always count the whole team. Press Select on Sites or Servers to move
many at once, also to a new project. When a server moves, its sites in the same project go with it, and servers that
share a database move together: a site can only use a database server in the same project as its own server. A project
can be deleted once it has no servers and no sites. Agents can give a project when they create a site. A small team
with one project sees none of this, except the Projects page.

The panel is lighter for a large team. With 400 sites, Sites, Overview and Servers are less than a quarter of the size they
were, and every other page no longer carries the list of all sites. Search (`⌘K`) loads that list when you reach for it and keeps it while you
move between pages; you can type at once, and it says so when the list did not load. While something deploys, a page asks
only for the sites that changed. Search on Sites looks at names and domains, not at commit messages, and puts names that
start with your words first. The menu next to a site's name lists the sites of the same server first and says how many
more there are. With more than ten sites, the site filter on Deploys is a field you type in. Search in the Diary also
finds a site by its name.

The server page says truthfully which updates wait: PHP and PostgreSQL with their versions, Ubuntu security fixes and the
kernel, and when the server last looked. "Up to date" now needs a good look at every package source in the last 48
hours. If a source cannot be read, the page names it and the reason, and says "not known". It also names what still
uses files from before an update. PHP sites get the new files by themselves without losing a request, for libraries
such as OpenSSL too. Rust and Go sites and PostgreSQL are named and never restarted by surprise. "Restart" on the
server page now does it from Sokmo, without SSH. The Servers list shows a short note only when there is something to
say. This needs sokmo-agent 0.13.0, which servers install by themselves within a day; until then the page says what it
does not know.

The Sites page stays tidy with hundreds of sites. From 11 sites it has groups, by project or by server, and with more than
50 they start closed: one line with the name, the number of sites and how many are down. Pick another grouping, or none;
your choice and the groups you open stay on your device, and the grouping is in the address. "Needs a look" above the
groups names what is wrong, and an unreachable server is one line, not one for each of its sites. Search and filters look
inside closed groups too, and Select can take a whole group. When you go back to the page from a site, your search and
filters are still there. With 10 sites or fewer nothing changes.

The Overview, Servers and the page of a server stay as tidy. The Overview says in one sentence how your sites are, with one
bar that counts them, and lists what needs a look: one line for each cause, such as a server that does not answer or
several sites that went down after their deploy, each with a link to exactly those sites. Below are the servers with the
most trouble and a mark for each site, how fast your sites answered in the last hour, the deploys of the last 14 days and
the latest from the Diary. With 10 sites or fewer it lists the sites themselves. From 13 servers the Servers page is a
table with search, filters by state and groups by project; the cards stay up to 12. Both show how much memory and disk is used, not only the percent. The
page of a server says how many of its sites are down and has a search for its sites and databases once there are more than
10, and a menu beside its name goes to another server. States have a shape as well as a colour everywhere.

See which Rust or Go version built a release: on the deploy page, on the site page for the live release, before a rollback
and over MCP. The build workflow now writes it into the release. Workflows you already use keep working and show no
version until you add one line. See [Rust, Go and PHP versions](docs/build-versions.md), which also says how to pin and
raise a version.

Live pages stay still while you read. Scroll up in a log or down in the Diary and nothing moves; a button counts what is
new and takes you there. At the live end, new lines and entries glide in. The Diary, the server charts and a site's
health now keep themselves up to date. Charts change shape instead of jumping when you pick another range or a new
reading comes in, and their scales are round numbers that hold while the data fits. A log with thousands of lines stays
smooth while it grows. With reduced motion, or after a key press, everything changes in place.

Back up a site's database to your own bucket, from the new Backups tab of a site. The server encrypts the backup before it
leaves and sends it straight to the bucket; storage keys never reach the server. The owner downloads the backup key first,
because only that key opens the backups. A deploy goes before a backup, and a failed backup leaves nothing behind. The new
Backups page also has the backups of removed sites, with the commands to restore one by hand. There is no restore button
yet, and the page says "not tested". A storage connection that holds backups cannot be removed. Servers need sokmo-agent
0.12.0. See [backups](docs/backups.md).

Back up databases on a schedule: every day at night or every 6 hours, kept for 7, 14, 30 or 90 days. One press turns it
on for a site, or for every site without a schedule on the Backups page, which says how many sites have a good backup
from the last 24 hours and lists the missing ones first. New sites can join by themselves. A missed backup starts when
the panel is back, a failed one is tried again, and one that a deploy stopped runs after it. Old scheduled backups are
deleted, but never the last three good ones, never your own, and none while backups fail. Channels that hear "Site down"
now also hear "Backup failed" and "No good backup", once, and when it works again. A server that is not on the Sokmo
agent is named before a backup starts, with a button to switch. AI agents see the state of a site's backups in
`site_status`.

Pages no longer jump while they load. The panel's fonts are there before the first text, passkey buttons and counting
numbers keep their place, and waiting lists, tables and the deploy dialog already have the shape of what comes. Quick
work shows no loading sign at all: a spinner, a placeholder or the bar at the top appears after 300 ms and does not
flash. On a slow page change the old page stays and dims, and the bar never runs backwards.

Choose what each notification channel hears and when. A channel can take only warnings and problems, keep quiet hours in
its own time zone, and get a daily summary. What waits during quiet hours arrives as one message; a site or server that is
down is still reported at once, unless you choose otherwise. Press "I am on it" when something is down. If nobody does,
a second channel can step in after a time you pick. The panel can also call an address every minute, so an outside service
warns you when the panel's own server is down. Channels you already have work as before. See
[Notifications](docs/notifications.md).

See what comes next until your first deploy is live. The Overview lists five steps: secure your account, add a server,
connect GitHub, create a site, deploy. Each step reads its state from your team, says when Sokmo is still working or when
something failed, and links to the right page. Only the next step has the main button. Empty pages name the same step, and
a member whose role does not cover it sees who to ask. Alerts and storage are listed as optional. Hide the list if you do
not need it; Help (`?`), or More on a phone, brings it back. It goes away by itself when a deploy is live.

Create a server without leaving the panel. Connect your DigitalOcean account once with a token that has only the scopes
the panel lists, then pick a region, a size and an Ubuntu version under Servers > Add a server > Create a droplet. The
panel shows the monthly price before anything is created. The new droplet connects itself. Setup then starts right away
if you own the team and saved an SSH key; otherwise Sokmo first asks how you can get back in. Pressing twice, or a lost
answer, never makes a second droplet. DigitalOcean bills you for it, and removing a server from Sokmo does not delete the
droplet.

Menus, lists and tooltips grow out of the button that opened them, open upwards when there is no room below, and leave as
smoothly as they came. A dialog keeps its text until it is gone, and you can already click the page or open the next one
while it closes. Search and anything opened with a key still appear at once.

Tell your visitors whether your sites work with a public status page, under Activity > Status pages. Start from a
project, a server or a single site, set the public names, order and groups beside a live preview, and publish. A site that
joins the project later never shows by itself; the panel offers to add it. The page shows the state now, uptime for the
last 90 days, 30 at a time, what happened on each day and the incidents, with a history page by month. There is a JSON
address and a badge. Make it yours: three layouts, your logo, tab icon and main colour, light or dark, a short text, links, and sites
in groups. "Back to the default look" undoes all of it and keeps the sites. Sokmo opens and closes incidents from its own
checks; members who can deploy add notes or open one by hand. Domains stay hidden unless you show them, and server names,
addresses, commits and errors are never public. See [status pages](docs/status-pages.md). When the panel itself has no
internet connection, site checks are now skipped instead of counted as failed.

Every page fits a 320 px phone and a page zoomed to 400% without scrolling sideways. Buttons and links are easy to hit
with a finger, also on a tablet or a laptop with a touch screen, long names wrap on a phone instead of being cut off, and
a phone on its side keeps more room for the page. The words
and icons of every button, tab and filter sit in its middle.

Sort sites, access tokens, agent tools, environment keys and queues by their column names: once for ascending, again for
descending, a third time for the page's own order. `site 9` comes before `site 10`, empty values stay last, and the
browser remembers your choice. The column names of a long table stay on the screen while you scroll, and screen readers
read them with each value. On Sites, drag the edge of Last deploy or Server to see long names in full, or use the arrow
keys; the deploy and log buttons no longer wait for the mouse. A new access token has "Select all" for its sites.

Connecting an MCP client ends on a clear page. After Allow, Sokmo shows the app, the workspace and the access it got, then
takes you back to the app. The Agents page follows it without a reload: waiting for the app, connected with a few questions
to try first, or not finished in time with the way to start again.

Invite people to your team under Settings > Team. Each invitation is for one email address and one role, and its link
works once, for 7 days. The panel shows the link to copy, and also emails it when a mail server is set up. People
without an account make one from the link. Owners can change every role; admins manage deployers and viewers; a team
always keeps an owner. Removing someone, or leaving, takes away their access tokens, connected apps and SSH access to
the team's sites at once, and the page says so while a server has not confirmed yet. Agents can list the team with the
new read tool `list_members`, without email addresses.

The keyboard never loses its place. A new page starts at its title, a closed dialog goes back to the button that opened
it, and after a delete focus moves to the next row. Tabs, filters and log tools are one Tab stop: use the arrow keys, Home
and End inside them. Charts show a focus ring. Single-key shortcuts can be turned off in the shortcut list (`?`). A busy
button keeps its width and shows a spinner only when the work takes a moment, and small controls are easier to hit.

The panel can update itself. The owner of the panel sees a new release on the overview and under Settings > About, with
its notes, and starts it with one button after confirming who they are. Running deploys and setups finish first and new
ones wait. The page shows each step and the log, and comes back by itself after the restart. The panel looks for a new
release once a day, which can be turned off. The owner of the panel is an owner of its first team.
A small updater on the panel's server does the work: it checks the signature before it unpacks anything, installs only
newer versions from the official repository, and goes back to the old release by itself when a step fails or the server
restarts in the middle. Every upgrade, also over SSH, first saves the database in `/var/backups/sokmo`. Run the installer
over SSH once to turn this on.

Whole numbers stay whole while the figures on the overview count up.

The text of a button that shows its progress sits in the middle of the button again.

Server cards keep one size however many sites a server has. Up to three sites show by name; with more, the card counts
them by state, names the one that needs a look first and links to the full list. The bars show amounts as well as
percentages, such as `1.4 / 1.9 GiB`, and provider logos have their own colours. With more than six servers, the
overview shows the ones that need a look first and links to the rest.

When a server stops answering, the team gets one alert that names the server, says what to check and lists the sites
that went down with it, instead of one alert per site. One message follows when it answers again. A site that stays
down after that gets its own alert. Nothing is sent when the panel itself is offline: it checks its own network first,
and `SOKMO_NETWORK_CHECK` sets the addresses it tries. Channels that already hear about a down site or a low disk get
these messages too. A server that is back shows within five minutes instead of up to thirty.

A server that no longer answers can now leave the panel together with its sites, after you type its name. Before, a
server deleted at its provider stayed in the list forever. Only the records in Sokmo go; nothing connects to that server.
A single site can be removed the same way, also when only its database server is gone. If the database server still
answers, Sokmo closes the site's access there and keeps the database.

Automatic security updates no longer restart the panel's own workers in the middle of a deploy or server setup.

If the panel install or a server setup is cut off while packages unpack, running it again now repairs them and carries on.
Before, every later run could stop at the same package.

Running the installer or the server setup again no longer pauses the server's network for a moment when the firewall is
already set.

A server now sends one alert when CPU load, memory or disk use stays high, and one message when it is back to normal.
This replaces the disk reminder that came every six hours. Open alerts show on the overview and the server page, where
owners and admins can change a limit or turn it off. Channels that already hear about a low disk get the new messages
too, and each can be turned off under Notifications.

Storage, GitHub, Agents and Notifications are now in the main menu, under Connect and Activity, and Settings keeps your
account, the team and About. The phone's More menu and search use the same groups and order. The pages moved to
`/storage`, `/github` and `/notifications`; old links still open them. A page you open from a site, a deploy or the new
site form shows the way back to it. New shortcuts: `G` then `B` for Storage and `G` then `H` for GitHub.

Deploys has its own page with every deploy of the team's sites, newest first. Waiting and running deploys stay on top
and update by themselves. Filter by site or result, and share the address to show the same list. Open it from the
menu, the search, or with `G` then `P`.

Building the same commit twice now keeps each build in its own folder. You can roll back to the first build
and get its files back. A small release number tells matching commits apart.

Rollback now follows the releases kept on the server, including older releases brought back into service.
Existing commit folders keep working without another download.
A second rollback goes further back instead of returning to the release you just left.

Messages in the corner now stack: at most three at a time, the newest in front, and a fourth waits its turn. Longer
messages and errors stay longer, the time stops while you point at, tap or tab into them or look at another tab, and a
repeated message shows a count. Swipe one away on a phone; press `G` then `N` to reach them from the keyboard.

Turning off automatic reboots happens at once, with Undo in the message, instead of asking first.

Three new MCP tools are available. Read tokens can check saved measurements with `server_metrics`.
Deploy tokens can run `queue:restart` on Rust and Go sites and `migrate:status` on Rust sites with `run_command`.
Admin tokens can use `create_database` to queue setup for a site's missing database without seeing its password.

One GitHub build of a site is deployed once, even when a job is retried or GitHub sends the webhook again. If Sokmo
cannot queue a deploy when the webhook arrives, it tries again every minute. Running the workflow again on GitHub, or
pressing Deploy now, still deploys.

Numbers, sizes and dates read the same way on every page. Disk and database sizes count in 1000s (GB); memory counts
in 1024s and says so (GiB). Slow response times show in seconds, dates have a month name, and a value Sokmo does not
know yet shows as a dash instead of zero. "3 min ago" labels keep counting while the page is open, and point to the
exact time.

A panel install that stopped halfway continues with its own key and password when you run it again. An upgrade
keeps the running build until the new one is healthy, also when a tag was rebuilt, and goes back to it with its
services if anything fails or the run is stopped. The health check needs status 200 from the new build itself.
Without `--version`, the installer picks the newest panel release and no longer mistakes an agent release for one.

After a worker stops during a deploy or rollback, Sokmo checks which release is live on the server.
If it cannot tell, the panel says so and asks the server again every five minutes for a day. Interrupted server setup and agent switches now show how to
retry, even if setup stopped between steps. Jobs still waiting in the database queue keep their place.

Server setup and agent maintenance now run on a separate worker. Two sites can deploy at once.
Deploys waiting in the queue keep their place, including builds from GitHub. The panel still
detects lost deploys. Upgrades let workers finish their current jobs and SSH commands.

Choose “Stay signed in for 30 days” when you sign in, and this browser does not ask again until then. The Security
page lists your remembered devices, with “Sign out” for each and “Sign out everywhere”. Changing your password,
authenticator app or passkeys forgets them all and ends your other sessions.

Sensitive actions ask for your password, a code or a passkey again if you last confirmed more than 15 minutes ago:
showing an environment value, adding SSH keys, changing two-factor sign-in or passkeys, creating tokens, connecting an
app, and deleting sites or servers.

Settings has a Storage page. Connect any S3-compatible bucket once per team: Sokmo writes, reads and deletes one small
file to test it, and says in plain words what to fix. “Use storage” on a site's Environment tab writes the bucket's
keys to its `.env` and can restart the app. For storage on a private address or without HTTPS, set
`SOKMO_STORAGE_ALLOW_PRIVATE_ENDPOINTS=true`.

The Overview shows why a site or server needs a look without cutting the text off, and the Diary beside it fills the
space it has. Every Diary entry reads as a sentence; some showed an internal name such as `server.update`.

Today's deploy and rollback counts and the daily charts on Overview, Diary and Agents use your browser's time
zone. Uptime days stay in UTC.

Two sites saved at the same moment can no longer both claim the same domain or alias.

Once a day, Sokmo deletes Diary entries and deployments older than one year, and GitHub webhook records older than
30 days. Each site always keeps its last 50 deployments, and releases on your servers are not touched.

Sites show their own favicon in the site list, the overview, the site page and the command palette. Sokmo fetches
it after each deploy and once a day; a site without one shows its runtime's mark.

The site list is shorter and easier to scan: each site takes two lines, and its last deploy shows the message, time
and commit together. A deploy that failed or was rolled back does not change them. On a phone, each site has one
Deploy button.

The overview and a database server's page show which app servers and sites use that database server, how they
connect, and whether each site is up.

An access token can be limited to chosen sites on the Agents page. Each token and connected app may make
120 MCP requests a minute; beyond that the endpoint answers `429` with `Retry-After`.

Each site shows when its scheduler last ran and whether that run failed. Sokmo alerts your team when the
scheduler stops and again when it runs. To get the alert on a channel you already have, select
“Scheduler stopped” on the Notifications page.

Save a site’s environment on its own or restart the web service, workers and scheduler in the same
queued job. The Environment tab reports the health check and offers a retry if the job fails.
MCP `set_env` accepts `restart` and defaults to saving only.

The panel remembers log wrapping and timestamps, Overview and server chart ranges, the MCP client tab and the Sites sort order. Site log links now open the selected source.

Dashboard metrics, permissions and icon buttons now show help on hover and keyboard focus, with visible explanations on touchscreens.

Deleting a site now requires its name, removes its files and services, and records the result in
the Diary. You can also delete its local or remote PostgreSQL database and role. No backup is made.

The Diary searches and filters the full team history. Load older fetches the next 50 entries,
and the activity chart counts all entries from the last 14 UTC days.
When a database needs a restart to accept public connections, owners and admins can restart
PostgreSQL and retry setup from the failed site.

Webhook signing secrets stay visible until dismissed on the Notifications page. App errors
show the request ID, and expired forms offer a reload. OAuth consent shows all form errors.
The command palette can copy release SHAs, IPs and SSH commands before a visit.
The first-site checklist checks GitHub installation status. Sites link to their servers and
show the live release message. Used access tokens no longer say “no calls yet”.
Loading more application logs preserves the numbers of lines already on screen.

Deployment failures now hide site secrets in new Diary entries. If a worker stops after switching
releases, recovery marks the site Down until health checks confirm it is serving traffic.
The panel rejects SSH keys with carriage returns or tabs and environment values containing NUL
or line separators.

Sokmo requires a pinned host key before the first SSH login. The connect command supplies the key.
For a server added by IP, an owner verifies the Ed25519 fingerprint from the server console.
The panel installer verifies a signed, version-specific SHA256SUMS before unpacking any release.
Agent 0.8.3 blocks direct loopback TCP connections to other site accounts and the panel.

Five wrong two-factor codes require a fresh sign-in. Each account allows 20 wrong codes per hour.
GitHub installation callbacks now verify the session and the app that owns the installation.
SSH key changes appear only in the affected sites’ team Diaries. Personal key additions and claims stay private.
Teams can use the same domain on separate servers. Each team and server still requires unique hostnames.
An owner must confirm a connection report sent from an address the server didn’t report.
Failed journal reads hide site secrets. OAuth requests without a scope get Read access.
Personal tokens default to 90 days and stop working when their owner loses the required team access.
Panel releases exclude the old helper binary. The installer stages files under /root and saves the private owner link in /root/sokmo-setup-link.

Site setup now verifies public PostgreSQL connections against the database server's CA and IP address.
Retry setup to upgrade an existing public connection. Private connections are unchanged.

The uptime calendar keeps daily totals for 90 UTC days, even after checks leave the live pulse.

Panel refreshes skip unrequested site and navigation queries. Deployments send log output once,
and database servers show hosted sites while sizes load in the background.

GitHub deploys wait up to 30 minutes for a busy site and appear just once in the Diary while waiting.
If a deploy can’t start, the Diary explains why and channels that receive failed deploy alerts get a notice.

### Fixed

- Deploys, environment updates and other user actions now have a dedicated worker. The panel
  flags unreachable servers and backs off SSH polling so deleted hosts no longer delay actions.

- Site deletion now runs in the queue so agent upgrades and remote database cleanup can finish
  after the HTTP request ends. Failed or interrupted deletions can be retried.

Work towards v0.1. Everything below has been tested end to end on DigitalOcean droplets.

### Servers

- Slow SSH calls during root key checks, database changes and site removal no longer hold database
  rows locked. The panel also limits how long a query can run or wait for a lock.

- Connect a server with one install command, on Ubuntu 24.04 or 26.04 LTS. The provider is detected
  (DigitalOcean, Hetzner, AWS, Alibaba Cloud and others), a key you already gave the server can be claimed,
  and Sokmo checks you can still log in before it turns passwords off.
- Eight idempotent provisioning steps: packages, a locked-down `sokmo` account, key-only SSH, PostgreSQL 17,
  18 or 19 with automatic minor updates (local only, SCRAM), ufw and fail2ban, Caddy with automatic HTTPS
  (admin API on a private socket), and the agent.
- `sokmo-agent`: the only root power the panel has, installed from the signed repository at apt.sokmo.io and
  kept current on every server. See [sokmo-agent](#sokmo-agent) for each version.
- Server roles: App + database, App only, or Database only. A database server opens SSH only and listens on
  its private address.
- Add your SSH key to root from the server page, and remove a server from the panel.

### Sites

- Laravel for Rust and Go sites, picked from your GitHub repositories and branches.
- Each site runs as its own Unix user with memory and task limits; site names (like `shop-api`) name the
  folder and the systemd units.
- Site tabs: Overview, Deployments, Logs (live, coloured, smooth with long logs), Environment (Config values
  you can reveal and Secrets that stay hidden), Database (size, tables, an SSH tunnel), Queue (pending,
  running and failed jobs, with retry and delete) and Settings.
- Developer SSH access per site, revoked instantly.
- A site can keep its database on a database server, reached over the private network (or over the internet
  with TLS), with access limited to the app server's address. Developers tunnel to it through the app server,
  and only to that database.

### Deploys

- Health checks no longer hide interrupted site setups. Deployments stuck in the queue for over
  45 minutes are marked failed so you can deploy again.

- Build in GitHub Actions and deploy through a GitHub App; a push deploys when its build succeeds.
- Artifacts are downloaded in parallel ranges and their digest is verified.
- Each release is checked on `/up`; a failing release is rolled back by itself, and Sokmo says so when the
  old release is failing too. Interrupted deploys and setups are recovered.

### Agents (MCP)

- Deploys, rollbacks and restarts now check the token owner's current team role. The Diary records
  attempts denied after a role change or removal from the team.

- A built-in MCP server with read, deploy and admin tools: servers, sites, logs, deploys, rollbacks,
  restarts, environment keys, queues, repositories, DNS checks and creating sites.
- Sign in with OAuth from Claude Code, Codex and Claude, or use an access token.

### Accounts and interface

- Teams, passkeys (including passwordless sign-in), two-factor authentication required for owners and
  admins, and a Diary (audit log) written in plain sentences.
- Light, dark, dim and black themes; a phone layout with bottom tabs and sheets.

## sokmo-agent

The root program on every managed server. Servers update it from apt.sokmo.io; the panel updates a server that
is older than the version it needs and records each update in the Diary.

Each published version is also a [release on GitHub](https://github.com/sokmo-io/sokmo/releases).

### 0.24.0 — not published

- The agent can put one site to sleep and wake it again without removing its files or data. Sleep disables
  the site at boot before stopping it. Setup and updates keep it disabled. Repeat an interrupted sleep to
  finish stopping the site. If setup was interrupted, repeat it before waking the site
  ([#455](https://github.com/sokmo-io/sokmo/issues/455)).
- The agent can create a site asleep: `site prepare` takes the settings of a setup and makes the same account, folders
  and files, but enables and starts nothing of the site. It refuses a site that is awake and changes nothing then.
  Repeat it after an interruption to finish. It is a first part of moving a site to another server, and the panel does
  not use it yet ([#455](https://github.com/sokmo-io/sokmo/issues/455)).
- For a move, a sleeping PHP site can run `check`, `optimize` and `link`. The database comes from a backup, so
  `migrate` stays refused, as do all other tasks and commands that somebody wrote. `site remove <id> --asleep`
  removes only the sleeping site, also with `--drop-database`. It leaves an awake site alone, and one with a unit
  that still runs or is enabled. Repeat it after a cut. The panel does not use these yet
  ([#455](https://github.com/sokmo-io/sokmo/issues/455)).
- `site remove <id> --drop-database` no longer ends well while the database is still there, when an earlier removal
  without it was cut off after its record went. It refuses when it can no longer tell
  ([#455](https://github.com/sokmo-io/sokmo/issues/455)).
- The agent can restore a backup of MySQL or MariaDB into a new database beside the live one and keep it there. The
  live database is only read. The events of the copy are off, and the agent notes which ones were on. It refuses a
  second copy, and it says when a row is too large, or when the backup uses another database or a sequence as a default.
  It is a first part of restoring these programs: nothing switches to the copy yet, and the panel does not use it
  ([#1004](https://github.com/sokmo-io/sokmo/issues/1004)).
- In MariaDB, the test of a backup keeps the comments inside routines
  ([#1004](https://github.com/sokmo-io/sokmo/issues/1004)).
- The agent can copy the live release of a site to another server: it sends the release sealed to storage, without
  `.env` and uploads, and the agent of a second server checks all of it and keeps it for a deploy. It is another part of
  that move, and the panel does not use it yet ([#455](https://github.com/sokmo-io/sokmo/issues/455)).
- Packed releases that no deploy took go after a day also on servers that build nothing
  ([#455](https://github.com/sokmo-io/sokmo/issues/455)).
- Personal logins can read a restored PostgreSQL database before the switch. Writers can change data only in the live
  database, with their rights ready as soon as the names change. A copy that cannot open for reading no longer blocks
  a restore, a switch or a new login. Extra write rights keep the old database closed to personal logins and
  remain available when you go back ([#1305](https://github.com/sokmo-io/sokmo/issues/1305)).
- On a database server of its own with PostgreSQL 16 or later, personal logins read such a copy through the same tunnel
  as the live database, also for sites that were connected before. Update the panel before this agent: an older panel
  refuses the new rule when it sets such a server up again ([#1305](https://github.com/sokmo-io/sokmo/issues/1305)).
- A short `statement_timeout` that a site set for its database no longer cancels what the agent does there, such as
  opening a kept copy for reading ([#1427](https://github.com/sokmo-io/sokmo/issues/1427)).

### 0.23.0 — 2027-01-01

- On a server that also runs the panel, the sites leave 256 MiB for it ([#493](https://github.com/sokmo-io/sokmo/issues/493)).
- On the server of the panel itself, the agent no longer restarts PostgreSQL on its own, also before the first site is
  there. New settings that need a restart wait for the one that a person starts
  ([#493](https://github.com/sokmo-io/sokmo/issues/493)).
- On that server the agent also leaves the ways to sign in alone. Only its own login is limited to its key
  ([#493](https://github.com/sokmo-io/sokmo/issues/493)).

### 0.22.0 — 2027-01-01

- `database status` also says how much memory the panel uses when it runs on the same server
  ([#493](https://github.com/sokmo-io/sokmo/issues/493)).
- A PostgreSQL backup can be restored and switched to when the live database is gone. The agent keeps a proof of that
  switch, so an answer that got lost can be read again ([#1302](https://github.com/sokmo-io/sokmo/issues/1302)).
- A PostgreSQL restore now says when the database owner or the mark on the login does not match the site
  ([#1302](https://github.com/sokmo-io/sokmo/issues/1302)).
- A restore that cannot go on because of the database says why: the program cannot start or does not answer, the
  database is gone or cannot be read, or the temporary copy cannot be prepared or checked. One that stopped before it
  made a copy no longer waits for a clean-up ([#1302](https://github.com/sokmo-io/sokmo/issues/1302)).
- The database and debug mode checks now leave out comments after values in `.env`. On Rust sites, `off` and `no`
  also mean debug mode is off ([#1287](https://github.com/sokmo-io/sokmo/issues/1287)).
- Changing or removing a site no longer holds up the other sites while a worker finishes its job, which can take
  150 seconds. They still wait when the removed site shares its account with another site
  ([#685](https://github.com/sokmo-io/sokmo/issues/685)).
- With two lines for one key in `.env`, the checks of the database and of debug mode now read the one that the app
  reads. For a site on Rust that is the first one, from the next change of the site on. For Rust, the check of the
  database reads only `DATABASE_URL`. A tab after `export` counts too
  ([#1281](https://github.com/sokmo-io/sokmo/issues/1281)).
- Removing the agent now ends Xdebug and PCOV on every site, and says so when it could not. It also turns off the
  timers of the agent, which failed again and again without their program. A new installation turns them on again. A
  purge takes the timer for PHP extensions away too ([#613](https://github.com/sokmo-io/sokmo/issues/613)).
- When the agent was stopped while it counted the jobs of a Redis a second time, the next try called the removal off. It
  now knows its own start of Redis and goes on ([#1141](https://github.com/sokmo-io/sokmo/issues/1141)).
- A long list of warnings could stall a restore or a restore test. The agent now reads them as they
  arrive and checks free disk space every five seconds even while the database is busy
  ([#554](https://github.com/sokmo-io/sokmo/issues/554)).
- After a switch to restored data, the agent could keep closing the site's new connections for up
  to seven seconds. It now stops as soon as the databases change names
  ([#553](https://github.com/sokmo-io/sokmo/issues/553)).
- When you add or remove a PHP site, Sokmo waits for requests on other sites before reloading them.
  It reloads on the third try or if PHP cannot report its status ([#887](https://github.com/sokmo-io/sokmo/issues/887)).
- A package that was cut off while it was unpacked could stop later installations. The agent now
  installs it again first ([#895](https://github.com/sokmo-io/sokmo/issues/895)).
- A failed site change no longer stops workers the site still needs. If a change is cut off before
  the app restarts, the agent finishes the restart on its own ([#886](https://github.com/sokmo-io/sokmo/issues/886)).
- The agent puts back missing PostgreSQL addresses before the next restart, even when all sites
  connect over a private network ([#667](https://github.com/sokmo-io/sokmo/issues/667)).
- MySQL and MariaDB backups now leave out account names in double quotes and MariaDB roles.
  A restore could fail if the new server lacked that account or role
  ([#1238](https://github.com/sokmo-io/sokmo/issues/1238)).
- The restore test of a MySQL backup no longer fails when the database has two or more events
  ([#1248](https://github.com/sokmo-io/sokmo/issues/1248)).
- A backup of MySQL no longer names its database beside an event that is older than a change of the
  character set. A restore could fail there ([#1246](https://github.com/sokmo-io/sokmo/issues/1246)).
- The agent no longer deletes a MySQL or MariaDB database just because its name matches a restore
  test ([#581](https://github.com/sokmo-io/sokmo/issues/581)).
- If a connection check fails, the agent still reports a database as down when systemd says it failed
  or stopped. Otherwise it reports the failed check separately. It refuses to restart a running
  database on a failed check. After a start it tries failed checks again, and says at once when
  systemd reports that the start failed ([#612](https://github.com/sokmo-io/sokmo/issues/612)).
- When the disk fills up while Sokmo changes the files of a site, the old files go back without needing new room.
  Before, the web server could keep a new domain that the panel had already given up
  ([#643](https://github.com/sokmo-io/sokmo/issues/643)).
- After an agent update, a busy PHP site keeps its old pool until requests finish. The same
  goes for adding the upload check back. The agent tries every five minutes and reloads on
  the third try or if PHP cannot answer ([#1244](https://github.com/sokmo-io/sokmo/issues/1244)).
- With fewer than 60 days left on a public database certificate, the agent asks for renewal.
  It also reports missing or unreadable certificates for PostgreSQL, MySQL and MariaDB, and a new one
  that the program does not use yet. MySQL and MariaDB get back a copy that was lost
  ([#591](https://github.com/sokmo-io/sokmo/issues/591)).
- When a restore was cut off and its database program does not answer, the agent keeps trying to clean up, also
  after seven days. PHP and other database programs can go ahead, and that program can be repaired. Clean-up gets
  15 seconds in total per start, stop or status check. A stop request is kept until the clean-up is done
  ([#582](https://github.com/sokmo-io/sokmo/issues/582)).
- A new database login cannot take the account or database name of another site.
- Builds, database creation and login changes can go ahead when another site has a broken setting
  and the agent can still check who owns each name and port. Reports name the files to check.
  A missed site counts as unchecked after an update or restart
  ([#701](https://github.com/sokmo-io/sokmo/issues/701)).
- The agent starts up to four site checks at once for a minute after updates or 90 seconds after a
  restart. Each site gets two seconds to answer. A later step remembers earlier stops. Regular checks
  can fill in missing results for an hour after the change
  ([#888](https://github.com/sokmo-io/sokmo/issues/888)).
- Slow uploads could interrupt a MariaDB backup. Before a dump, the agent raises the server's write timeout
  to six hours if it is shorter and leaves it raised ([#1222](https://github.com/sokmo-io/sokmo/issues/1222)).
- When storage refuses part 1,001 of a backup, the agent explains the possible limit and suggests
  storage that allows 10,000 parts per upload ([#882](https://github.com/sokmo-io/sokmo/issues/882)).
- If setup stops after writing the memory limit for all sites, the size limit for logs or an agent timer,
  the next run applies the limit or timer schedule without restarting any site ([#666](https://github.com/sokmo-io/sokmo/issues/666)).
- A separate database server can give a new site a name that a closed grant still reserved.
  It first checks that the old database, its copies and its logins are gone
  ([#1212](https://github.com/sokmo-io/sokmo/issues/1212)).
- The panel keeps the name of a database on a separate server when setup stops after creating it or the
  server cannot say whether it was made ([#1205](https://github.com/sokmo-io/sokmo/issues/1205)).
- A damaged record or visitor setting no longer stops the services of other sites from being changed.
  When a change needs the missing information, the agent names the site, the file to check and what is wrong
  with it ([#701](https://github.com/sokmo-io/sokmo/issues/701)).
- A PHP change that was put back after it was cut off is no longer reported as broken because the record of
  another site cannot be read.
- Removing a site checks first whether another site that answers visitors is being removed, before it stops
  anything.
- A backup of MySQL or MariaDB could change a line inside a stored procedure, function, trigger or event. This needed a
  line that ends in `;;` and the text `DEFINER=` with an account near the start of the next one. The agent now leaves
  such a line as it is ([#584](https://github.com/sokmo-io/sokmo/issues/584)).
- When PHP could not reload after a package installation and a second one followed, sites that started between the two
  no longer reload once more. Restart now says when a PHP site was still starting, and a leftover trial is stopped only
  when it is Sokmo's own ([#688](https://github.com/sokmo-io/sokmo/issues/688)).

### 0.21.0 — 2026-12-30

- A database port that was open for a test when the agent was purged is closed again after the next installation
  or update ([#1196](https://github.com/sokmo-io/sokmo/issues/1196)).
- After a purge and a new install of the agent, `php` outside site folders runs the chosen version again
  if it is still supported and installed ([#951](https://github.com/sokmo-io/sokmo/issues/951)).
- For PostgreSQL, `db copies` now includes `logins`, the names of the site’s personal roles that can still sign in.
  A role with `NOLOGIN` stays out of the list ([#901](https://github.com/sokmo-io/sokmo/issues/901)).
- After a deletion stops, the agent can tell the panel whether it has begun removing the site, and whether it
  still knows it ([#900](https://github.com/sokmo-io/sokmo/issues/900)).
- Turning off automatic restarts also cancels the restart that updates planned for the next night. One that a
  person planned stays. While the server looks for updates or installs them, it asks to try again later. The
  agent tells the panel when a restart is planned
  ([#962](https://github.com/sokmo-io/sokmo/issues/962)).
- `visitors apply` puts the old pages back and loads them when it cannot save its own note at the end. Before,
  the new pages stayed although the command failed ([#596](https://github.com/sokmo-io/sokmo/issues/596)).
- After a change that was cut off, `visitors apply` visits the server before it says that the pages work. Before,
  a second try could skip that ([#596](https://github.com/sokmo-io/sokmo/issues/596)).
- A change of the web server that worked no longer counts as failed when only the agent's own marker file cannot
  be removed ([#596](https://github.com/sokmo-io/sokmo/issues/596)).
- When the agent cannot read the status of a job or the lock of dpkg, it no longer takes the server for idle
  ([#1025](https://github.com/sokmo-io/sokmo/issues/1025)).

### 0.20.0 — 2026-12-29

- A package on hold now waits for a person, even when the server installs other packages from the same
  source at night. Other architectures of the same package wait too. The agent names up to 50 packages and
  groups the rest to keep the report small ([#1138](https://github.com/sokmo-io/sokmo/issues/1138)).
- The agent checks which other updates a hold stops. It reports a hold on itself even when nothing waits
  ([#1157](https://github.com/sokmo-io/sokmo/issues/1157)).

### 0.19.0 — 2026-12-28

**A site can have a Redis of its own** ([#49](https://github.com/sokmo-io/sokmo/issues/49)). The jobs `set_redis` and
`remove_redis` do all of it: they install Valkey from Ubuntu, which speaks the language of Redis, with its own service masked before, and give the site a server that only
its own user can reach, without a port. The same request again changes nothing. When it is full, only the cache goes,
and jobs stay. `redis status` says how much it holds and how many jobs wait.

- Laravel Horizon can run in the place of a site's workers. The site then has `horizon` in what the panel sends. It is
  one or the other, never both, and each start looks into the live release: one without Horizon gets a usual worker, so
  no job waits after a roll back. Running jobs end first, also with `fast_termination`. An older agent can still
  read what stands on the server, and gives such a site its usual workers from their next restart on.
- `updates` names the packages of a database that the nightly updates leave alone, also when those updates are off. They
  still count as security fixes ([#770](https://github.com/sokmo-io/sokmo/issues/770)).
- After a restore of MySQL, the reported size also has the tables that are not InnoDB, such as MyISAM
  ([#768](https://github.com/sokmo-io/sokmo/issues/768)).
- `redis status` counts the jobs of each queue. For a site with Horizon it says what runs, with how many processes and
  for which queues. When the panel asks, it also counts the keys that are not of the cache, the queues or Horizon. It
  never names them, and after a second it says "at least". A million keys are no problem.
- A Redis with jobs is not removed. It takes no write between the count of its jobs and its stop, so no job is lost that
  the app got an answer for.
- After a job that was killed, Redis has its old limit again and takes writes.
- `redis status` says `stopped` when systemd says that the Redis of a site does not run. Without that word it only did not
  answer in time.
- `redis status` says when a removal was cut off (`removing`), with the limit that still counts on the server. A
  request with `only_begun` goes on with that removal, and does nothing when there is none. It also ends when somebody
  tried to start that Redis meanwhile, and its settings were gone already.
- Valkey is only installed when all of it comes from Ubuntu's own sources.
- After an update of Valkey the workers of the site end first, then its Redis starts again, and then the workers.
- On Ubuntu 24.04 the agent raises the two packages of Valkey itself once a day, only where Sokmo installed them. The
  automatic updates of Ubuntu leave out where their repairs come.
- After a server lost its power, Redis starts again by itself. The file with its data can end in zeros then, and Valkey does
  not start with them. `redis mend` takes them off before each start.
- The processes of the PHP sites leave free what the Redis of all sites may need.
- A server where nobody asked for a Redis has the same files as before, but for the rule that keeps `needrestart` away
  from it.

- A build on the server can also build a frontend (React, Vue, Svelte). The request names the Node.js version and the
  package manager: npm, pnpm, Yarn or Bun. The agent gets Node.js from nodejs.org, checks its SHA-256, and looks for a newer
  one at most once a day. A version that no build used for 14 days goes. With a lock file it installs exactly what stands
  there, such as with `npm ci`, and the report names that file or says that there is none. Only values whose names begin
  with `VITE_` reach the build script. The packages that a site downloaded are kept for its next build, up to 1,000 MB.
  `node_modules` of the app is not in the release, also not one in a folder such as `frontend/`. A build without a frontend
  is the same as before. The request can also name the oldest release of a major version that will do (`node_from`), and
  then no older one is used that is still on the server ([#1082](https://github.com/sokmo-io/sokmo/issues/1082)).
- **A build with the same packages as the last good one does not install them again** ([#1082](https://github.com/sokmo-io/sokmo/issues/1082)).
  The agent keeps what Composer and npm installed, packed, as it was before any code of the app or of a package ran. The
  next build unpacks it when the lock file, the settings and the versions are the same. With the starter kits a build
  went from 30, 38 and 49 seconds to 15, 22 and 36. Each site keeps at most 250 MB of each kind, and a server short of
  disk keeps nothing. The report and the log say for both kinds whether they were used, or why not (`php_packages`,
  `frontend_packages`). A request with `fresh` uses nothing that is kept. With pnpm, Yarn, Bun or an own install command
  everything is as before.
- **A PHP site has its new release ready before the switch** ([#1108](https://github.com/sokmo-io/sokmo/issues/1108)). After
  a good trial, `site try` asks the PHP that visitors use for the health page of the new release, and lets it compile
  the files that visitors use now. It asks one question at a time, and only while half of the processes are free. When
  that fails, the deploy goes on as before. A site with APCu or `opcache.preload` is not asked. When PHP knew the folder
  from before, it reloads first, and `site try` fails when it cannot.
- New command `unit <id> refresh web` for the end of a deploy: PHP goes on, or it reloads and says why. It reloads when it
  did not get the release first, when it started again, when its settings, files or version changed, when its OPcache has
  too little room, and whenever the agent is not sure. `unit <id> reload web` is as before.
- On a server with 2 GB of memory or less, the build script of a frontend begins with settings that need about a fifth
  less memory and a tenth more time. A value that the app or the build command sets counts more.

### 0.18.0 — 2026-12-27

- A security repair. The internal command that gets the code of a build no longer runs as root, and it takes one address
  and nothing else. Before, whoever held the key of the panel for a server could use it to write files there as root.
  Servers install this version by themselves within a day. To have it at once, run
  `sudo apt-get update && sudo apt-get install --only-upgrade sokmo-agent`.

### 0.17.0 — 2026-12-27

- A new database in PostgreSQL is always in UTF-8. When PostgreSQL itself was made in another encoding, the database gets
  the locale `C.UTF-8`; otherwise it is a copy of `template1`, as before. A restored database has the encoding and locale
  of the site's database, also with a locale of ICU or of PostgreSQL itself. The report of a database names its encoding
  ([#880](https://github.com/sokmo-io/sokmo/issues/880)).
- `php usage` gives the size of the site's `laravel.log` (`log_file`), when the site wrote that file itself. A link in its
  place does not count, and nothing in the file is read ([#856](https://github.com/sokmo-io/sokmo/issues/856)).
- `db copies` lists the databases beside the one of a site: name, size and the job that made each one. It only reads, and it
  goes by the comment that the agent writes on a copy, not by the name. A database whose name looks like a copy but has no
  such comment stands in a list of its own, `unmarked`. Other databases of the site's user are in `others`. It also names
  restores that were cut off (`unfinished`), and says whether one job still works on the database. A restore writes a
  comment of its own on its temporary database and login. Without that comment they are in `others`, also those that an
  older agent left. For MySQL and MariaDB `copies` is null, because they keep no such comment. A site of another owner gets
  an error that says nothing about it.
- `db failures` reads the failed jobs of a site in MySQL or MariaDB, and `db remote` with `failures` those of a site on a
  database server, for a Queue page that shows them by reason. The newest 5,000 come together by error, or each job
  between two numbers has its own row, or it is the error of one job, up to 8,192 characters. An answer has at most
  800 KB of rows and says when some are missing (`more`). It reads with the rights of the site and changes nothing. `db failures`
  works only with `--owner`, so a site never gets the failed jobs of another one that had its number or its name
  ([#946](https://github.com/sokmo-io/sokmo/issues/946)).
- `job clear` removes the temporary database and login that one job left. It compares the owner of the site and the job,
  does nothing while the job or a session of it works, and ends no work of PostgreSQL. It never touches the site's
  database, a finished copy or something without the comment of a restore. The answer is `gone`, `working` or `unproven`.
- `site remove <id> --drop-database` and the command that revokes the access on a database server take the list of the
  copies that a person confirmed, each with its name and its job, at most 1,000. If there is another copy, or the database
  user owns something else, they change nothing and name it. Without the list they change nothing either. An empty list says
  that there is no copy. For PostgreSQL they answer with the names of the databases that they deleted.
  A panel from before this version sends no list, so it cannot delete a site together with its database. It says "Could
  not remove the site on its server", and the site and its database stay. Update Sokmo and press **Retry deletion**.
- The job that removes a copy can name the job that made it, and then it removes no other one.
- needrestart leaves the short services of the agent alone. Before, it could restart `sokmo-changes` in the middle of an
  installation and wait for its end, while that service waited up to an hour for dpkg
  ([#852](https://github.com/sokmo-io/sokmo/issues/852)).
- `updates status` counts Nginx and Caddy from their makers with their release, and a new sokmo-agent by itself. They were
  `other`. `by_hand` marks a fix that the server does not install by itself. The settings that apt has in force decide
  it, so a rule that is switched off does not count. A server that has one of them and lost its source says that the
  source is missing.
- The agent brings the current keys of the sources of Sokmo, Nginx, Caddy and PostgreSQL. It replaces one that is missing,
  that ended or that ends before the built-in one, and reads that source again at once. A file with another valid key, a
  file that it cannot read, and a source that somebody else set up stay as they are.
- `updates status` says when the key of each source ends and whether the agent renews it, and calls a source `renamed`
  when apt refuses it because it changed its name.
- `certificates why` tells for up to 50 names why they have no certificate yet: the authority's word for the problem, its
  text, the last try and the next one, or that Caddy has stopped asking. With Nginx it reads the small
  files that `sokmo-certificates` writes, and with Caddy the last 12 hours of Caddy's own journal. It changes nothing and
  takes no lock. The text is cut to 600 bytes, and links and control characters are taken out.
- `sokmo-agent --owner <public ID> <command>` runs a command that changes a site by its number only when that number belongs
  to the site with this public ID. Otherwise it changes nothing and says that the server has another site under this number.
  It holds for `unit`, `site remove`, `site keys`, `site release`, `site try`, `site command`, `site pg-ca`,
  `site database-ca`, `db create`, `db login` and `protection apply`, and without `--owner` they work as before.
  `site owner <id>` only asks whose the number is.
- `database status` also names MySQL or MariaDB that is only partly installed: `kind`, `version` and `"unfinished": true`. The
  server takes no other program or version before that one is complete. An older panel leaves this entry out. When the
  agent cannot read the packages of the server, the command fails and does not say that nothing is unfinished.
- An installation of MySQL or MariaDB is complete only after its last steps: the nightly updates include it, and PostgreSQL
  and the sites leave it its memory. When the power fails before that, the next try does them. When PostgreSQL refuses its
  new settings, the installation says so and stays open for another try. A restart that PostgreSQL waits for is no reason.
  The last step always asks PostgreSQL to read its settings, because a try that was cut off can have written only the file.
  When the size of the disk cannot be read there, the job names PostgreSQL's settings as the reason and not the packages.
- `database status` looks once at the state of MySQL or MariaDB, so an installation that ends during the answer is in it.
- Caddy waits for up to 30 seconds for an app on a port, and it was 10. That is longer than the 20 seconds in which the old
  release may finish its requests. It tries again every 500 ms, and it was 250. Existing sites get the new file with this
  version. Caddy reloads, and no app restarts.
- Nginx answers the certificate authority on port 443 too, for each site and each name that redirects to it. Existing
  sites get the new file with this version. Nginx reloads, and no app restarts. A file that somebody changed stays as it is
  ([#940](https://github.com/sokmo-io/sokmo/issues/940)).
- `certificates why` says when Cloudflare answered in place of the server, with its status, and when a certificate has
  expired. It needs the `sokmo-certificates` of a server that was set up with this version.
- `build start` builds a release of a Laravel PHP site from the code of one commit, on the site's own server. It runs the
  steps of the workflow file with the same commands: the code, the packages, the scripts of the app, the checks and
  `release.tar.gz`. `build status`, `build stop` and `build log <id> <from>` tell how it goes. One build runs at a time, and
  other jobs of the agent go on beside it. The build goes on when the panel is away.
- A build runs as `sokmo-build`, a user that owns nothing else, and each step is a unit of its own. It sees the code, the
  kept packages of its site, PHP and Composer. It does not see other sites, their `.env`, the agent, other builds or other
  processes. It cannot reach a port or socket of the server, private networks or the address where clouds give out their
  data. Only names are asked at the server's own resolver. The table `inet sokmo_builds` closes that before a step begins.
  It cannot open a port either, so it never takes the one of a site that restarts.
- The user `sokmo-build` has a mark of its own, `/var/lib/sokmo/build-user`, with its number and an identity that is also
  its comment. When the server has one that Sokmo did not make, the build is refused and says so, and removing the package
  leaves that user alone. A new site cannot have this name for its user or its database, also when an older panel asks. A
  site that has it stays as it is, and its server refuses builds with one sentence.
- The unit of a build is `sokmo-build-<id>.service`. Updates of Ubuntu do not restart it, and the list of what an
  update changed does not name it. A site whose name begins the same is still named there.
- After updates the agent also watches the workers of a site whose name begins with `run-`. It took them for work of systemd
  that ends by itself, so nobody heard when such a worker did not come back
  ([#806](https://github.com/sokmo-io/sokmo/issues/806)).
- A build gets the processor and the disk after everything else, and has limits for memory, disk, processes and time. A
  tenth of the disk, between 1 and 5 GB, stays free. When memory or disk gets short, the build ends and no site does. The
  answer says what was missing, with numbers. The copy that the deploy makes of the packed release is counted too, and a
  disk that has room but cannot take more files has an answer of its own.
- The sign-in for private packages is there only while Composer downloads, without scripts and plugins. It is in no
  argument, unit, status or log. The log has no address of the code either.
- A site's own build command is not in the log, because it can hold a password and more people read the log. It says
  "Running your install command" there. A line of the command that the shell repeats is hidden too.
- Code with a path or a link that leads out, with a submodule or files in Git LFS, or that needs Node.js, is refused before
  anything is built.
- After a build, also one that failed, was stopped or was cut off by a restart, its folder is gone. Up to 500 MB of packages
  stay for each site, and go with the site. The packed release moves to its place, so it never takes its room twice.
- The agent gets Composer 2 from getcomposer.org when the first build needs it, and checks it against the published
  SHA-256. It keeps the version from before. A change names the version to have, so asking twice changes nothing more, and
  after a cut the answer says which one is there.
  "Could not get" and "could not save" are two answers. An own Composer of the server is not used and not changed.
- A build looks for a newer Composer 2 once a day and takes it. The look has 30 seconds at most and never stops the build.
  One that failed is tried again after an hour. A version that a change named stays, with `"chosen": true` in the answer,
  until a change asks for the newest one. That change can name the version that a person saw as the newest: the agent then
  takes that one, and never one older than what is there. Each build compares Composer with its SHA-256, fetches a damaged one again, and
  uses the version from before when that fails.
- `site command <id> <release>` runs a command from standard input for a deploy, as the user of the site, with the sandbox
  of its scheduler and for at most 10 minutes.
- `install_database` installs MariaDB 12.3 or 11.8 from deb.mariadb.org, on amd64 and arm64. As with MySQL, the agent carries
  the key and checks its whole fingerprint, one source file has one main version only, and nothing starts before root has no
  open login. MariaDB and MySQL are never on one server: the agent refuses the second one.
- Databases of sites, access from another server, TLS, settings, `database status`, `log mariadb`, updates, the report about a
  site and backups with their tests work with MariaDB as with MySQL. The mark of a site stands in its account as a second way
  in that nobody can use. The agent sends MariaDB the hash of a password and never the password.
- A backup of MariaDB also has the old rows of tables with system versioning. A test reads it with `--sandbox`, so a dump
  cannot start a program or read a file of the server. Copies of a database and a switch to one stay with PostgreSQL.
- MySQL and MariaDB are only installed from the source with the chosen version. When apt could take the package from another
  source on the server, also one with the same version, the job ends with `package_source` and the files of before are back.
- A MySQL or MariaDB that started for the first time is not there for sites and not in `database status` before its last step
  is done. When the server stops in between, `configure` finishes it. It also adds the component of MySQL 9.7 that an older
  agent left out when it was cut off there.
- Where the setup of a server kept an old database from the nightly updates, a MySQL or MariaDB from Sokmo gets them now.
  The rule for its name goes from `51-sokmo-keep-database` when the package is installed, or with `configure`.
- When a change of files fails, the agent brings back every file that it can and names the ones that it could not.
- `updates status` counts what waits for a MySQL or MariaDB from its maker that Sokmo did not install as `other`: the nightly
  updates leave it alone. A security fix of Ubuntu that is older than that version is still counted as one.
- A broken release goes back also when its log has 3306 as a part of an IPv6 address. Only the port counts.
- On Ubuntu 26.04, an AppArmor profile of Ubuntu's own MariaDB stays in the kernel after that package is gone, and the
  maker's MariaDB cannot start with it. The agent takes it out of the kernel before the installation. When its file is still
  there, the agent changes nothing and names it.
- For MySQL and PostgreSQL every file stays byte by byte.
- A stop or a restart of a PHP site no longer waits 30 seconds when it comes at the end of a reload. PHP can lose the
  signal to stop there, so the unit (`ExecStop`) sends it again until PHP is gone, for up to 12 seconds. A request still
  has 10 seconds to finish. Existing sites get the new unit with this version, and neither PHP nor an app restarts. A PHP
  that is stuck and does not react at all now needs about 42 seconds to stop, and it was 30
  ([#917](https://github.com/sokmo-io/sokmo/issues/917)).

### 0.16.0 — 2026-12-25

- `site try <id> <release> <path>` starts a second PHP-FPM for one release of a PHP site, as the user of the site and with
  its limits, and asks the page until it answers `200` three times in a row. Bad answers may go on for 15 seconds. It answers
  with one line of JSON, and says on standard error what the release wrote when it failed. The live PHP-FPM, `current` and the
  web server are not touched, and other sites do not wait. With less than 90 MB of free memory it starts nothing, and when the
  kernel ends the trial for its memory, the answer says that. The next command of the site ends a trial that was cut off, and
  systemd does after 2 minutes. `site diagnose … --trial` reads the log of the trial.
- Reports and backup tests read a site's database with fewer rights.
- The end of a trial leaves an installed service with the same name alone, also when the agent was cut off before.
- `protection apply` lets the web server of a site refuse pages of scanners and, with Nginx, visitors who come too often.
  `protection sums` answers with numbers for each hour, and `protection seen` with the addresses for one site. The
  settings are in `<id>.protection` beside the record of the site, so an older agent still works with the other sites.
  When that file is damaged or missing, the site keeps its working web server file and the agent names it.
- Nginx writes what it refused to a file system of 16 MB in memory, `var-lib-sokmo-refused.mount`. It is there only while
  a site is protected. Nginx also starts without it. `php count` reads the lines every 5 minutes, and keeps 14 days and at
  most 1,000 rows for a site.
- `protection apply` can check files that arrive at a PHP site, and lets files below `/storage` open without scripts. PHP
  loads `<site>-web.php`, which stands beside the pool. The unit of the site calls `php ready` before each start and reload
  to repair that file. When nobody can, the pool goes without it, `protection sums` says `no_file`, and `php count` tries
  again. A file of somebody else with that name stays, and the check does not go on. `php keep` counts what was found before
  the service stops. Units of other sites stay as they are.
- A site can stand behind Cloudflare or behind own proxies. The web server takes the visitor's address from the header only
  when the connection comes from there. `cloudflare apply` puts a newer list of Cloudflare's networks into one file for all
  sites, and refuses an empty, much shorter or too wide one. Sites without the setting keep their files byte by byte.
  The setting is in `<id>.arrival` beside the record of the site, so an older agent can still read every record. When the
  agent lost its note of the list, the web server keeps the list it has, and `version` says `cloudflare_list_lost=true`.
- `update` waits up to 2 minutes for each step while another program works with packages, also when that one fetches the
  package lists. When it fails, it names the step, such as "apt-get update".
- The web service and the workers of a site start with the server only when the site has a release. A site without a first
  deploy no longer fails once a minute after a restart. Existing sites get this without a restart of their app.
- The switch of a server from root knows the units of its sites from before this version, also after it was cut off.
- The log of a new site begins with that site, also when an older one had the same name and user. The agent keeps the time
  in `<id>.began` beside the record of the site. A site from before this version keeps its whole log.
- The trial services of a PHP change have names that no site can have, such as `shop_trial-web.service`. Before, a site
  named `shop-trial` stopped every change of PHP extensions on `shop`. When systemd does not start a trial, the job says
  `trial_not_started` and names no extension.
- `unit` waits for systemd with a lock of its one site, `/run/sokmo-site-<id>.lock`. Commands of other sites go on.
  Commands that change the same site wait as before; `is-active` answers at once. `site apply` and `site remove` still hold
  up the other sites while a worker finishes. A PHP site that was busy when the memory was shared between the PHP sites
  or did not reload gets its new pool from the next `php count`, also after the agent was cut off right after a PHP site
  came or went. `configure` leaves a busy site out and names it in its report, and the panel runs it again.
- `php count` leaves out a record that it cannot read, and names it in its log. The requests file of such a site is emptied
  when it is larger than 4 MB. A purge of the package takes the line for this file out of the pools that Sokmo made, and
  the next agent puts it back. When a running PHP does not reload, still starts after 10 seconds, or systemd does not say
  whether it runs, the purge ends with an error and names it. Purge again after its restart.
- The removal of a site stops a trial service only when the agent began that trial.
- `updates restart` changes nothing while apt or dpkg works, and says so. When dpkg works for more than an hour,
  `updates refresh` reloads nothing, and `updates look` does it later. Both also reload the PHP sites that started or
  reloaded while dpkg worked. A second apt hook notes in `/run/sokmo-dpkg-began` when that began. A site that still starts
  or does not reload gets another try at the next look.
- When an installation begins during `updates restart`, it stops before the next site or service and says so. It waits at
  most 20 seconds for another restart or a refresh, and then says that this one still goes on.
- A new limit for background work leaves the web part of a PHP site alone, also when its pool still has to follow the number
  of PHP sites.
- An update of packages no longer starts a worker that somebody stopped at that moment.
- `site look` and `site diagnose` read the options `host` and `port` of a PostgreSQL address, so they try the socket when the
  app uses it. When PostgreSQL does not let the Linux user of the app in there, `site look` says `refused_password`.
- A release that looks for the socket of PostgreSQL at a wrong place goes back. A line about a missing socket is a problem of
  the server only when it names the server's own one, and PostgreSQL does not answer the agent.

### 0.15.0 — 2026-12-25
- An update of the agent no longer fails on Ubuntu 24.04 when nobody has connected with SSH since the server started.
- A change that takes a lasting PHP extension away asks Composer first whether the live release needs it. If so, nothing is
  changed. Xdebug and PCOV still end without a question.
- A refusal because of a PostgreSQL role that belongs to somebody else names the role.
- `site remove --drop-database` deletes the database as its last step. When a step before it fails, the database is closed
  and still there, so the next try can keep it.
- `db remote`: a grant that fails after it made the database says that the database is there.
- After an installation of MySQL that was cut off, the next try deletes only the files that MySQL makes by itself. Any other
  file, also in the folders of MySQL, stops it before anything is deleted, and `in_the_way` in the status of the job names
  it. A name that is only like one of MySQL, such as `general_log_backup.CSV`, and a link stop it too. Nothing is ever
  deleted through a link.
- A question about a database in PostgreSQL ends after 3 seconds when a table is locked, and after 12 seconds in any case.
  On a database server it takes no lock, so no other command waits for it. One that PostgreSQL never answers ends after 14
  seconds. The sizes of the databases wait 15 seconds for each program.
- It makes `/etc/systemd/journald.conf.d` when the server has no such folder. Before, the limit for the journal was missing
  on a server that the panel did not set up, and `tuning status` said "journald: No such file or directory".
- PostgreSQL and MySQL wait for a restart when they do not listen on an address that sites use and that the server has.
  `version` names it as `database_unreachable=mysql 10.0.0.5`. On a database server, PostgreSQL starts after the network, as
  MySQL does.
- The redirect between `www` and the bare domain carries `Cache-Control: no-cache`, in Caddy and in Nginx. The update writes
  it into the files of all sites, also into those of agent 0.4.0.
- `updates restart` leaves MariaDB alone, and `updates status` names it as a database, with the kind `mysql` and its unit.
  Only an old MySQL is a reason for `database restart mysql`.
- `configure` saves the report "The settings of this version are not finished." before it begins, and the real one at the
  end. `tuning status` says the same about a report of another version. `version` has a new line `package_unfinished`,
  which is `true`, `false` or `unknown`.
- `db remote`: a grant that fails for a site with working access closes nothing, and it sets the new password last. A grant
  for a site that is being closed finishes that first. Before it trusts a public address, the agent asks PostgreSQL whether
  its files have it, and it reloads PostgreSQL whenever the address waits for a restart. It also puts
  back the addresses of other sites that are gone from the files.
- After a crash systemd starts Caddy, Nginx and PostgreSQL again: after 2 seconds, then after longer pauses. A web server
  goes on once a minute, PostgreSQL and MySQL end after about five tries. `configure` writes the rule and restarts nothing.
  It gives MySQL no new tries, unless it repaired one of its files. A rule that was written and never loaded, after a
  cut-off, is loaded by the next `configure`: the mark for that is `/var/lib/sokmo/systemd-loading`.
- When the memory is full and Linux ends one connection of PostgreSQL, the others are back in about a second. Before,
  systemd then stopped the whole program, and PostgreSQL 18 hung in that stop until somebody killed it.
- `database start` no longer waits for the next try of systemd, and says at once when a start failed.
- Before it changes a file of the web server, the agent leaves a mark in `/var/lib/sokmo/web-server-loading`, and takes it
  away once the web server has loaded the files. `apply` and `configure` also load a file that is right on the disk and was
  never loaded, and the PHP pool of a site the same way. Without the mark, a second run sends no reload.
- `configure` asks whether each timer of the agent is enabled and active, and turns on what is not. Before, it did so only
  in the run that wrote the file. When all is on, it changes nothing.
- The three TLS settings of PostgreSQL are in `conf.d/90-sokmo-tls.conf`. Settings that an older agent saved with
  `ALTER SYSTEM` stay; other values there are taken out. The file first gets the values of now, so PostgreSQL has a
  certificate with its key at every moment, and TLS stays on. The agent stops when a later file wants another certificate.
  `postgres restart` refuses when certificate and key differ, and when the key has a password.
- The record of a site has the new files beside the old ones while they are written, so a site that was cut off between the
  two takes the next change. When the last write fails, the old files go back and the web server reads them again. Only in
  that time, an older agent cannot read the record.
- A switch of databases has no result before PostgreSQL says whether it happened, and is not tried again before that. While
  a session still works on it, there is no answer yet. The settings of the database are copied, and do not count for the
  switch itself. A switch that never began is a failure at once, so other jobs do not wait. A result that comes late is
  kept for 7 days from then.
- Every answer is printed over several lines, so the panel can read the ones about hundreds of PHP sites. A panel from
  before reads them too.
- `site diagnose` asks PostgreSQL only about a site that has its data there, on the same server. It counts the clients of
  PostgreSQL without its own processes and without this question, and says how many connections are reserved.
- `site answer` asks the app of a site for its health page on the server itself, and prints the status. It waits 10 seconds,
  like the panel does, and also asks a PHP site that sleeps.
- The migrations of a PHP site no longer read the cached settings of the live release, only its `.env`.
- `site diagnose` also finds `PHP Parse error` in the log of an app, and errors as JSON with a level such as `Error`.
- `php usage` counts failures from new values on, on the day they happened, and says since when, and up to when it could
  read the log.
- One address can have at most 10 open sign-ins over SSH, and the server takes 30 before it turns new ones away. So one
  machine that guesses passwords can no longer keep Sokmo out.
- `security look` answers with facts about the security of the server, for the panel to judge. It only reads, and sends no
  key, no password hash, no line of `.env` and no command line.
- `database answers` says for each database program whether it takes connections, without a password and without a line in a
  log. `database start <program>` starts one that does not, and gives the last lines of its log when it stays silent.
- After packages changed or the server started again, it asks each site once on its own socket or port, and notes which ones
  answered before and no longer do, which packages came from which version to which, and which services did not come back.
  When the web server does not run, no site counts as answering. Updates that come in many steps are one record, but the
  step after which something stopped is a record of its own. `updates status` gives the last 20 of these records.
- `sokmo-changes.timer` does this 2 minutes after a start of the server, and every 15 minutes notes which sites answer. A
  site that was down, is being deployed or is being changed does not count.

- A new job installs MySQL 9.7 or 8.4 from repo.mysql.com, beside PostgreSQL or without it.
  It listens on the server itself only, from its first start on. Only root of the server is its root, over the socket.
- The job refuses before it changes anything: another MySQL or MariaDB, a processor without packages, too little memory or too
  little disk. After a cut at any point the same job goes on, and until it is done MySQL cannot start.
- The settings of MySQL follow the memory of the server. With PostgreSQL beside it, both and the PHP sites take less. A new
  agent changes them without a restart. When one is needed, it says so and `database restart mysql` does it.
- `database status` lists PostgreSQL and MySQL: version, whether it runs, memory and connections. One that is down or hangs
  does not hide the other.
- Small updates of MySQL install by themselves. The next main version never does. `updates status` counts them.
- `log mysql` reads the log of MySQL. Passwords in a statement are taken out before a line leaves the server.
- Sites can reach port 3306 only on a server where Sokmo installed MySQL, and never 33060. No new site can take one of them.
- It makes the database of a site in MySQL too: `db create`, `db status`, `db queue`, `db remote` and the removal of a site take
  the kind. A request without one is for PostgreSQL. A database or a login that Sokmo did not make for that site is never taken.
- Backups of a database in MySQL, and tests of them, each with an account of its own that can reach nothing else.
- On a database server, MySQL listens on one more address for sites elsewhere, with a firewall rule for each app server, and with
  TLS where the address is public. It starts also when the server lost one of these addresses. MySQL asks no name server who
  connects.
- `db remote` can open the port of PostgreSQL or MySQL for one app server to test the way, without a login, and closes it by itself
  after 10 minutes if nobody does.
- `db remote` can also prove that two servers share a private network: the database server hands a word to one address, once.
- A new question tells where a site that is down stops: whether the web server and the app run, what the app answers on its own
  socket or port, whether the app's login gets into its database, and the newest error of its log with how often it came. It only
  reads and starts nothing. No password leaves the server, and it is never in a command line.
- A new job restores a backup into a new database. It reads the file from storage with a signed link, goes on after a lost
  connection, and gets the key of that one file, never the team's key.
- It restores through a temporary login that has only the rights of the site's role. The new database counts as ready only
  when the end of the file is confirmed, every table is there and every row is counted.
- It looks for a newer PostgreSQL, missing extensions and free disk before it begins, and watches the disk while it works. A
  backup from a newer PostgreSQL is never called damaged.
- Two more jobs change the names of the site's database and a copy in one transaction, and remove a copy. They touch only
  databases that a restore made for the same site.
- A restore that is stopped, killed or cut off by a server restart removes what it made, also when PostgreSQL is still making
  the new database at that moment.
- `site apply` can give a site another database name as long as it has no database on the server. Its account and its files
  stay as they are.
- A switch to a restored database that is cut off closes no more connections to the site's database afterwards.
- Deleting a site with its database also deletes its copies.
- PostgreSQL 15 and 16 are supported.
- A queue worker that ended on purpose starts again after a second: after its hour, after `queue:restart`, or when it held
  too much memory after a job. Before, systemd counted each end like a crash, and a healthy worker was soon away for a minute
  each time. One that crashes, or cannot reach its database, still waits longer each time.
- A new database server uses the settings of Sokmo at once: PostgreSQL restarts at the end of the set-up when it has no
  database yet and nobody is connected. Before, it kept small default values until somebody pressed "Restart PostgreSQL".
- When `db create` sets the password of a site's database, the statement never gets into the log of PostgreSQL, also when it is
  slow or fails. It could before, when it took more than half a second. Database servers already worked this way.
- PHP sites share the memory of the server: up to a number that follows it, the processes of each always run, and with more
  they start with a visitor. When a site comes or goes, the others follow with a reload, which loses no request.
- The job that changes the PHP version also changes six values of a site: memory, processes, when they run, uploads, time and
  form fields. A second PHP-FPM with the new values must answer the health page first. Then PHP restarts
  behind its socket, which loses no request, and the old values come back when the site does not answer.
- The same job keeps web pages from starting programs, sets the most memory that a request may ask for (PHP 8.5 or later), and
  changes eight more values from a fixed list. Each has a range, and nothing else gets into a file.
- The same job sets the most memory for one job of a worker or one scheduled command of a site, from 128 MB to 4 GB. It restarts
  only the workers. What a job or the scheduler starts gets the limit too, and web pages and the terminal never do.
- The same job adds PHP extensions to one site, from a fixed list, for its web pages, workers, scheduler and terminal. Other
  sites do not get them. In the trial PHP must also say that it loaded each one, because it starts without a broken one.
- Another PHP version brings the extensions of a site along. When the server cannot install one for that version, the change is
  refused before anything starts, with its name.
- Xdebug and PCOV need a time, from 5 minutes to 24 hours. The agent turns them off when it is over, also after a restart of
  the server and without the panel.
- The same job tries extensions again that PHP does not load: it installs their newest packages over the old ones, away from
  the running site, and turns them on after a trial. When the health page failed before, it may answer the same afterwards,
  and the job says so. It never may answer worse.
- More time for Xdebug and PCOV restarts nothing.
- A package that the agent installed for an extension goes when no site uses it any more. One that a person installed stays.
- `php status` also has the extensions of each version, installed and available, and those of each site.
- PHP keeps up to 256 MB of an app's code ready, and does not look for changed files at each visit. The size counts from
  the next restart of the site.
- Caddy no longer sends a request again when the app broke off its answer in the middle. It still waits up to 10 seconds
  for an app that restarts.
- Everything about Caddy is behind one interface, so that other web servers can follow. A site
  for a web server that the server does not run is refused.
- `php usage` says what the PHP of each site used in the last 7 days, and which limits requests ran into. PHP-FPM writes one
  short line for each request to memory, without an address or a name, and every 5 minutes the agent turns them into a few
  numbers for the day.
- When a job is killed while it writes a file, nothing stays behind: the half file has the name of the real one in its name, and
  goes with the next write or with the site.
- It can run sites on a server with Nginx: the site's file, a check of the whole configuration before each reload, and
  for an app on a port two units where visitors wait while it restarts. Nothing changes on servers with Caddy.
- `log <name> <lines>` prints or follows a log of the server itself: its web server, PostgreSQL, Ubuntu or the agent. The
  names are fixed, and so is what each of them reads.
- PostgreSQL also writes its log to the journal, where the panel reads it. Its files in `/var/log/postgresql` stay.
- `journal <site> <kind> <lines> follow [cursor]` follows a site's log for the panel. It says when the cursor is no longer
  in the journal, and ends when its connection ends, when nobody reads it, and after 30 minutes in any case.
- `db login <site> add` and `remove`, and the same through `db remote`, make and remove a login for a person or a tool in the
  database of a site: at most five, with three connections each. They have rights of their own and are no member of the
  site's role. They go with the site's access to its database, and stay when a restored copy takes its place.
- `db remote` on a database server reads the queue of a Laravel PHP site too, whose tables have other columns.
- A server restart during a change of the PHP version is reported as a change that was cut off. It said that going back
  did not work, although the site was back on its old version after the restart.
- Work with PHP packages waits for Ubuntu's own updates, as it was meant to. The agent did not know two of apt's messages
  for this and gave up after 10 seconds.
- `optimize` in a release that serves visitors no longer deletes the caches first. Laravel does, and a request in that
  moment got an error. The new files take the places of the old ones when they are ready, and stay away when it fails.
- A job that installs or removes PHP passes on what apt and dpkg print while they work. Only lines of a known shape leave the
  server: packages, sums and errors, at most 100 short lines, without what a package's own script prints.
- `visitors apply` sets what people get who come to the server but not to a site, and tries it before it counts.

### 0.14.0 — not published, part of 0.15.0

- A new job changes the PHP version of a live Laravel site. It installs the version when it is missing, checks the live
  release for it, and names the PHP extensions that are missing. The panel does not offer it yet.
- Before the site is touched, a second PHP-FPM with the new version must answer the health page. Then the site changes,
  must answer three times, and its workers restart. If anything fails, the old version comes back.
- A change that was killed halfway is put back by the end of the job, the next command for the site, or
  `sokmo-php-repair.service` when the server starts. `php repair` does it by hand.
- During a change, a deploy, rollback, restart, new settings or removal of the same site is refused with the reason.
  Other sites go on. A change is refused while a deploy or rollback of the site runs.
- The job says how many processes of the site still run on the old version afterwards.
- The release check names missing extensions also when the release needs a newer PHP.
- `site apply` still refuses another PHP version for a site, and now says that a job changes it.
- `php` in a terminal, a script, cron or `sudo` is the version of the site whose folder it runs in, also `./artisan`
  and `composer`, and also when one Linux user has several sites. It follows a change of version and an undone one.
- Everywhere else `php` is the version chosen for the server with `php terminal <version>`. Until someone chooses, it is
  what `php` was before. Installing another version no longer changes it. The chosen version cannot be removed while
  there is another one.
- `php8.4` and the other full names work as before, and a `php` that someone put on the server stays the one that runs.
- `php status` also has the version in the terminal, the one most sites use, a `php` that is not Sokmo's, and the
  settings that are not the same on the web and in the terminal, such as the memory limit.
- Purging the package also removes `sokmo-php-repair.service`, and gives `php` back to Debian's own choice.
- A command that is killed while it writes a site's record leaves a copy behind. The agent now removes such copies, and one
  no longer keeps an unused PHP version from being removed.
- Removing a site while its scheduler runs no longer leaves a failed unit in `systemctl list-units`.

### 0.13.0 — not published, part of 0.15.0

- `site apply` also sets up Laravel PHP sites, each on its own PHP version: PHP-FPM in the same sandbox as other sites,
  a socket that only Caddy can open, workers and the scheduler. The panel does not offer PHP sites yet.
- Caddy serves only `public/` and `storage/app/public` of a PHP site. PHP files by name and dotfiles always answer 404,
  and an app cannot make links that lead out of `public/`.
- Visitors wait during a restart of a PHP site, and no request is lost. Stopping it also stops its socket.
- `site apply` refuses a PHP version that is not installed. A version cannot be removed while a site is being applied.
- `site release` runs one of five fixed tasks in a release of a PHP site: check the PHP version and its extensions,
  migrate, `optimize`, `storage:link` or `schedule:interrupt`. Each runs as the site's user, in the sandbox of the
  site's scheduler, one at a time. Only `storage:link` may make links.
- `unit <id> reload web` gives a PHP site new processes without losing a request. `restart environment` does the same
  for its web server.
- Installing a PHP version also installs Ubuntu's `acl` package.
- `site apply` takes `redirects`: other domains of a site that send visitors to its main domain with a 301, keeping the
  path and query. Browsers ask again each time, so a site can go back to its old domain. They count towards the 20 other
  domains of a site, and no other site can have them.

- `updates status` says which updates wait, by origin, when each package source was last read without an error, and
  what still runs files that an update replaced. It changes nothing.
- `sokmo-updates.timer` looks every 3 hours, at a minute that stays the same on one server. A look waits for apt's own
  daily work and installs nothing.
- After every update, PHP sites that use any replaced file under `/usr`, such as OpenSSL, are reloaded, and their
  workers restarted. Before, only PHP's own files and `libpcre2` counted. The hook moved from `54sokmo-php` to
  `55sokmo-updates`; the older one works until PHP is installed again.
- `updates restart` also restarts other services on old files. It never touches PostgreSQL, a Rust or Go site, or
  services that must wait for a restart of the server.
- `postgres restart` also works when PostgreSQL runs replaced files.
- `php refresh` still works and is now `updates refresh`.
- Purging the package also removes the timer and the hook.
- The files of Rust and Go sites did not change.

### 0.12.0 — 2026-12-22

- New kind of job: `back_up` dumps a site's database, encrypts it for the team's public key and sends it to storage in
  parts, with URLs the panel signed for this one upload. Nothing is written to the disk, and the server gets no storage key.
- A part that fails is sent again up to four times. When storage refuses a part, the job ends at once.
- `job start` accepts a request of up to 1 MiB. A job's status also says the PostgreSQL version.
- Two more kinds of job install and remove a PHP version: 8.3, 8.4, 8.5 or 8.6, beside each other, on Ubuntu 24.04
  and 26.04. The packages come from packages.sury.org. The agent carries that source's key, and an apt pin lets in
  only PHP and the `libpcre2` it needs. The packages' own FPM service never starts. An install that was cut off can
  run again, a stop waits until dpkg is done, and a version that something uses is not removed.
- `php status` lists the installed versions, the sites on each and whether one is in use.
- unattended-upgrades keeps PHP current. After each update, `php refresh` reloads sites and restarts workers that
  still run replaced files. Nothing about PHP is set up until the first install.
- A job whose dump or package program the kernel ended for memory now says so, and no longer that the program failed.

### 0.11.0 — not published, part of 0.12.0

- `job start`, `job status <id>` and `job stop <id>` run work that goes on when the panel or its connection goes
  away. The first kind measures a dump of a site's database: it keeps nothing and reports the time and size.
- An ID runs once, a server runs one job at a time, and systemd holds each job to its limits of time, memory and
  file size. The state files hold only numbers and fixed words, and are removed after 7 days.
- needrestart leaves running jobs alone.

### 0.10.0 — 2026-12-22

- `unit <id> restart environment` restarts the registered web service, worker instances and scheduler
  timer together. The scheduler runs on its next tick to avoid running scheduled tasks twice.

### 0.9.0 — 2026-12-21

- `site remove <id>` deletes the full site directory. The last site using a Unix account also
  removes the user, private group and home. Other sites sharing that account keep their files and access.
- Removal can resume after an interruption. Use `--drop-database` to delete the owned local
  PostgreSQL database and role. By default the database stays and the role cannot log in.

### 0.8.3 — 2026-12-21

- Site accounts can initiate loopback TCP connections only to their own sites, PostgreSQL and DNS.
  Sites sharing one Unix account share the same ports. Caddy can still proxy to every site.
- Configure, site changes and removal refresh the persistent nftables guard.

### 0.8.2 — 2026-12-21

- Public grants issue a PostgreSQL server certificate from a per-server CA. Configure renews it
  with fewer than 90 days remaining and reloads PostgreSQL.
- App servers install the CA as the site user in `shared/pg-ca.pem` for `sslmode=verify-full`.

### 0.8.1 — 2026-12-21

- Developers can tunnel through the app server to a site's database server. Each SSH key permits only the
  PostgreSQL destinations granted to it on port 5432, including when sites share a Unix account.
- The agent checks each user's forwarding rules before reloading SSH and closes sessions when access narrows.

### 0.8.0 — 2026-12-21

- Added `db remote` (grant, revoke, status, sizes) so a site's database can live on a database server. Requests
  arrive as JSON on stdin; passwords never appear in argv or the PostgreSQL log.
- A grant allows exactly one app server address: a `ufw` rule for port 5432 and one line in a Sokmo block of
  `pg_hba.conf` (`scram-sha-256`; `hostssl` when the route is public). The rule goes when the last grant for that
  address is revoked. Pre-existing roles are never adopted.
- App-only servers can host sites; the 0.7.5 refusal is gone.

### 0.7.5 — 2026-12-21

- Servers have a role (App + database, App only, Database only), stored in `/var/lib/sokmo/role.json` and kept
  across upgrades. Tuning skips services a role does not have.
- Site operations are refused on servers without a local database.

### 0.7.4 — 2026-12-21

- `journal` reads by cursor and prints JSON, for live logs. Cursors are validated (letters, digits, `=` and `;`,
  at most 512 characters).

### 0.7.3 — 2026-12-21

- Developer SSH for sites allows local forwarding to the site's PostgreSQL (`127.0.0.1:5432`) only: no remote
  forwarding, no listeners, no socket forwarding.

### 0.7.2 — 2026-12-21

- Ubuntu 26.04 LTS: OpenSSH 10 (`prohibit-password`) and sudo-rs.

### 0.7.1 — 2026-12-21

- Site accounts and developer SSH shells cannot reach the cloud metadata service (nftables).

### 0.7.0 — 2026-12-21

- Friendly site user names, and sites that share a user on the same server.

### 0.6.0 — 2026-12-20

- `site diagnose` tells server problems (out of memory, a full disk, PostgreSQL out of connections, crashes) from
  app problems, so a deploy rolls back only when the app is the cause.

### 0.5.1 — 2026-12-20

- Root SSH login stays key-only.

### 0.5.0 — 2026-12-20

- Server tuning on install and every upgrade: PostgreSQL memory, connections and WAL, `pg_stat_statements`, swap,
  Caddy timeouts, SSH limits, journal size, a systemd timer for each site's scheduler, and opt-in unattended
  reboots. Failures are reported per step and retried.

### 0.4.0 — 2026-12-20

- First release as `sokmo-agent`: the panel logs in as `sokmo`, and root work goes through this program
  (`version`, `configure`, `update`, `site apply`/`remove`/`keys`, `unit`, `journal`, `db create`).
