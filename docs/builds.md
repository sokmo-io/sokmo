# Builds on your own server

A Laravel PHP app can be built on the server where it runs. You push, the server gets the code, installs the packages and
puts the release live. You need no workflow file in the repository.

**A build runs the app's own code and that of its packages on this server, so only build code you trust.**

It is the choice **On this server** under **Where it is built**, when you create a site and later in
**Settings → Build**. It needs sokmo-agent 0.17.0, and 0.19.0 for an app with a React, Vue or Svelte frontend. Sokmo
updates the agent by itself before such a build. GitHub Actions stays the other choice, and nothing changes for sites that
use it.

## Which apps

| App | On its server |
|---|---|
| Laravel PHP, the frontend needs no build | Yes |
| Laravel PHP with React, or another `build` script in `package.json` | Yes. A server with 1 GB of memory is enough for the React starter kit, and a large app can need more |
| Laravel PHP with Vue or Svelte | Yes, on a server with 2 GB of memory. On 1 GB the starter kits come close to the limit |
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
4. **Install JavaScript packages** with npm, pnpm, Yarn or Bun. Only for an app with a frontend.
5. **Build the frontend** with the `build` script of `package.json`. Only for an app with a frontend.
6. **Check and pack** the release.

Then the deploy goes on as always: migrate, switch, restart, health check, and back when the check fails. Until the switch,
visitors have the old release. You see each step and what it prints on the page of the deploy.

To see the code, select the short commit hash. It opens the commit in the site's repository in a new tab.
Where the row opens a deploy, use the arrow beside the hash instead. It appears when you point at it or
reach it with Tab, and stays visible on a touch screen. Hashes in charts, buttons and dialog titles stay
plain text. A site without a repository has no link to the commit.

**See the error** takes you to the first error Sokmo recognises in the command that failed. The **Errors**
filter leaves out progress messages, stack frames and Sokmo’s own explanation. If no line explains the failure,
the page still shows Sokmo’s explanation when it has one. **See the failed step** takes you to the beginning
of that step. Only a deploy can offer **Add to environment**, because a build cannot read the site’s `.env`.

For a PHP app, **Run migrations and optimize** runs `php artisan migrate`, `php artisan optimize` and
`php artisan storage:link` in order. If a command fails, the deploy page, the message, the Diary and the log for agents
name it. When one of the last two fails, `php artisan migrate` had ended well, and what it changed in the database
stays.

PHP gets the new release before your visitors do, so the first ones do not wait while it is compiled. After the deploy PHP
goes on as it is. It reloads only when it has to, such as when its memory for code gets full or its settings changed, and
the log says why. This needs sokmo-agent 0.19.0.

If a site moved, wait for any builds on its old server to finish before removing that server.
You can still read the results and logs on the site afterwards.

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
| Memory | 600 MB, and 1 GB for an app with a frontend. You can choose from 400 MB to 4 GB. When a server has less, Sokmo suggests less |
| Disk | A tenth of the disk stays free, at least 1 GB and at most 5 GB |
| Time | 15 minutes |
| Kept packages | 500 MB of PHP packages and 1,000 MB of JavaScript packages for each site, so the next build is faster |
| Installed packages | Up to 250 MB of each kind, packed. When a push changes no package, the next build unpacks them in a second or two and does not install them again. Only with npm and Composer |

When memory or disk gets short, the build ends and no site does. The page says what was missing and has one button for it,
such as more memory and the same commit again.

**Settings → Build** says the most memory that one of the last five good builds used. A build with kept packages takes less
than one that installs them all, so the last build alone would say too little.

### Why one build is quicker than another

Your app uses packages: code that other people wrote, such as Laravel or React. Installing them takes most of the time of a
build. So the server keeps the packages of a good build, and later builds use them again when nothing about them changed.

There is nothing to set. The page of each deploy says what happened, under its steps, for PHP packages and for JavaScript
packages:

| The page says | What it means |
|---|---|
| Used the packages kept from an earlier build | You pushed new code, and the list of packages is the same. This is the quick way |
| This build had to install all packages, and a reason | For example, you added a package, or the site got another PHP version. It is no fault. The next build can be quick again |

It says nothing when the server has a sokmo-agent before 0.19.0.

Is a package missing, or does one act oddly, although your code is right? Open the page of the last deploy, press **⋯** and
then **Build without kept packages**. Sokmo removes the kept packages of the site and builds the same commit again with all
of them installed. When that build fails or you stop it, **Build again** leaves the kept packages out too. The entry is
only there when the last build used kept packages.

## The frontend

A frontend is the part of your app that is written in JavaScript, for example with React, Vue or Svelte. A browser cannot
read it as you wrote it, so **Node.js** and a **package manager** turn it into files that it can. Your server gets both by
itself, and visitors never use them: Node.js is there for the build and not for your running app.

You choose nothing. Sokmo reads your code for each build, and **Settings → Build** shows what it found and where:

| | Where Sokmo looks | When your code says nothing |
|---|---|---|
| Node.js | `.nvmrc`, `.node-version`, then `engines.node` in `package.json` | 26, the newest long-term version |
| Package manager | `packageManager` in `package.json`, then the lock file | npm |
| Install packages | Whether the lock file is there | `npm install` |
| Build | The `build` script in `package.json` | There is no frontend to build |

Your code can also ask for a range, such as `>=22`. Then the build takes the newest long-term version that fits, and the page
says so. For a narrow range, such as `~24.11`, it takes one release that is surely in it: `24.11.0`. When Sokmo finds no
version for what your code asks, it takes the newest long-term one, and the page and the log of the build say that.

