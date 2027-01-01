# The security checks of a server

The page **Security** of a server says in one sentence whether something needs you. Sokmo looks once an hour, and **Check now**
looks at once. **Servers → Security** shows all servers together.

- Sokmo only **looks**. It changes nothing by itself. Each finding says what was seen, since when, why it matters and who
  recommends it, and shows the page or the command that changes it.
- There is no score. A check is fine, or there is something to look at.
- What could not be read says so, and is never shown as fine. After 6 hours without an answer the page says that the last look
  is too old.
- A check counts only where it applies. A server without sites has no checks of sites.
- The server needs agent 0.15.0.

## The 14 checks

### Sign-in

| Check | Something to look at when | Sources |
|---|---|---|
| Only keys open the server | A password is enough for root, for Sokmo's login or for another user who can sign in | [sshd_config](https://man.openbsd.org/sshd_config), CIS 5.1.20 for root |
| Every key has a name, and is used | A key has no comment and belongs to nobody Sokmo knows, or nobody used it for 180 days. The days count from the first look at the earliest | [Ubuntu, user management](https://ubuntu.com/server/docs/how-to/security/user-management/), CIS 5.1.4 |
| Only known people have full rights | A user besides root may do everything: by the user ID 0, by a group such as `sudo` or `docker`, or by a rule of sudo | CIS 5.4.2.1, [Ubuntu, user management](https://ubuntu.com/server/docs/how-to/security/user-management/) |

### Network

| Check | Something to look at when | Sources |
|---|---|---|
| Only the ports that are needed are open | The firewall is off, or strangers reach a program that is not SSH and not the web server | [Ubuntu, firewall](https://ubuntu.com/server/docs/how-to/security/firewalls/), CIS 2.1.22, 4.2.6 and 4.2.7 |
| No database answers the internet | A database can be reached by everyone, or listens on every address with only the firewall in front of it | [OWASP](https://cheatsheetseries.owasp.org/cheatsheets/Database_Security_Cheat_Sheet.html), [PostgreSQL](https://www.postgresql.org/docs/18/runtime-config-connection.html), [MySQL](https://dev.mysql.com/doc/refman/8.4/en/security-guidelines.html) |
| Repeated wrong sign-ins are blocked | Neither fail2ban nor SSH itself holds an address back | [OWASP](https://cheatsheetseries.owasp.org/cheatsheets/Authentication_Cheat_Sheet.html), [OpenSSH 9.8](https://www.openssh.org/txt/release-9.8) |

### Updates

| Check | Something to look at when | Sources |
|---|---|---|
| Security updates install by themselves | Automatic updates are off, or a security update waits for more than 2 days | [Ubuntu, automatic updates](https://ubuntu.com/server/docs/how-to/software/automatic-updates/), CIS 1.2.2.1 |
| No restart waits | A restart has waited for more than 7 days | [Ubuntu, automatic updates](https://ubuntu.com/server/docs/how-to/software/automatic-updates/) |
| Everything still gets fixes | Ubuntu, PHP or the database is past the day of its last fixes | [Ubuntu](https://ubuntu.com/about/release-cycle), [PHP](https://www.php.net/supported-versions.php), [PostgreSQL](https://www.postgresql.org/support/versioning/), [MySQL](https://dev.mysql.com/doc/refman/8.4/en/mysql-releases.html), [MariaDB](https://mariadb.org/about/#maintenance-policy) |

### Sites

| Check | Something to look at when | Sources |
|---|---|---|
| Each site keeps its files to itself | Others can open the folder or the `.env` of a site, or its user is in the group of another site | [Ubuntu, user management](https://ubuntu.com/server/docs/how-to/security/user-management/), [OWASP, secrets](https://cheatsheetseries.owasp.org/cheatsheets/Secrets_Management_Cheat_Sheet.html), CIS 7.2.9 |
| Error pages show no secrets | `APP_DEBUG` of a Laravel site is on, in `.env` or in the settings that Laravel keeps ready | [Laravel](https://laravel.com/docs/13.x/deployment#debug-mode), [OWASP, Laravel](https://cheatsheetseries.owasp.org/cheatsheets/Laravel_Cheat_Sheet.html) |
| Every site has HTTPS with a good certificate | A name has no certificate, browsers do not accept it, or less than a fifth of its time is left: a new one should be there by then | [OWASP, TLS](https://cheatsheetseries.owasp.org/cheatsheets/Transport_Layer_Security_Cheat_Sheet.html), [Let's Encrypt](https://letsencrypt.org/docs/integration-guide/) |

Sokmo reads certificates once a day, at each hourly check while the certificate check needs attention, and with
**Check now**. The agent asks Caddy or Nginx for each domain’s certificate on the server itself.
The [Certificate ends soon](notifications.md#certificate-ends-soon) warning waits until at most seven days remain.

### Data

| Check | Something to look at when | Sources |
|---|---|---|
| A backup is somewhere else, and locked | A site with a database has no schedule, or no good backup for 2 days, or its app uses [another database](backups.md#is-everything-safe) than the one in the backups | [CISA](https://www.cisa.gov/stopransomware/ransomware-guide) |
| A backup was put back as a test | The last [test of a backup](backups.md) failed, or none worked for 3 weeks | [CISA](https://www.cisa.gov/stopransomware/ransomware-guide) |

Sokmo does not back up SQLite yet, so these two checks say nothing about sites that use it.

A new server is fine in every check, with one exception: the schedule of backups is your choice, so a new site with a database
is named until it has one.

CIS numbers are those of version 1.0.0 for Ubuntu 24.04, from the public list of
[ComplianceAsCode](https://github.com/ComplianceAsCode/content/blob/master/controls/cis_ubuntu2404.yml).

## Accept a risk

Sometimes a thing is so on purpose, such as a port for a printer. An owner or admin presses **Accept**, writes why, and picks how
long: a month, 3 months, half a year or a year. The page then shows it under **Accepted on purpose** with the name, and never as
fine. After the last day it is a thing to look at again. It covers only what was there: when a second port opens, the page names
that one. The Diary says who accepted, changed or ended something.

## Who sees what

Owners and admins see everything. Other members of the team see that there is something to look at, not what it is. The same is
true for [AI agents](mcp.md) with their token.

## What the server is asked

One command of the agent, `security look`, with low priority. It only reads. Each part has a time limit of its own. These things
never leave the server: a line of `.env`, a key itself (only its fingerprint, kind and comment), a password hash, and the
command line of a program.

What it cannot see:

- the firewall of your provider: "open" means open on the server;
- a changed setting of SSH that is saved but not loaded yet: it shows what the files say;
- rights that were given with `setfacl`, and rules of sudo that name single programs;
- who holds a key: a comment is only what somebody wrote.

## What is left out, and why

| Often on such lists | Why it is not here |
|---|---|
| No sign-in as root at all | For many people `ssh root@…` with a key is the way in. Turning it off would lock them out |
| Another port for SSH | Fewer lines in the log, but no closed door |
| Rules for passwords | Nobody signs in with a password |
| Own partitions for `/tmp`, `/var` and `/home`, and `noexec` | Not possible on a small server that already runs, and `noexec` on `/tmp` breaks some builds |
| auditd and AIDE | Constant work for the disk, and reports that nobody reads |
| A closed list for traffic going out | It breaks mail, payments, downloads and webhooks of apps |
| Lists of ciphers | Ubuntu keeps them current. A fixed list grows old |
| A search for programs with more rights than needed | It reads the whole disk, and Ubuntu's own list is long |
| The clock | Not a door. It belongs to the health of the server |
| Room on the disk | It is on the Overview, with an alert |
| Packages of an app with known holes | They belong to the site and its release |
| A virus scanner | Heavy for a server with 1 GB, and it stops none of the things above |
