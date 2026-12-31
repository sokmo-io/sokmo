# 0039: A copy of the panel

Accepted, 2026-12-26 ([#35](https://github.com/sokmo-io/sokmo/issues/35)). How to use it: [Sokmo itself](../backups.md#sokmo-itself).

## The choice

**Two halves, kept apart.** Every night the panel sends a copy of its own database to the storage of its first team. The owner keeps a recovery file. The bucket never gets the file or a part of it. The file names the bucket and never holds the access key. Whoever finds one half has nothing.

**The panel has a key of its own.** The copy holds the secrets of every team. A team's key opens the backups of one team, and it is in the hands of that team's owner.

**The file has the app key too.** The secrets in the database are encrypted with it. Without it the copy opens, and the way to every server stays closed.

**The file names your own settings, without their values.** What somebody added to the panel's `.env` is nowhere else when the server is gone. The names are enough to know what is missing. The values, such as the key of a mail service, would be more secrets in one place.

**The first copy does not wait for the file.** The panel has the key, so it can make the file at any time while it lives. The page says "Almost safe" until the owner has it.

**The panel knows when the file is too old.** With each download it keeps two fingerprints of what the file depends on: the keys (app key, previous keys, cipher, the key of the copies, and the names of your own settings) and the place (endpoint, region, bucket, folder). When one of them is another one now, the card says that a new file is needed, and why. Copies in another place than the one of now do not count as a way back, so a new storage or folder gets a first copy at once.

**A file counts once the browser has it.** The answer with the file sets nothing. After the browser has all of it, it sends back a receipt over the keys and the place, and only then the panel says "downloaded". It never says "stored": a browser does not tell whether the file was saved, or where. So the card asks the owner to look that the file is there. The backup key of a team works the same way.

## How a copy is made

The maintenance worker runs the `pg_dump` that belongs to the running PostgreSQL. Its output goes through a pipe into the memory of the worker, is encrypted there in small pieces with `age`, and leaves in parts of 8 MB. Nothing of it touches the disk, so a cut at any moment leaves nothing to clean on the server. The password goes to `pg_dump` in its environment, not on the command line. What `pg_dump` says when it breaks off can repeat rows, so the panel keeps only the kind of problem.

**Only a whole copy counts.** `pg_dump` has to end well, storage has to list every part in its size, and then the panel reads the whole file back and compares its SHA-256. Anything else is a failed copy, and what is in storage is removed. A worker that stopped gives no sign of life, and after 10 minutes its copy counts as failed.

**A copy does not know its own name.** The row of the running copy gets the name of its file only after the first bytes of `pg_dump`, when that has its view of the database. A panel that starts from the copy finds a row that broke off. With a name in it, the panel would clean up "the rest" and delete the very file it came from.

**Left out:** the rows of waiting jobs, sessions and the cache. A panel that comes back must not run old work again or keep anybody signed in.

**The name** begins like the one of the copies before an update, so `restore.sh` takes it and knows which version it needs. Eight characters before `.age` belong to this copy alone. Without them two panels in one folder, or a clock that went back, could write over a good copy.

## After a restore, nothing unfinished goes on

A panel that starts from an older database believes that everything in it is still so. A backup that "runs" there ended long ago, and calling it failed would delete a good file. A password change that "waits" would put an old password back on a server.

So `ops/restore.sh`, the one way back, runs `./sokmo sokmo:after-restore` in the restored database, after the migrations are known to fit and before a worker starts. The command touches no server and no bucket. In one transaction it closes all work that has no end: backups, restores, password changes, deploys and builds, changes of domains, PHP, environment, settings and Composer, removals, server setups, agent switches, updates and messages that were not sent. It also deletes the waiting jobs. Each gets an end that says that Sokmo does not know the result and that somebody should look at the server. If the command fails, the panel from before the restore comes back.

- **New kinds of work belong in `src/actions/after_restore.rs`.** Whatever a worker or the schedule picks up again must be closed there, with a test. The same goes for what an ended piece of work can start again.
- **What may go on:** work that only takes away what the copy already knew as gone, and that does nothing the second time, such as deletions that a person asked for.
- **Ended work can start again too.** When the care of a server finds a database program or gets a new agent, it goes on with the setups that had failed. After a restore it leaves those alone until a person starts one (`setup_held`).
- **Protection of a site** is brought to the server whenever the two differ, and the server can have newer settings, also Off. So nothing of it is sent, not even by a deploy or a setup, until a person sends the settings on the page or changes one (`protection_held`). What is sent then is all of it.
- **The live release.** A site whose live release is not known asks its server which one runs. For a deploy from before the restore this check only reads, and never restarts an app. When a part of the app runs another release, the page says so (`restored_at`).
- **Old news is not told:** a deploy, a password change or a tuning that had ended without its message stays silent.
- **SSH keys** get a new number for their list, because a server ignores a list with a lower number than the one it has.
- **A failed update of the panel needs none of this.** The update does not restore its copy: it goes back to the version from before and leaves the database as it is. That is the live one, so nothing in it is old. Only `restore.sh` puts a copy in place, and then the command runs, also with the copy of an update.
- **A version from before this command** has no such step. `restore.sh` says so at its end. It decides that by the list of commands that the version prints. When that list does not come, or is not whole, the panel from before the restore comes back: a program that fails is no proof that a command is missing.

## Turned down

- **A file on the disk first.** It needs the room, and a cut leaves every secret in the open.
- **The key of the first team.** See above.
- **The access key in the file.** One lost file would then be enough.
- **Trust in the size alone.** Storage that changed a byte would be found out on the worst day.

## Not yet

The installer cannot start from a copy, so the steps are by hand. Nothing tests the copies every week, there is no way to make a new key, and the old panel is not shut out when a new one takes over. A copy has no mark against somebody who can write to the bucket and puts another file in its place: that person needs the public key, which stands in the recovery file.
