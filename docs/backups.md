# Backups

A backup is a full copy of a site's database, in your own S3-compatible bucket. The server encrypts it before it leaves, and sends it straight to the bucket. It never passes through the panel and never touches the server's disk. Why it works this way is in [decision 0025](decisions/0025-backups.md).

**Not there yet:** a restore button and automatic restore tests. The panel says "not tested" next to each backup. Uploaded files are not in a backup.

## Before the first one

1. **Connect a bucket** under **Storage**. Use a bucket for backups only, or at least a folder, and a key that reaches only that bucket.
2. **Save the backup key.** The owner of the team downloads it under **Backups**. Keep the file away from your servers, such as in a password manager. No backup starts before this.
3. **Use the Sokmo agent.** A server that Sokmo still reaches as root cannot make backups. The panel names it under **Backups**, with a button to switch. It needs sokmo-agent 0.12.0 or later, which servers install within a day.

The storage key needs these rights:

| Right (S3 name) | For |
|---|---|
| `PutObject` | Sending a backup |
| `GetObject` | Downloading it |
| `DeleteObject` | Deleting it |
| `ListMultipartUploadParts` | Checking that every part arrived |
| `AbortMultipartUpload`, `ListBucketMultipartUploads` | Removing what a failed backup left |

If your service supports it, also add a rule to the bucket that removes unfinished uploads after a few days. Sokmo removes its own, but it cannot do that when the panel is gone.

## Turn on a schedule

Sites have no schedule until you turn it on.

- **One site:** open it, choose **Backups**, then **Turn on daily backups**. **Choose** lets you pick everything yourself.
- **Many sites:** open **Backups** in the menu. **Turn on for all** covers every site without a schedule. To pick some, use **Select**, then **Set schedule**. The project and server filters help: pick a project, select all, and it has one plan.
- **New sites:** leave **New sites too** ticked, and a site you add later gets the same schedule by itself. The line below the list shows it and changes it. A site whose schedule you turned off stays off.

| | Choices | Suggested |
|---|---|---|
| How often | Every day, every 6 hours | Every day |
| Keep each backup for | 7, 14, 30 or 90 days | 14 days: time to notice a mistake, at a small cost |
| Where | One of your storage connections | The one you use most |

- **When.** Each site gets its own fixed minute between 01:00 and 05:00, in the time zone of the person who turned it on. "Every 6 hours" goes on from there. Summer time is taken care of.
- **The panel was off?** A missed backup starts when the panel is back. Several missed ones become one.
- **It failed?** Sokmo tries once more after 10 minutes. Then you get an alert, and the next one runs at its usual time.
- **Off** stops new backups and automatic deletion. The backups you have stay.

The top of the **Backups** page answers "is everything backed up?": how many sites have a good backup from the last 24 hours. A project's page shows the same for its sites. Below it stands every site with a database, problems first:

| State | Meaning |
|---|---|
| Backups fail | The second try failed too. The reason is below the name |
| No recent backup | The last good one is older than 2 days |
| No schedule | Nobody turned it on |
| First one to come | Turned on less than 2 days ago |
| Backed up | There is a recent good backup |

How much storage it needs: one backup times the days you keep, and four times that with "every 6 hours". The dialog works it out from the size of the last backups.

## What gets deleted

Every hour, Sokmo deletes scheduled backups that are older than you chose. It deletes only files it made itself, by their exact name, and never looks for others in the bucket. These always stay:

- the last 3 good backups of a site, and the last one that passed a restore test
- backups that a person started
- backups of a site that you removed, or whose schedule is off
- all backups of a site while its backups fail, or while the last good one is older than 2 days

If the bucket does not answer, the backup stays in the list and Sokmo tries again later.

## Alerts

Every notification channel that hears "Site down" also hears these two. You can change that per channel under [Notifications](notifications.md).

| Event | When |
|---|---|
| Backup failed | The second try failed too |
| No good backup | A site with a schedule has had no good backup for 2 days |

You get one message when it starts and one when it works again, not one per night. When several sites fail together, one message names them. A panel that is off cannot send alerts.

## Back up now

Open a site, choose **Backups** and then **Back up now**. The site stays online.

- **A deploy goes first.** It stops a running backup of the same site, and the backup runs again after it. If deploys stop it twice, it waits until the site had no deploy for 30 minutes.
- **One at a time.** A server makes one backup at a time. The next one waits.
- **The panel may restart** while a backup runs. The server goes on, and the panel looks for the result when it is back. It must be back within 24 hours.
- **Only whole backups count.** The panel completes the upload after `pg_dump` ended well, every part arrived and the size is right. A failed or stopped backup leaves no file in the bucket.

## The backup key

One key opens every backup of the team.

- Servers only have the public half. It can encrypt, but not decrypt.
- The panel keeps the private half, encrypted, so the owner can download it again.
- **If the panel is lost,** the file you saved opens every backup.
- **If the panel and your file are both lost, nobody can open the backups.**

Anyone with this file and a backup can read your data. Each download is in the Diary.

## Who can do what

| | Viewer | Deployer | Admin | Owner |
|---|---|---|---|---|
| See the list | Yes | Yes | Yes | Yes |
| Start and stop a backup | | Yes | Yes | Yes |
| Turn a schedule on, change it or turn it off | | Yes | Yes | Yes |
| Keep backups for a shorter time | | | Yes | Yes |
| Download and delete a backup | | | Yes | Yes |
| Download the key | | | | Yes |

A shorter time deletes older backups, so it needs the same role as deleting one. Deleting a backup and downloading the key ask you to confirm who you are.

## Restore by hand

You need the backup, your key, [age](https://age-encryption.org) (`apt install age` or `brew install age`) and PostgreSQL of the same major version as the backup, or newer. The panel shows these commands with the right names, under **Restore by hand** in a backup's menu. You do not need the panel for them: the file in the bucket is the same one.

```sh
age --decrypt -i sokmo-backup-key.txt -o restore.dump shop.example.com-20261222-020000.dump.age
createdb -T template0 shop_restored
pg_restore --no-owner --no-privileges --exit-on-error -d shop_restored restore.dump
```

This makes a new database and leaves the old one alone. On a Sokmo server, run `createdb` and `pg_restore` as `postgres`, which must be able to read the file:

```sh
sudo -u postgres createdb -T template0 shop_restored
sudo -u postgres pg_restore --no-owner --no-privileges --exit-on-error -d shop_restored < restore.dump
```

Look at your newest records to check it. Then delete `restore.dump`: it is not encrypted.

`age` may warn that a future quantum computer could open the file. The file uses the classic age key, because the `age` in Ubuntu 24.04 does not know the newer kind.

## Removed sites and buckets

- Backups outlive their site. They stay under **Backups** until you delete them.
- While a storage connection holds backups or a schedule uses it, you cannot remove it. While it holds backups, you cannot change its endpoint or bucket either, only its keys.
- If a bucket is gone for good, delete its backups with **Only remove it from this list**.
