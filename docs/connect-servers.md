# Connect servers that you have

Your sites can run on the same server as the panel or on other servers. The first time, Sokmo asks for one of the two.
You can add more servers later.

## The same server as Sokmo

An owner of the first team can choose **Same server as Sokmo** under **Sites → Create a site** or **Servers → Add a server**.
If the panel cannot use this server, the choice says why. Choose **A different server** to connect a machine you own or
create a new one.

A server with 1 GB of memory is enough for a small app. We suggest 2 GB. On a 1 GB server, we built the React starter kit
of Laravel three times while the panel ran beside it. These need 2 GB: building a Vue or Svelte app there, and MySQL or
MariaDB beside PostgreSQL. GitHub Actions can build the app instead.

With just this server, stay on **Preparing this server**. Sokmo checks the server, installs its agent and signs in.
If a step fails, follow the advice and press **Retry**. When the server is ready the page moves on to GitHub by itself.
With one server for sites, the form uses it as soon as it is ready. You cannot remove the server that runs the panel.
If your app names no database, Sokmo suggests PostgreSQL because it already runs here, and you can choose another.
With only this server and at least one site, Sokmo opens **Sites** after you sign in. Press the server above the list to open its page.

## On a different server

Sokmo can use a server from any provider. You run one command on it, and Sokmo does the rest.

## What the server needs

