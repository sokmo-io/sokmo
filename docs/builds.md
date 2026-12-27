# Builds on your own server

A Laravel PHP app can be built on the server where it runs. You push, the server gets the code, installs the packages and
puts the release live. You need no workflow file in the repository.

**A build runs the app's own code and that of its packages on this server, so only build code you trust.**

It is the choice **On this server** under **Where it is built**, when you create a site and later in
**Settings → Build**. It needs sokmo-agent 0.17.0. GitHub Actions stays the other choice, and nothing changes for sites
that use it.

## Which apps

| App | On its server |
|---|---|
| Laravel PHP, the frontend needs no build | Yes |
| Laravel PHP with a `build` script in `package.json` | Not yet: the server has no Node.js for it. Use GitHub Actions |
| Laravel PHP in a folder of the repository | Not yet |
| Rust and Go | No. A compiler needs more memory than most sites have |

Sokmo looks at the repository when you choose **On this server**, and says why an app cannot be built there. When GitHub
does not answer, the first build says it.

The copy of the code comes from GitHub. It has no submodules and no files in Git LFS, and a build says so before it starts.
It also leaves out what your `.gitattributes` marks with `export-ignore`.

## What happens after a push

1. **Get the code** of exactly this commit.
2. **Install PHP packages** with Composer. Nothing of your app runs in this step.
3. **Prepare the app** with the scripts of `composer.json`, or with your own build command.
4. **Check and pack** the release.

Then the deploy goes on as always: migrate, switch, restart, health check, and back when the check fails. Until the switch,
visitors have the old release. You see each step and what it prints on the page of the deploy.

A server builds one site at a time. The next one waits, and its page says for whom. When you push again while a build
waits, it takes the newest commit. When a build runs already, it goes on, and the newest push comes after it. A build that
you started yourself keeps its commit, and a push waits behind it. When you choose another branch for the site, a push to
the old one that still waits ends at once, also when you come back to that branch later.

When you put an existing release live and push after that, the push is built after your deploy, also when it sets the branch
back to an old commit. When a message about an earlier push comes late, code that the site had already stays away. New
code that was never on the site is still built.

Sometimes only GitHub knows which of two pushes is newer. When GitHub does not answer, that push waits and other sites go
on. After two hours its deploy fails and says so.

**Stop** on the page of the deploy ends a build. The live release is not touched and nobody gets an alert.

## What a build may use

Your sites come first. A build gets the processor and the disk when they leave some, and it has limits:

| | Limit |
|---|---|
| Memory | 600 MB, or what you choose from 400 MB to 4 GB. When a server has less, Sokmo suggests less |
| Disk | A tenth of the disk stays free, at least 1 GB and at most 5 GB |
| Time | 15 minutes |
| Kept packages | 500 MB for each site, so the next build is faster |

When memory or disk gets short, the build ends and no site does. The page says what was missing and has one button for it,
such as more memory and the same commit again.

## What a build cannot reach

A build runs as a user of its own. It does not see your sites, their `.env`, their databases, the agent or other builds. It
cannot connect to this server or to private networks, and it cannot open a port.

It can reach the internet, because packages come from many places. So a bad package could send the code of your app away, or
change the release that goes live. That is also true in GitHub Actions.

## Values for the browser

A key that begins with `VITE_` is written into the JavaScript when the frontend is built, so a browser gets a change of it
only with the next build. Everybody who opens the site can read a value that is in a build. No build sees the site's **Environment**: put the
value into the build file on GitHub, at the step that builds the JavaScript. In a file from Sokmo it is **Build frontend**.
A server installs only PHP packages, so there you change the value where you run `npm run build` and push the new files.

Sokmo warns about a key that is marked **Secret** and leaves it out of the lines to copy. A new key is Secret when its name
sounds like one, unless a service made it for the browser, such as `VITE_GOOGLE_MAPS_API_KEY`. If the warning is wrong, save
the key as **Config**. After you remove a Secret key, a warning stays until the next release: if the value was in the build,
it is still in the live JavaScript.

```yaml
- name: Build frontend
  env:
      VITE_API_URL: 'https://api.example.com'
  run: |
```

## Your own commands

Three commands under **Settings → Build** are yours to change. **Back to …** below a command undoes it.

| Command | When it runs | When it fails |
|---|---|---|
| PHP packages | After the packages are there, in place of `composer install` with its scripts. It has no `.env` and no database | There is no release, and the site stays as it is |
| Before going live | In the new release, after its migrations, as the user of the site | The old release stays live. The migrations ran already |
| After going live | In the live release, as the user of the site | The new release stays live, and the page warns you |

The last two also run when GitHub Actions builds the site. Only owners and admins see and change commands, because a
command can hold a password. The Diary says which one changed and never what is in it. The log says that your command runs,
and hides its text. What the command itself prints is in the log.

## Private packages

Paste your `auth.json` under **Sign-in for private packages**. Sokmo keeps it encrypted and never shows it again. Only the
step that downloads packages gets it. No command and no package of the app sees it, and it is taken out of the log.

## Composer

The server gets Composer 2 from getcomposer.org with its first build, and checks it against the published SHA-256. After
that it stays up to date by itself: once a day a build looks for a newer version, takes it and keeps the one from before.
The log of the build names the version, and says so when the build brought a newer one. When getcomposer.org does not
answer, the build goes on with the version that is there. That costs it 30 seconds at most, and the next look comes after
an hour. A new major version is never taken by itself.

The **Updates** page of the server shows the version and who decides about it:

| The page says | What it means |
|---|---|
| Kept up to date by itself | Builds take each new version of Composer 2 |
| Stays at 2.10.1, because somebody chose it | You or a teammate went back, and no build changes it. **Keep up to date** takes the newest version that the page shows and ends this |

A Composer that you installed yourself is not used and not changed.

## When it does not work

| The page says | What helps |
|---|---|
| It needed more memory than it may use | **Allow 1.2 GB and build again**: the button names twice the memory of before, when the server can give that |
| The server has too little free memory or disk | Wait until it is quieter or free some space, or build with GitHub Actions |
| The new release needs an extension | **Add it and build again** |
| A package needs a sign-in | Add it under **Sign-in for private packages** |
| `composer.lock` does not fit `composer.json` | Run `composer update` on your computer and push both files |
| It was cut off | **Build again**. A restart of the server ends a build |
| The server has a user `sokmo-build` that Sokmo did not make | Rename or remove that user on the server |
| A site on the server has the name `sokmo-build` | Build with GitHub Actions. Only sites from before builds existed can have it |

## Go back to GitHub Actions

Choose **GitHub Actions** in **Settings → Build** and add the workflow file that the page shows. The next push builds there.
The live release stays until then. A run of GitHub Actions that is still going when you change the other way is left out.
If a push was waiting for the server when you went back and it does not go live, press **Deploy now**.

Why it works like this: [decision 0036](decisions/0036-builds-on-the-server.md).
