# Run the panel in Docker

One image, `ghcr.io/sokmo-io/sokmo`, holds the panel and its PostgreSQL, for ARM and x86-64. It opens as a demo or as a
panel of your own. Your sites never run in it: they run on the servers that you connect.

For a panel that has to be there day and night, the installer on a small server is the better way. It also keeps the
panel up to date and backs it up, which the container does not do.

## Only look around

```shell
docker run --rm -p 127.0.0.1:8000:8000 -e SOKMO_DEMO=true ghcr.io/sokmo-io/sokmo:next
```

Open <http://localhost:8000>. The servers and sites are examples. Ctrl+C ends the demo and removes its data.

## A panel of your own

```shell
docker run -d --name sokmo --restart unless-stopped -p 127.0.0.1:8000:8000 -v sokmo-data:/data ghcr.io/sokmo-io/sokmo:next
docker logs -f sokmo
```

Wait for **Sokmo is ready**. That line has the link for your account, and Ctrl+C ends the reading. The link works for 24
hours or until the next start, which prints a new one. Always take the last one.

**`sokmo-data` holds everything:** the database, and the key that opens the saved secrets. Without it nobody can read the
keys of your servers.

### An address that servers can reach

A server that you add calls the panel back, and only over `https://`. So put a domain or a tunnel in front of
`127.0.0.1:8000`, and start the container again with that address:

```shell
docker rm -f sokmo
docker run -d --name sokmo --restart unless-stopped -p 127.0.0.1:8000:8000 -v sokmo-data:/data -e APP_URL=https://panel.example.com ghcr.io/sokmo-io/sokmo:next
```

Keep `127.0.0.1:` in the command. The panel believes what a proxy on this machine says about its visitors, and nobody
should be able to go around that proxy.

Is the proxy in another container? Then name its address or network with `-e SOKMO_TRUSTED_PROXIES=172.18.0.0/16`.

### Update

```shell
docker pull ghcr.io/sokmo-io/sokmo:next
```

Then remove the container and start it again, as above. The new version changes the database when it starts, and an older
version may not read it afterwards. So make a copy first.

### Copy the data and put it back

```shell
docker stop sokmo
docker run --rm -v sokmo-data:/data -v "$PWD:/copy" ghcr.io/sokmo-io/sokmo:next copy
docker start sokmo
```

The copy is one file in the folder where you are. Whoever has it can open your servers, so keep it as you keep a password.

To put it back, name a volume that does not exist yet, and start the panel with that one:

```shell
docker run --rm -v sokmo-data-2:/data -v "$PWD:/copy" ghcr.io/sokmo-io/sokmo:next restore sokmo-2027-01-31-120000-3fa9c1.tar.gz
```

Work that was unfinished in the copy, such as a deploy, does not go on. Never run the old panel and the restored one at the
same time.

### Remove it

```shell
docker rm -f sokmo
docker volume rm sokmo-data
```

The second command deletes your account and the keys of your servers for good. The servers and their sites go on running.

## When it does not start

| It says | What to do |
|---|---|
| `Your panel needs a place to keep its data` | Add `-v sokmo-data:/data` |
| `The data in /data belongs to the demo` | Use another name for the volume |
| `Another container uses this volume` | Remove the old container first: `docker rm -f sokmo` |
| `The file /data/key is missing` or `The database … is not complete` | Put your copy back into a new volume, as above. Sokmo changed nothing |
