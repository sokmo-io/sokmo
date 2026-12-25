# 0035: The page Tuning, and the direct way to PostgreSQL for sites that exist

2026-12-25. For [#467](https://github.com/sokmo-io/sokmo/issues/467), steps 2 and 3.

**Decision.** Each server has the page **Tuning**. It says what can be better, for which sites, and what a press does. The first value on it is the way to the database: sites that reach PostgreSQL on their own server over the network get the socket, as new sites do. One press changes them, one site after the other. One press later brings the old addresses back.

**Why.** Laravel for PHP connects again for every page. Over the network each connection starts with TLS and a password. A short page of a test shop needed 74 ms of processor time that way and 51 ms over the socket (medians on a server with 4 GB). The measured plan also turned parallel queries off, but the gain is not from there: over the socket, the same page needed 46 ms without them and 44 ms with them (three rounds each, on one core). The page shows these numbers with the words "of a test shop, not of this server". Nobody measured the person's own server, so there is no number about it.

## Which sites

**Only an address that Sokmo wrote itself is changed.** The rule is a comparison and no guess: `DATABASE_URL` has to be letter for letter what Sokmo writes, with the site's own login, its own database and a password of the form that Sokmo makes. The change adds or removes one option at the end of that line. No other line is touched.

A site stays as it is, and the page says why, when

- the address has another form or options, or stands there twice
- `DB_HOST` and the like have a value, or `DB_URL` of a PHP site is not made from `DATABASE_URL`: then nobody knows which one the app uses
- another line is made from the address, also through `DB_URL` on a PHP site, because it would change with it
- the database is on another server, or is MySQL, MariaDB or SQLite
- the site is not deployed, does not answer, has settings that are not in use yet, or something else runs on it
- the last deploy could not restart it, so it still runs an older release: a restart would start one that has not worked yet

A site whose new address is saved but not in use yet does not count as direct.

The way back asks the same questions. A press changes only the sites that the page showed for it: one that became certain since then waits for the next press, and one that is not certain any more is named. An agent has no page, so the answer of the tool names the sites.

Turned down: reading any address with a parser and writing it again. It would change what a person wrote on purpose, such as an order of options.

## One site

1. Look at the site again. What changed since the press leaves it out, by name.
2. Before anything is written: the app answers with 200 on its own server and at its public address, and PostgreSQL lets the site's Linux user in over the socket. On the way back the password is tried at 127.0.0.1, because over the socket nobody noticed a wrong one.
3. Write `.env`, but only over the one that the panel has. The server compares hashes while it holds the lock of the file, so no value stands in a command or a log. Only an `APP_KEY` that one side does not have, or one pair of quotes around it, makes no difference. A file that somebody changed on the server stays, and the site is left out. PHP sites write their configuration cache, then reload the web pages and restart the workers. Rust and Go sites restart.
4. The app has to answer on its own server, then at its public address, as after a deploy. An agent before 0.15.0 cannot ask the app. Then the public address is enough only when the domain clearly leads to this server, and any other site is left out before the change. `migrate:status` has to work too when it worked before. That command opens the database, which `/up` of Laravel does not do. It reads the cache that was written a moment ago, so it goes the new way. Go apps have no such command.
5. Only now the panel saves the new address.

**Until step 5 the panel has the old address, and that is the way back.** Whatever goes wrong, also when the panel itself stops, what the panel has is written to the server again. A [new database password](../architecture.md#a-new-database-password) works the same way. The ordinary update of an environment does not: it saves first and does not go back.

**No answer is not a "no".** A connection that breaks says nothing about the restart. On the way there, Sokmo then goes back. On the way back, the page says that the old address is not back yet, and Sokmo writes and restarts again until the server says that the app restarted. A lost restart can still run, and the server refuses a second one beside it. So a "no" on the way back counts only when no answer was lost in the 6 minutes before, the longest time that a restart may take. Before anything is written, no answer means that the site waits for its turn.

**On the way back, only the old and the new `.env` of the change are replaced.** When the server has a third one, nobody knows what is right. Sokmo leaves it alone, ends the run and tells the team.

**One failure ends the run.** The sites before it keep the new way, the rest is not touched. A reason that stops one site can be the same for all.

## When something is in the way

- **The panel stops.** A run says every 10 seconds that it is alive, also in the middle of a restart that waits minutes for a worker's job. After 45 seconds of silence the minute's check takes over, and the site that was in work gets its old address back. A mark is saved just before the first write: a worker that stopped earlier has changed nothing, so the next one begins again with the look. A worker asks whether the run is still its own directly before each change on a server. What is left over: one that freezes for more than 45 seconds exactly between that question and its command can still send this one command late.
- **The server does not answer.** The site is free meanwhile, and Sokmo tries again each minute. After an hour the run ends and the sites that are left keep their address. A site that may have either address is never given up, and the team hears once that it waits. Until then its settings, its database password, a main domain that changes `APP_URL` and the switch to a restored database are refused with the reason: the way back would bring them into use as well. Deploys go on, and the site can be removed. When such a deploy could not restart the app, the way back waits for one that works, because its restart would start that release.
- **A site is removed in the middle of its change.** The run stops there, because nobody knows how it would have ended.
- **The Diary** says that the old address is back only when the server confirmed the restart with it.
- **Two people press.** The database allows one open run for each server.
- **Somebody changes a site after it.** "Go back" then leaves it alone and names it.

A run keeps names, states and reasons. It keeps no address and no password, because the option alone makes the difference.

## The other values

Memory, PHP processes, the PHP code cache and database connections were right already: the agent and the PHP settings follow the size of the server. The page shows them from the same functions. A value that is not known, such as on a server without the agent or with a tuning error, is left out. So are memory and connections while PostgreSQL waits for a restart, because it still runs with the old ones. A server with only databases keeps the page with one sentence, because its address and the tool of the agents exist for every server.

Who may press: owners and admins, as for the other settings of a server. It needs sokmo-agent 0.10.0, and PHP sites need 0.13.0 anyway.
