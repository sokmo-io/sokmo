# 0037: MariaDB beside PostgreSQL and MySQL

Accepted, 2026-12-25 ([#50](https://github.com/sokmo-io/sokmo/issues/50)). How it works on the server: [architecture](../architecture.md#mariadb-on-a-server).

## The choice

A site can have its database in **MariaDB**, on its own server or on a database server beside it. Versions 12.3 (suggested) and 11.8, from MariaDB's own packages. It needs sokmo-agent 0.17.0, on the server of the site and on the one of the database. An older agent gets one sentence, and nothing is saved or installed.

**One server has MySQL or MariaDB, not both.** They use the same folder, the same port and the same names of files, and their packages remove each other. The card of the other one is off and says which one is there.

**What the files of the app name comes first**, for example `DB_CONNECTION=mariadb` or `mariadb` in a compose file. If the app does not say, the usual suggestion is MySQL for PHP and PostgreSQL for Rust and Go.

**Before the first memory reading**, a second program might need more memory than the server has. If the app names no database, the new site form suggests a program already running on the chosen database server that the app can use. You can still choose another available program ([#1137](https://github.com/sokmo-io/sokmo/issues/1137)).

**On the server that runs the panel**, PostgreSQL runs already, and memory is often short. If the app names no database, the form suggests PostgreSQL there, also after the first memory reading. You can still choose another one.

An agent of an AI client has no form in front of it. So for an app that does not say, the tool asks and creates nothing: it never has a program installed that nobody named.

**Laravel on PHP needs version 11.** Older versions have no driver with the name `mariadb`, and Sokmo writes that name into the `.env`. The card is off for them and says so. A locked version counts, or else the lower end of what `composer.json` asks for; with several ranges it is the newest one. With only an upper end it is the newest version below that, so `<11.0` is Laravel 10. When none of these is there, such as with `*`, Sokmo does not guess and says nothing. `create_site` reads the repository for this, also when the call gives everything else. If GitHub does not answer, the site is made and the answer says that nobody checked.

**The driver of Laravel for Rust fits both.** An app that is built with `database-mysql` can use MySQL or MariaDB, so its address or its compose file decides.

**A choice stays until its end is known.** When Sokmo loses a server during an installation, only the same program and version can be tried again. Sokmo asks the server every few minutes, and takes over what it finds there. A new try first asks how the lost one ended, and sends nothing before the server has said it. After a failure the choice stays too, until the server has said what is left. When the record of the job is damaged and the job no longer runs, what the server has decides. Any other answer without a record is only silence. The version that the server names is the one that a new try installs, and a reason that the job gave stays. An installation that ended halfway binds the server until it is complete, because its packages and data are there: the agent names it, and the panel offers only that one. PostgreSQL has to read its smaller share before that. Who sets `shared_buffers` or `shared_preload_libraries` in a later file of PostgreSQL has decided that for themselves, and the installation is complete all the same. Two servers that wait for their connection keep the choice of their database in the same way. When Sokmo does not know the agent of the app server yet, it asks before it connects them: unknown is not good enough.

## MariaDB is not MySQL with another name

The panel keeps them as two kinds everywhere: in its tables, in every request to the agent, on each backup and in every sentence. The two went separate ways, and what is right for one can be wrong for the other:

- A backup of one is never read by the other. `mysqldump` and `mariadb-dump` write different things.
- MariaDB has no comment on an account, so the mark that says whose it is stands in another place.
- Their versions say nothing about each other: 12.3 is not newer than 9.7.

An older agent does not know the word, and refuses the request. That is why the panel asks for the version first.

## Turned down

- **Ubuntu's own MariaDB.** Its version belongs to the release of Ubuntu: 10.11 on 24.04 and 11.8 on 26.04. Two servers of one app could then have different ones.
- **MariaDB as the suggestion for PHP.** Laravel's own guide begins with SQLite, and most apps that name a server name MySQL. Who wants MariaDB says so in the app, or with one press.
- **A switch from MySQL to MariaDB on a server.** Their files do not fit each other. The way is a backup, a new server and a restore, and a restore into MySQL or MariaDB is not built yet.

## Not yet

Restores from the panel, own logins for people, and the direct way of the page Tuning stay with PostgreSQL. The pages say so by name.
