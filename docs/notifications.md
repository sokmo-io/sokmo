# Notifications

Sokmo tells your team when a site or server is down, a deploy fails or a disk fills up. Set it up on the
**Notifications** page. Owners and admins manage channels; everyone in the team can see the page.

If an update rolls back, **Recent deliveries** still shows the titles of messages the newer panel saved.
When the older panel does not know the event, it keeps the event name and sends any waiting message to
the channel already chosen for it, even during quiet hours.

## Opening a link in another team

If a link opens a site, server, deploy, backup tab or incident page in another team you belong to, Sokmo
shows the team’s name first. Press **Switch to** followed by the team name to open the link. Switching
also changes the team in your other tabs. You can go back to the overview to stay in your current team.

Until you join that team, these links show the same page as a missing address, even if you have an invitation.

If you switch teams on another device, an open page goes to the current team’s overview the next time
it checks for updates. The team name appears in the panel menu.

## Channels

A channel is one place that gets messages: a webhook, Slack, Discord, Telegram or an email address. Each channel has its
own settings, so a quiet room and a loud one can live side by side. Press **Send test** after a change.

Email needs a mail server for the panel, and a new panel has none. The page says so on every email channel, and nothing
is sent there until you [set one up](mail.md). The other kinds work at once.

| Setting | What it does | Default |
|---|---|---|
| What it hears about | The events that send a message | Problems and what fixes them |
| How important | Everything, only warnings and problems, or only problems | Everything |
| Quiet hours | Less important messages wait | Off |
| Daily summary | One message a day | Off |
| Step in when nobody reacts | A second alert for something that stays down | Off |

"Back to normal" counts as important as the alert it ends. A channel for problems only still hears that a site is back,
as long as "Site recovered" is ticked.

