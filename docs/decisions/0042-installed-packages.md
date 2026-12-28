# 0042: Installed packages for the next build

2026-12-28. For [#1082](https://github.com/sokmo-io/sokmo/issues/1082), after [0036](0036-builds-on-the-server.md).

**Decision.** After a build that ended well, the agent keeps the installed packages of the site (`vendor` and `node_modules`), packed into one file each. They are packed before any code of the app or of a package ran. The next build unpacks them when everything that decides about them is the same. For a frontend this is so with npm. When the agent is in doubt, it installs as before and says why.

**Why.** Most pushes change no package, and still each build installed 300 MB of them again.

Whole builds with the three starter kits, npm, Ubuntu 24.04, 2 processors, 4 GB, a limit of 1,500 MB. The middle one of three, in seconds:

| | React | Vue | Svelte |
| --- | --- | --- | --- |
| The same packages, before | 24.5 | 33.7 | 39.5 |
| **The same packages, now** | **15.4** | **17.4** | **31.2** |
| Another lock file, before | 25.8 | 30.7 | 40.0 |
| Another lock file, now | 27.4 | 31.5 | 43.7 |
| The first build, before | 36.0 | 41.1 | 51.3 |
| The first build, now | 35.2 | 40.4 | 51.2 |

What is left is mostly the build script itself. A build with new packages takes 1 to 4 seconds more, because it packs them. The release is the same, file for file. The most memory of a build is the same too, because the build script needs it.

## Where they are

`installed/<site>` in the folder of the builds has `php-<sum>.tar.zst` and `frontend-<sum>.tar.zst`, and beside each a small file (`php.json`, `frontend.json`) that names it. The folder is root's. A build sees only the packed file, only to read, and only in the step that unpacks it.

- **One packed file, not a folder.** A copy of the folder took 6 to 7 seconds when the disk had to read its 16,000 to 24,000 files, and unpacking takes 1 to 1.5 seconds. The file has 65 to 80 MB in place of 300 MB. Its sum is checked before each use, which nobody can do as fast for a folder. So no copy that shares blocks with the first is needed, and no link of any kind is between what is kept and a build.
- **A cut leaves the old one or the new one.** The new file gets its place first, and then the small file names it. What no small file names goes when the build ends, and before the next one.
- **Only a build that ended well** brings new ones. A build that fails leaves what is kept as it was, unless it was damaged or did not work: then it goes at once.
- **The agent unpacks them itself** (`sokmo-agent build unpack`), as the user of builds, with the code that unpacks a commit. It takes files, folders and links that stay inside, and nothing else. The `tar` of Ubuntu 26.04 cannot do it in a step: since a security update it opens files with `openat2`, and the limits of a step turn that call off.

## Nothing of a build gets in

- **PHP.** Composer gets the packages without scripts and plugins, as before. `vendor` is packed in that same step.
- **JavaScript.** npm works in a folder of its own that has only `package.json`, the lock file and `.npmrc`. It runs no script (`npm ci --ignore-scripts`), and its step does not see the app. The result is packed, and then moves into the app. There `npm rebuild` runs the scripts of those packages that have one, in each build again. These are the two parts that `npm ci` has too: with npm 8 to 12 the files were the same, byte for byte. With another npm, nothing is kept.
- **The scripts of packages** change nothing for later: they see neither the packed file nor the downloads that npm keeps.
- **An npm that the app names** is fetched anew for the step that packs. Its downloads could come from an install of before in which scripts could write, and no lock file has a sum for it.
- **Links.** When a link in the packages leads out of their folder, a file has a second name, or there is something else than files, folders and links, they are not kept.
- **Composer looks at what it gets.** It runs also after unpacking, compares the packages with the lock file and with the PHP of the server, and installs what is missing.

## What has to be the same

| | PHP | JavaScript |
| --- | --- | --- |
| Files of the app, whole | `composer.json`, `composer.lock`, `auth.json` | `package.json`, `package-lock.json` or `npm-shrinkwrap.json`, `.npmrc` |
| Programs | PHP (8.4) and its extensions folder, Composer (exact) | Node.js (exact), npm (exact) |
| Also | the kind of processor, the sign-in for private packages | the kind of processor |

A change of a comment in one of these files installs anew too. That costs seconds. The other way round would cost a wrong release.

## When nothing is kept

The report has one word for it, for each of the two kinds, and `Packages::message` has the sentence.

- **`own_command`**: the site has its own install command. Nobody but its author knows what it goes by.
- **`no_lock_file`**: each install can bring other versions.
- **`package_manager`**: pnpm, Yarn and Bun, or an npm that was not compared. With the downloads that they keep, pnpm took 0.5 seconds, Bun 0.2 and Yarn 4 1.6. Their stores and links would make it unsafe for no gain.
- **`own_files`**: packages in the code of the app: workspaces, `file:`, a patch, a `path` repository, a `vendor` in Git.
- **`scripts`**: the app runs commands of its own while packages are installed (`postinstall`, `prepare`, `pre-install-cmd` and the like). They can read and change anything.
- **`unclear`**: a package without a sum or from Git, an old lock file (version 1), an optional package with a script, two lock files, or a file that the agent cannot read.
- **`disk_space`**, **`asked`**: see below.

**When the way of its own does not work**, npm installs in the app as before, in the same build. So an app whose `.npmrc` names a file of the app still builds. Reasons that the usual way has too end the build at once: a lock file that does not match, a missing sign-in, no network, too little memory.

## Room

- At most 250 MB, packed, for each kind and site. More is not kept, and the build goes on.
- All sites of a server together: a twentieth of the disk, at least 1 GB and at most 5 GB. The packages that were not used for the longest time go first.
- Before each build, what is kept also goes until the largest build has its room. A server short of disk keeps nothing, so this is never the reason that a build does not begin.
- The packages of a site go with the site.
- **`fresh`** in the request: the build uses nothing that is kept, and first removes it, also the downloads. It is the way out when somebody doubts it.

## Less memory on a small server

With 2 GB or less, the build script begins with `MALLOC_ARENA_MAX=2`, `RAYON_NUM_THREADS=1`, `TOKIO_WORKER_THREADS=1` and, from Node.js 20 on, `NODE_OPTIONS=--max-semi-space-size=2`.

Memory of the build script without the file cache, in MB, and its time. The range of three runs with a limit of 1,500 MB:

| | Without | With | Time without | Time with |
| --- | --- | --- | --- | --- |
| React, Vite with Rolldown | 539 to 558 | 429 to 441 | 2.9 to 3.2 s | 3.2 to 3.4 s |
| Vue, the same | 759 to 776 | 601 to 627 | 5.8 to 7.8 s | 6.1 to 8.5 s |
| Svelte, the same | 868 to 882 | 713 to 718 | 15.3 to 16.1 s | 16.3 to 18.1 s |
| React, Vite 7 with esbuild and Rollup | 602 to 669 | 484 to 524 | 14.9 to 15.9 s | 17.1 to 17.6 s |
| Laravel Mix with webpack | 652 to 709 | 506 to 531 | 31.9 to 37.3 s | 38.7 to 41.6 s |

So it is a fifth less memory for a tenth more time. It decides at the edge: with a limit of 500 MB, React builds only with these values, and so does Mix with 600 MB. Vue and Svelte still need more than 600 MB.

- **Only the build script gets them,** and only as what it begins with. A value in the script of the app, in its `.npmrc` or in the build command of the site comes later and counts.
- **Node.js before 18.20 ends with an error** when it finds the last one, so it is left out before 20.
- **On a larger server nothing is set,** because time is worth more there.

## Not covered

- The lock file says which packages have scripts. When it says it wrong, the script does not run. npm writes it right, a person who changes it by hand may not.
- An exact version of PHP (8.4.1 and 8.4.2) counts as the same. Composer looks again at what the packages ask for.
- After an upgrade of Ubuntu the packages are still used. They are as they came from their registry, and what a script builds for the system is built in each build.

## Turned down

- **To keep `node_modules` as the build leaves it.** Shorter, but every package could then change what the next build gets.
- **A folder, with links or blocks that both share.** Slower with a cold disk, and a hard link would let a build write into what is kept.
- **To keep what the build script writes** (`node_modules/.vite` and the like). It is made by code of strangers.