- Ubuntu 24.04 or 26.04 LTS on an x86-64 processor, as a virtual or physical server (not a container)
- 1 GB of memory, and 2 GB when one server should run your sites with MySQL or MariaDB beside PostgreSQL
- 2 GB of free storage
- A public address, and login as `root` with an SSH key. The address may be translated outside the server, as on Google
  Cloud: see [below](#when-the-server-does-not-see-its-public-address)

A new, empty server is best. A server that is in use works too, but read the next part first.

## One server

1. Press **Servers → Add a server**, choose what the server is for and give it a name.
2. Press **Get the install command** and run the command on the server, as `root` or with `sudo`. The web console of your
   provider works too.
3. The command first says the name and the kind of the server in Sokmo. Is it another server? Press Ctrl+C.
4. It checks the server and adds Sokmo's SSH key. Nothing else changes. Then the setup starts, and the page shows each step.
   A new server may restart once in step 2, to use the updates of Ubuntu. The setup goes on by itself.

The setup turns off SSH passwords, so it first looks whether an owner can still come in. When a key from your settings is on
the server's `root` and somebody signed in with it in the last 7 days, the setup starts by itself. Otherwise the page shows the
command to sign in. Run it once in a new terminal, and the setup goes on by itself within a few seconds. When the page lists
keys that the server has, choose yours only if the fingerprint is the one on your computer
(`for key in ~/.ssh/*.pub; do ssh-keygen -lf "$key"; done`), then press **Use this key**. It counts for this server while you are an owner of
the team, and is not saved in your settings. Without a key, choose your provider's console and press **Continue setup**. Do
this too when the server keeps no log of sign-ins.

A command works for one hour and one server. When a check fails, fix it and run the same command again.

### When the server does not see its public address

On some clouds the server has only a private address, such as `10.128.0.2`, and the cloud translates the public one. The
command then tells Sokmo that the server names no public address, and Sokmo shows the address that the command called from:

1. Compare it with the address that your provider shows for this server.
2. Press **Use this address**. Only an owner of the team can. Sokmo does not connect to the address before that.
3. Sokmo signs in there once and compares the SSH host key with the one that the command reported. When it is the same
   server, the setup goes on as usual. If not, nothing changes, and the page says why.

Is it another address, or another SSH port from outside? Press **Enter server details**. This happens when several servers
share one way out: the address that Sokmo sees is then the one of the gateway.

When Sokmo sees no public address either, for example because the panel is in the same private network, the check **Public
IP** fails and names the addresses that it found. Give the server a public address and run the command again, or enter its
details by hand. A private address works there unless `SOKMO_PRIVATE_SERVERS=false` is set.

## An app server and a database server

Your sites run on one server, and their databases are on the other. Both need what is in the list above. A database server with
MySQL needs 2 GB of memory. PostgreSQL and MariaDB run there with 1 GB.

1. Press **Servers → Add a server** and choose **App and database on two servers**. Stay on **Connect your servers**: the other
   choice orders new servers at DigitalOcean.
2. Give both a name, and choose the web server and the database. Is one of them in Sokmo already? Choose **Already in Sokmo** on
   its card. Its programs and its sites stay as they are.
3. Press **Get both commands**. Run the app command on the app server and the database command on the database server. The order
   does not matter.
4. Each card shows the checks and the setup of its own server. When both are ready, Sokmo connects them and tests the way.

Sokmo shows a command only once. After you load the page again, press **Get a new app command** or **Get a new database
command** if you did not run it. The last command of that server stops working, and the other server is not touched.

**The network.** Sokmo looks for a private network between the two, and uses it only after a test through it. Without one, the
connection goes over the internet, encrypted. For a private one, put both servers into one private network at your provider and
press **Test again**. This works until a site uses the connection.

**The firewall** of the database server lets in only the app server, and only when a site needs it. A firewall at your provider
is not Sokmo's: open the port of the database there for the app server when the test fails.

**Two servers of a project that are ready but not connected** show **Connect them** on the page of the project. It does the same
without a command. One app server and one
database server make a pair.

### The database server has an old MySQL

Sokmo does not touch it. You choose:

- **Add PostgreSQL**, for your new sites. The old MySQL keeps running with its data.
- **Use another server**. This one stays as it is, and the page gives you a command for the next one.

Does your app server use the old MySQL now? Leave **Keep MySQL open for** ticked. The new firewall then lets that server in and
nobody else. Sokmo needs the address of the app server for this, so run the app command first. When you remove the app server
from Sokmo later, this rule stays on the database server. Delete it there with `ufw` when you no longer need it.

**MySQL or MariaDB** can be the database too, in place of PostgreSQL. One server has one of the two, not both. MariaDB needs
sokmo-agent 0.17.0, which a new server gets by itself.

## When something runs there already

The command looks for web servers, databases and other programs that answer on the network. When it finds one that Sokmo did not
install, **the setup waits for your answer**. It waits as long as you need. The page lists each program and what happens to it:

| What runs there | What a setup does |
|---|---|
| MySQL or MariaDB | It keeps running. Sokmo does not change it, its data or its version. The new firewall closes its port, so only this server reaches it |
| The web server that you chose for Sokmo | Sokmo writes its own settings, so **the sites that it serves now stop**. Your file stays beside it, as `nginx.conf.before-sokmo` or `Caddyfile.before-sokmo` |
| A web server, on a server that only keeps databases | It keeps running, but the new firewall closes the ports 80 and 443, so its sites go offline |
| Another program with an open port | It keeps running. The new firewall closes its port |

Three things stop the setup before anything changes:

- **Another program has port 80 or 443**, and the server should have sites. Stop that program, or use another server.
- **Another program has port 5432**, and the server should have databases. PostgreSQL needs that port, so this counts also
  when only the server itself reaches the program, as with a tunnel or a container. Stop it, or use another server.
- **PostgreSQL is there already**, also when it is stopped or has no databases yet, and the server should have databases.
  Sokmo does not take over a database. Use another server.

When the server cannot say what runs on it, the setup stops too, and names the command that shows why.

**Use another server** takes Sokmo's SSH key off the machine again and removes it from the panel. Everything else on the machine
stays as it is. When Sokmo cannot log in to do that, it says which line to delete.

Ports that you opened yourself with `ufw` stay open. A port that Docker publishes does not go through this firewall, so it stays
open too.

**One machine is one server in Sokmo.** A second command on the same machine is refused with the name that it has.

## When a server refuses Sokmo's key

Sokmo signs in to each server as the user `sokmo`, with a key of its own. The server keeps the public half in one file,
`/etc/ssh/sokmo/authorized_keys/sokmo`. When that file is gone, for example after an old snapshot was put back or somebody
deleted the folder, Sokmo can change nothing on the server.

After two failed checks, the **Access** tab of the server shows **Put Sokmo's key back** to owners and admins:

1. Open the console of the server on the website of your provider, and log in as `root`. Your own SSH may not work now either.
2. Run the command from the page. It holds only the public key, and you can run it twice.
3. When you see **Done**, the key is back. Sokmo tries again within 5 minutes. To see it at once, press **Check now** on the **Overview** tab.

The command writes the file when it is missing, empty or has only Sokmo's own line. It stops, says why and changes nothing when:

- it cannot get the lock within 5 seconds. Try again in a few seconds
- another key is in the file. Another Sokmo may manage this server
- the user `sokmo`, the program `/usr/sbin/sokmo-agent` or the folder `/etc/ssh/sokmo` is missing. Look first whether you are
  on the right server. If you are, more than the key is gone, and this command cannot repair it
- the file or its folder is a link

Does Sokmo still not connect after **Done**? Then the server refuses the key for another reason, such as an SSH setting that
somebody changed. The page shows the command only for a refused key, not when the server does not answer or shows another host key.

## A server that was in Sokmo before

When you remove a server from Sokmo, nothing changes on the machine, and the key that let Sokmo manage it stays there. A
key is like the key of a door: whoever has the other half can come in. When you add the machine again, Sokmo finds the old key
**before anything is installed**, and the setup waits for your answer. The page says which of these it is:

| What the page says | What it means |
|---|---|
| Your team removed it from this Sokmo, with the date and the old name | The key on it is still the one from then |
| Sokmo cannot tell whether another Sokmo still manages it | It can belong to another panel, or your team removed it before Sokmo kept a note of the key. If another panel still manages it, that panel loses the server when you go on. Look there first |

Press **Connect this server** to go on. Sokmo then sets the server up, and replaces the old key with its own in the last step.
The old key stops working at that moment. A Sokmo that still uses it can no longer manage this server. When the setup stops
before that, the old key is still there, and you can try again.

- **Nothing is deleted.** Databases, files and sites that are still on the machine stay there. Apps on
  other servers that use a database here still reach it.
- **Old sites do not come back to the panel.** A new site on this server cannot use the domain, the user or the port of an old
  one: Sokmo refuses it, so nothing is overwritten. When it says that the port is taken, enter another one in the field
  **Port** of the new site.
- **Choose the same kind of server and the same web server as before.** With another choice Sokmo says so and does not begin.

A machine that is still in this Sokmo, in your team or in another one, is refused. Remove it there first.

**Use another server** leaves the old key as it is.