Channels that hear "Site down" also hear "Backup failed", "No recent backup" and "Restore test failed". See [backups](backups.md#alerts).

They also hear "Protection of a site": Protection refuses far more than usual, or the days of Watch are over. Each comes once.
See [Protection](protection.md).

They also hear "Security update for Sokmo": a new version fixes a security problem that your panel has. It comes once for each
problem, says what could happen, and has the command to update. Only the channels of the team that was made at the
installation get it. It does not wait for the end of quiet hours, unless you hold "down" messages back too.

## Certificate ends soon

Choose **Certificate ends soon** for one warning per domain and one message when a new certificate is good again.
Channels that heard **Site down** before the update start with this warning on. You can change it for each channel.

Sokmo warns you with seven days left at most. For a short certificate it waits until the last fifth of its life.
The message gives the end time and one thing to check. If a DNS record leads elsewhere, the warning says so.
Open **Settings** on the site to see **Domains**.

Sokmo uses a fresh [security check](security-checks.md) from the server. A missing reading or a DNS lookup that
fails leaves the warning as it was. Removed sites and domains get no message. Behind Cloudflare or another proxy,
visitors see the proxy’s certificate, so Sokmo skips the certificate on your server.

## When a deploy ends

If a deploy rolls back, or a server problem prevents a rollback, the message gives the reason when one is
available. It hides secrets and leaves out any part that the findings already explain. If the check of the
restored release fails, the message and the site card say so. That check alone cannot tell you whether the
problem is on the server or at the public address.

If the command after going live fails, the release stays live. The **Deploy succeeded** message, the
**Deployments** list and the **Releases** card on the site page all link to the failed step in the log.

## When something comes and goes

One good answer does not end an outage. "Back" is sent after three good checks in a row, so a site that goes up and down
sends one message when it begins and one when it has stayed well. The page of the site says at once that it answers again.

- When it fails again before that, it is the same outage. It keeps its start and who is on it, and nobody is called a second time.
- The message says how long it lasted, up to the first good answer that stayed, and how often the site went down.
- Sokmo counts site and database checks in the order it asked for them. A late answer cannot undo a newer check.
- After more than five minutes without a check, the count starts again. If the daily summary already reported
  that the site or database answered, it reports it again only if another check fails.
- Servers and databases also need three good checks. When you start a database from its server page and it
  takes connections, Sokmo tells you at once. If the last good check was more than five minutes ago, the
  outage ends at the time of the start and the message mentions the gap.
- When only the server was away at first and its sites go down with it later, channels that follow only sites hear it then.

## When the agent does not answer

**Sokmo's agent on web has not answered for over an hour** is the warning for a server named web.
Channels that follow **Server unreachable** get it once. The same warning appears under **Access**
on the server page. The daily summary lists **Agent not answering** under **Needs a look**.

SSH works, but Sokmo cannot deploy or change anything on this server. This does not stop your sites.
To reinstall the agent, run this command as root on the server.

```sh
cd "$(mktemp -d)" && apt-get update && apt-get download sokmo-agent && dpkg -i sokmo-agent_*.deb
```

Sokmo keeps asking for the version. It warns after at least three failed checks spanning an hour.
A gap of more than 90 minutes restarts the count. An SSH outage has its own alert.
Channels that follow **Server reachable again** hear once when **Sokmo's agent on web answers again**.

## After an update or a restart of a server

A server installs security updates by itself. When sites stop answering at that moment, they share one message, with the
program and both versions: "3 sites stopped answering at 06:12 UTC, right after Nginx was updated from 1.30.1 to 1.30.2." It
says what came before, not that it was the cause. When every site answers, there is no message. The list is on the
**Updates** page of the server.

The message counts as "Site down". Each site then sends its own message when it is back. An alert waits at most 4 minutes for
the server to say what it installed, and then goes out as usual. "Service did not start again" is for a service, such as Redis
or a queue worker, that no longer runs while the sites answer. Both need agent 0.15.0 on the server.

## When a database stops

Sokmo asks every server that keeps the data of a site once a minute whether PostgreSQL, MySQL and MariaDB take connections. After as many
failed checks as for a site (3, or `SOKMO_DOWN_AFTER_CHECKS`) you get one message for the server: "MySQL is not running on db-1", with
the sites that use it. "Database working again" ends it. Channels that hear "Site down" and "Site recovered" hear these too.

- A site can be up at that moment, because `/up` often needs no data. Its page then says both.
- A site that is down at the same time sends no message of its own. It is in the one about the database. If it is still down when
  the database is back, its own checks begin again. If Sokmo cannot check the stopped database for 10 minutes, the site sends its own.
- Nothing counts while Sokmo or apt works on the server (for at most 10 minutes), or in the first 3 minutes after its start.
- A database that no site uses sends nothing. The **Databases** page of the server shows that it is stopped.

The page of the server has **Start MySQL**, or the name of the program that stopped. When that does not help, it shows the last
lines of the log. It needs agent 0.15.0, and 0.17.0 for MariaDB;
a server with an older one is not asked.

### When Sokmo cannot check a database

With agent 0.22.0 or later, channels that watch **Database stopped** get a **Database check failed** warning
when checks keep failing for 10 minutes. Work on the server can delay the start of those 10 minutes by up to
10 minutes. A gap of more than 5 minutes starts the count again. Sokmo keeps checking every minute and warns
once. It can warn again after the database has accepted connections for 10 minutes.

After a **Database stopped** message, the warning means that Sokmo no longer knows whether the database is still
stopped. The page of the server then shows the failed check, and no "Still down" message goes out until the database
is silent again.

The server page says why the check failed and what to do. For example, if a check was interrupted, look in
the server journal for the signal that stopped it. If the MySQL check could not run, check that mysqladmin
can run on the server.

A failed check neither adds to nor clears the count of unanswered connection attempts. If systemd says the
program failed or stopped, that counts as an unanswered attempt. A reported outage ends only when the
database accepts connections again. **Restart** checks
again first and leaves a running program alone if the check fails. You can still start a stopped program.

## When Redis is nearly full

Sokmo asks every five minutes how much memory the [Redis of a site](redis.md) uses. At 80% of its limit you get one message:
"Redis of Shop is 83% full". It says what happens when Redis is full, and how to raise the limit. When the use is down to
75%, or the limit is higher, one more message says that there is room again. In between, nothing repeats.

Without an answer from Redis, Sokmo sends nothing and does not count it as room. If you remove Redis, no message follows.

The event is **Redis nearly full**, for both messages. Channels that heard "Low disk space" before the update hear it too.

## Quiet hours

Pick a start, an end and a time zone. They may run over midnight, and summer time is taken care of. Messages that come in
between wait, and arrive together as one message when the quiet hours end.

A site or server that is down is reported at once, also at night, and so is the message that it is back. To hold those
back too, tick **Hold back "down" messages too**. Test messages and the daily summary never wait.

## Daily summary

One message at the time you pick: what is down now, what was down since the last summary, deploys, and servers that need a
look. A quiet day gets one short line, because no message at all would look the same as a broken channel.

If the panel was off at that time, the summary comes when it is back. Missed days are not repeated.

## When nobody reacts

Somebody "reacted" when a team member who may deploy pressed **I am on it**. The button is on the page of the site or
server that is down, and on the Notifications page. **Undo** takes it back.

Turn on **Step in when nobody reacts** for a second channel, such as another person's email. When something stays down for
the chosen time after the first alert and nobody reacted, that channel gets one message, and one more when it is over. It
is never repeated. A channel that should only step in can have every event unticked.

## When Sokmo is down

Sokmo watches your sites. When its own server is down, nobody watches your sites and you get no alerts. Sites on other servers go on. Sites on the same server are down too.
So Sokmo can ping another service every minute. When the pings stop, that service warns you. It must run somewhere else
than the panel.

1. Create a check at a service such as [Healthchecks.io](https://healthchecks.io). It has a free plan.
2. Set its Period and Grace Time to 5 minutes.
3. Under **Notifications**, choose **Set up** beside **Get told when Sokmo is down**, and paste the check's ping URL, such as `https://hc-ping.com/your-check`.

Before each ping, Sokmo asks `sokmo-web` for `/up` on the panel server. It must answer with 200 within two seconds.
Each worker (`sokmo-worker`, `sokmo-background` and `sokmo-maintenance`) also leaves a sign in the shared cache every
20 seconds, even during a long job. Each sign lasts two minutes, so a worker has time to restart. A long queue alone
does not stop the pings.

If the page fails or a sign is missing, Sokmo holds back the ping. The row under **Notifications** says why.
Sokmo tries again the next minute. With the times above, a minute without pings during an update or restart does
not set off an alarm. Pings also stop if the server, the scheduler or the panel's database goes down, and while you
restore a panel. Pause the check at the other service before a restore.

The local check works even on a private panel. It cannot tell whether your public address opens from outside or
whether a particular job finished. To check the public address too, use an outside uptime monitor.

- Only the panel's owner sees and changes it.
- Sokmo sends a plain `GET`. Any 2xx answer is fine; redirects are not followed.
- The address is stored encrypted, and the page shows only its host.
- Private and local addresses are refused, as for webhooks. `SOKMO_NOTIFY_ALLOW_PRIVATE_URLS=true` allows both.
- A failing address shows on the page. The log gets one line when it starts to fail and one when it works again.

Send yourself a test message at the service. Sokmo cannot see whether its warnings reach you.
