# Backups

A backup is a full copy of a site's database, in your own S3-compatible bucket. The server encrypts it before it leaves, and sends it straight to the bucket. It never passes through the panel and never touches the server's disk. Why it works this way is in [decision 0025](decisions/0025-backups.md).

**Not there yet:** a schedule, automatic deletion, a restore button and automatic restore tests. For now you start each backup yourself, and the panel says "not tested" next to it. Uploaded files are not in a backup.

## Before the first one

1. **Connect a bucket** under **Storage**. Use a bucket for backups only, or at least a folder, and a key that reaches only that bucket.
2. **Save the backup key.** The owner of the team downloads it under **Backups**. Keep the file away from your servers, such as in a password manager. No backup starts before this.
3. **Update the agent.** The server needs sokmo-agent 0.12.0 or later. Servers install new versions within a day.

The storage key needs these rights:

| Right (S3 name) | For |
|---|---|
| `PutObject` | Sending a backup |
| `GetObject` | Downloading it |
| `DeleteObject` | Deleting it |
| `ListMultipartUploadParts` | Checking that every part arrived |
| `AbortMultipartUpload`, `ListBucketMultipartUploads` | Removing what a failed backup left |

If your service supports it, also add a rule to the bucket that removes unfinished uploads after a few days. Sokmo removes its own, but it cannot do that when the panel is gone.

## Back up now

Open a site, choose **Backups** and then **Back up now**. The site stays online.

- **A deploy goes first.** It stops a running backup of the same site. Start the backup again when the deploy is done.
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
| Download and delete a backup | | | Yes | Yes |
| Download the key | | | | Yes |

Deleting a backup and downloading the key ask you to confirm who you are.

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
- While a storage connection holds backups, you cannot remove it or change its endpoint or bucket. You can still change its keys.
- If a bucket is gone for good, delete its backups with **Only remove it from this list**.
