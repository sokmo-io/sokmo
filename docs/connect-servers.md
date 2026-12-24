# Connect servers that you have

Sokmo can use a server from any provider. You run one command on it, and Sokmo does the rest.

## What the server needs

- Ubuntu 24.04 or 26.04 LTS on an x86-64 processor, as a virtual or physical server (not a container)
- 1 GB of memory, and 2 GB when it should run MySQL
- 2 GB of free storage
- A public address, and login as `root` with an SSH key

A new, empty server is best. A server that is in use works too, but read the next part first.

## One server

1. Press **Servers → Add a server**, choose what the server is for and give it a name.
2. Press **Get the install command** and run the command on the server, as `root` or with `sudo`. The web console of your
   provider works too.
3. The command first says the name and the kind of the server in Sokmo. Is it another server? Press Ctrl+C.
4. It checks the server and adds Sokmo's SSH key. Nothing else changes. Then the setup starts, and the page shows each step.

A command works for one hour and one server. When a check fails, fix it and run the same command again.

## When something runs there already

The command looks for web servers, databases and other programs that answer on the network. When it finds one that Sokmo did not
install, **the setup waits for your answer**. It waits as long as you need. The page lists each program and what happens to it:

| What runs there | What a setup does |
|---|---|
| MySQL or MariaDB | It keeps running. Sokmo does not change it, its data or its version. The new firewall closes its port, so only this server reaches it |
| The web server that you chose for Sokmo | Sokmo writes its own settings, so **the sites that it serves now stop**. Your file stays beside it, as `nginx.conf.before-sokmo` or `Caddyfile.before-sokmo` |
| A web server, on a server that only keeps databases | It keeps running, but the new firewall closes the ports 80 and 443, so its sites go offline |
| Another program with an open port | It keeps running. The new firewall closes its port |

Two things stop the setup before anything changes:

- **Another program has port 80 or 443**, and the server should have sites. Stop that program, or use another server.
- **PostgreSQL is there already**, also when it is stopped, and the server should have databases. Sokmo does not take over a
  database. Use another server.

**Use another server** takes Sokmo's SSH key off the machine again and removes it from the panel. Everything else on the machine
stays as it is. When Sokmo cannot log in to do that, it says which line to delete.

Ports that you opened yourself with `ufw` stay open. A port that Docker publishes does not go through this firewall, so it stays
open too.

**One machine is one server in Sokmo.** A second command on the same machine is refused with the name that it has.
