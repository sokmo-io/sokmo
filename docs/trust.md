# Who trusts whom

For somebody who wants to check Sokmo before using it, or to look for weak points. It names each part of a panel that you
host yourself, what it may do, and what that rests on. To report something, see [SECURITY.md](../SECURITY.md).

```mermaid
flowchart TB
    browser["Browser of a person"]
    client["AI client over MCP"]
    github["GitHub"]
    storage["Your backup storage"]
    release["Releases of Sokmo"]

    subgraph panel["Server of the panel"]
        web["Panel: web and workers"]
        db[("PostgreSQL of the panel")]
    end

    subgraph server["Each server of yours"]
        login["User sokmo"]
        agent["sokmo-agent, as root"]
        site["User of a site: the app"]
        build["User of builds"]
        sitedb[("Databases of sites")]
    end

    browser -- 1 --> web
    client -- 2 --> web
    github -- 3 --> web
    web -- 4 --> db
    web -- 5 --> login
    login -- 6 --> agent
    login -- 7 --> site
    agent -- 8 --> site
    agent --> build
    agent --> sitedb
    site -- 9 --> sitedb
    agent <-- 10 --> storage
    web -- 11 --> storage
    release -- 12 --> agent
    release -- 12 --> web
```

## The lines

The numbers are those in the picture. It shows a server that has the agent, as every new one does. Until a server has it,
during its setup or when the switch of an old one failed, the panel signs in there as root.

The panel and the sites can also share one server. Then both boxes are the same machine, and the lines stay as they are. Two
things are different. The setup does not use root over SSH: a service that the installer made as root takes one public key from
the panel. And PostgreSQL holds the data of the panel beside that of the sites, each with a login of its own.

| | From, to | What it rests on | What it allows |
|---|---|---|---|
| 1 | Browser to panel | A password or a passkey, then a session cookie. Owners and admins need a second step, unless the panel turns that off. Deployers and viewers may have one. Sensitive actions ask again after 15 minutes. [More](architecture.md#sign-in-and-sessions) | What the role of the person allows: owner, admin, deployer or viewer. It is read again for each request |
| 2 | AI client to panel | OAuth 2.1 with PKCE, or an access token. Only hashes are stored | One level: read, deploy or admin, and never more than the person behind it. A token can be limited to some sites. [More](mcp.md#access-levels-and-tokens) |
| 3 | GitHub to panel | A signature with a secret of your own GitHub App | A push starts a build on the server, or a finished run of GitHub Actions starts a deploy. So whoever may push to the branch of a site, or start its workflow, decides what it runs |
| 4 | Panel to its database | A password in the `.env` of the panel, on the same server | Everything the panel knows. Keys, tokens and environments in it are encrypted with the `APP_KEY` of that `.env` |
| 5 | Panel to a server | A key of its own for each server, and the host key that the server named when it was connected | The user `sokmo` |
| 6 | `sokmo` to root | sudo for `/usr/sbin/sokmo-agent` and nothing else as root | [The commands of the agent](agent-commands.md). Each one checks its request again. Those for a site compare it with a list that only root can change. A few change the whole server, such as its packages and settings |
| 7 | `sokmo` to the sites | sudo for a shell as any user of a site | Deploys, the app's own commands and its logs. **So the panel controls every site on its servers.** |
| 8 | Agent to the app | A Linux user for each site, and systemd units with limits that Sokmo writes | The app runs without root and cannot read sites of other users. Sites that you put under one user share their files and databases |
| 9 | App to its database | A login for this database only | Its own tables, and those of sites under the same user |
| 10 | Server and storage | Addresses that are signed for one backup and end by themselves | To send one backup, encrypted on the server first. For a restore and for the weekly test, to get one back, with the key for that file. The server never has the keys of your storage |
| 11 | Panel to storage | The keys you gave | It signs those addresses and deletes old backups. It also has the key that opens them, for a restore |
| 12 | Releases to you | Two signing keys: one for the panel, one for the packages of the agent. [Fingerprints](../SECURITY.md#panel-release-signatures) | New code as root on every server: the agent, through the daily updates or when the panel needs a newer one. The panel changes only when somebody presses **Update now** or runs the installer again |

## What follows from this

| If somebody has | They have | They do not have |
|---|---|---|
| The account of an owner or admin | Every site and server of the team | Other teams |
| The server of the panel, or its database together with its `.env` | Every site on every server, and the keys in the panel | A shell as root on servers with the agent |
| The database of the panel without its `.env` | Names, email and IP addresses, the diary, the output of deploys, and hashes of passwords and tokens | The keys, tokens and environments, which are encrypted |
| One app, through a fault in its own code | That app, its database and its files, and the same of every site under the same user | Sites of other users, and root. On a server shared with the panel: also not the `.env` of the panel, or the data in its tables |
| A way to root on a server | Everything on that server. When the panel runs there too, every site on every server | Without the panel on it: the other servers |
| The files in your storage | How large backups are and when they were made | What is in them |
| A signing key of Sokmo | What it signs: the agent, or the panel | |

So the server of the panel matters most. Sharing one server with your sites is simpler and costs less. A server of its own is safer.
In both cases let few people sign in there, and keep the [recovery file](backups.md#sokmo-itself) somewhere else.

An app and its build run code that you chose. A build on your own server runs beside your sites, as a user without rights to
them, but it can use the network. A build with GitHub Actions runs at GitHub. Build only code you trust.

## What belongs to a review

| Part | Where | Its version |
|---|---|---|
| The panel | [sokmo-io/sokmo](https://github.com/sokmo-io/sokmo): `src/`, `resources/`, `crates/sokmo-engine`, `sokmo-github`, `sokmo-mcp` | Settings → About, tag `v…` |
| The agent | `crates/sokmo-agent` and `crates/sokmo-engine` | `sokmo-agent version`, tag `agent-v…` |
| The installer, the updater and the way back in | `ops/install.sh`, `ops/update.sh`, `ops/provision`, `sokmo-rescue` | The tag of the panel |
| How releases are made | `.github/workflows/` of this repository | The tag of the panel |
| The packages of the agent | [sokmo-io/apt](https://github.com/sokmo-io/apt), with its workflows | Its commit |

What the parts send out is on [another page](connections.md), and what the panel keeps too: [data](data.md). The list of
all libraries with their versions comes with each release.