**Change** lets you choose Node.js 26, 24 or 22 and npm, pnpm, Yarn or Bun yourself. Sokmo takes each small update of
the version, with fixes for its security. An exact version in your code, such as `24.11.1`, stays exactly that.

Only owners and admins change these. The live site changes only when the next build works.

### npm ci and npm install

A lock file is a list with the exact version of each package. npm writes it on your computer, with the name
`package-lock.json`.

| Command | What it does |
|---|---|
| `npm ci` | Installs exactly the versions in the lock file, so the server gets what you tested |
| `npm install` | May take newer versions than you tested |

When your code has a lock file, Sokmo fills in `npm ci`, or the same for pnpm, Yarn and Bun. When it has none, it fills in
`npm install`. To get a lock file, run `npm install` on your computer and push `package-lock.json`.

### A server with little memory

The React starter kit builds on a server with 1 GB of memory. Vue and Svelte need more: on 1 GB their starter kits come
close to the limit, so Sokmo suggests GitHub Actions or a server with 2 GB before the first build. A large app can need more
than its starter kit. You can still choose the server and try it: when the memory is not enough, the build ends and the
live site stays.

## What a build cannot reach

A build runs as a user of its own. It does not see your sites, their `.env`, their databases, the agent or other builds. It
cannot connect to this server or to private networks, and it cannot open a port.

It can reach the internet, because packages come from many places. So a bad package could send the code of your app away, or
change the release that goes live. That is also true in GitHub Actions.

## Values for the browser

A key that begins with `VITE_` is written into the JavaScript when the frontend is built, so a browser gets a change of it
only with the next build. Everybody who opens the site can read a value that is in a build.

**When the server builds the frontend,** it gets these keys from the site's **Environment** by itself, and no others. Change
the value there and press **Deploy**. `VITE_APP_NAME="${APP_NAME}"` works as in your `.env`: the value of `APP_NAME` is
filled in. So a change of `APP_NAME` needs a new build too, and the page tells you.

A key that is marked **Secret** stays out. At most 100 keys with 32 KB go along, and a name can have 100 letters, digits
and underscores. The page and the log of the build say which key stays out and why.

**When GitHub Actions builds the frontend,** it does not see the site's **Environment**: put the value into the build file
on GitHub, at the step that builds the JavaScript. In a file from Sokmo it is **Build frontend**.

**When you push the built files yourself,** change the value where you run `npm run build` and push the new files.

Sokmo warns about a key that is marked **Secret** and leaves it out of the lines to copy. A new key is Secret when its name
sounds like one, unless a service made it for the browser, such as `VITE_GOOGLE_MAPS_API_KEY`. If the warning is wrong, save
the key as **Config**. After you remove a Secret key, or mark a key as Secret, a warning stays until the next release: if the
value was in the build, it is still in the live JavaScript.

```yaml
- name: Build frontend
  env:
      VITE_API_URL: 'https://api.example.com'
  run: |
```

## Your own commands

Three commands under **Settings → Build** are yours to change, and two more for an app with a frontend. **Back to …** below a command undoes it.

| Command | When it runs | When it fails |
|---|---|---|
| PHP packages | After the packages are there, in place of `composer install` with its scripts. It has no `.env` and no database | There is no release, and the site stays as it is |
| JavaScript packages | In place of `npm ci` or `npm install`. It may reach the internet and gets no value of the site | There is no release, and the site stays as it is |
| Build of the frontend | In place of `npm run build`. It gets the values that begin with `VITE_` | There is no release, and the site stays as it is |
| Before going live | In the new release, after its migrations, as the user of the site | The old release stays live. The migrations ran already |
| After going live | In the live release, as the user of the site | The new release stays live, and the page warns you |

**Before going live** and **After going live** also run when GitHub Actions builds the site. Only owners and admins see and change commands, because a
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
| It needed more memory than it may use | **Allow 1.2 GB and build again**: the button names more memory than before, when the server can give that |
| The server has too little free memory or disk | Wait until it is quieter or free some space, or build with GitHub Actions |
| The new release needs an extension | **Add it and build again** |
| A package needs a sign-in | Add it under **Sign-in for private packages** |
| `composer.lock` does not fit `composer.json` | Run `composer update` on your computer and push both files |
| `package-lock.json` does not fit `package.json` | Run `npm install` on your computer and push `package-lock.json` |
| A JavaScript package needs a sign-in | Build with GitHub Actions. A server cannot give this sign-in yet |
| This version of Node.js does not exist | Correct it in your code, or choose another one in **Settings → Build** |
| Node.js needs a small package that the server does not have | Run `apt install libatomic1` on the server, then deploy again |
| Sokmo could not read the frontend from GitHub | **Build again** |
| Nothing, but a package is missing or acts oddly | **⋯**, then **Build without kept packages** |
| It was cut off | **Build again**. A restart of the server ends a build |
| The server has a user `sokmo-build` that Sokmo did not make | Rename or remove that user on the server |
| A site on the server has the name `sokmo-build` | Build with GitHub Actions. Only sites from before builds existed can have it |

## Go back to GitHub Actions

Choose **GitHub Actions** in **Settings → Build** and add the workflow file that the page shows. The next push builds there.
The live release stays until then. A run of GitHub Actions that is still going when you change the other way is left out.
If a push was waiting for the server when you went back and it does not go live, press **Deploy now**.

Why it works like this: [decision 0036](decisions/0036-builds-on-the-server.md).
