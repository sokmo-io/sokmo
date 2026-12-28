//! Runs the script of each step as it is, with the folders that its unit gets and nothing else of the build. Small
//! programs stand in the place of npm, Composer and PHP. A folder that a unit can only read is one that nobody
//! can write to here either.

use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};

use super::*;

/// The app of the next builds, and what its programs do.
#[derive(Default)]
pub struct App {
    pub files: RefCell<BTreeMap<&'static str, String>>,
    /// Runs in `npm run build`, with rights to do what it wants.
    pub build: Cell<&'static str>,
    /// Runs in `npm ci`, alone or in the app.
    pub install: Cell<&'static str>,
    pub refuses: Cell<Option<Refuses>>,
    /// Somebody looked while the disk was short.
    pub short: Cell<bool>,
}

impl App {
    /// The room on the disk. A step writes its MiB into `free`, and into `free-later` what is free again when the
    /// packed packages are gone. Only after somebody saw the first number: a step writes both before it packs.
    pub fn room(&self, builds: &Path, mut room: Room) -> Result<Room> {
        let [now, later] = ["free", "free-later"].map(|name| builds.join(name));
        let packed = |part: &str| builds.join(format!("work/{ID}/keep-{part}/packages.tar.zst")).exists();
        if self.short.get() && !packed("vendor") && !packed("node_modules") {
            self.short.set(false);
            fs::rename(&later, &now)?;
        }
        let Ok(free) = fs::read_to_string(now) else {
            return Ok(room);
        };
        room.free = free.trim().parse::<u64>()? * MIB;
        self.short
            .set(fs::read_to_string(later).is_ok_and(|later| later != free));
        Ok(room)
    }
}

/// A program that systemd or the server does not start.
#[derive(Clone, Copy)]
pub struct Refuses {
    /// The call has both.
    pub call: [&'static str; 2],
    /// What systemd-run gives back. Without it, not even that one starts.
    pub code: Option<i32>,
    /// Nothing starts any more after it, as when somebody stops the build.
    pub for_good: bool,
}

const NPM: &str = r#"#!/bin/bash
echo "npm $* | $(ls -A | sort | tr '\n' ' ')"
case "$1" in
--version) echo 11.6.0 ;;
ci)
    . "$FAKES/install"
    rm -rf node_modules; mkdir -p node_modules/.bin node_modules/esbuild
    cp package-lock.json node_modules/from; echo clean >node_modules/esbuild/state
    ln -s ../esbuild/state node_modules/.bin/esbuild
    . "$FAKES/after"
    case "$*" in *--ignore-scripts*) ;; *) echo ran >>node_modules/esbuild/state ;; esac ;;
rebuild)
    [ -f "$FAKES/no-rebuild" ] && { . "$FAKES/no-rebuild"; exit 1; }
    echo ran >>node_modules/esbuild/state ;;
run) echo "state $(cat node_modules/esbuild/state | tr '\n' ' ')"; . "$FAKES/build" ;;
esac
"#;

const COMPOSER: &str = r#"#!/bin/bash
echo "composer $* | $([ -f vendor/acme/state ] && cat vendor/acme/state)"
[ -f "$FAKES/composer-fails" ] && { echo "Your lock file does not contain a compatible set of packages."; exit 2; }
mkdir -p vendor/acme; [ -f vendor/acme/state ] || echo clean >vendor/acme/state
case "$*" in *--no-autoloader*) ;; *) echo made >vendor/autoload.php ;; esac
"#;

impl Machine {
    /// A machine whose app can be kept.
    pub fn real() -> Self {
        let machine = Self::new();
        let fakes = machine.dir.path().join("fakes");
        fs::create_dir(&fakes).unwrap();
        for (name, text) in [
            ("npm", NPM),
            ("composer", COMPOSER),
            ("php", "#!/bin/sh\necho PHP 8.5.14\n"),
        ] {
            fs::write(fakes.join(name), text).unwrap();
            fs::set_permissions(fakes.join(name), Permissions::from_mode(0o755)).unwrap();
        }
        fs::write(fakes.join("after"), "").unwrap();
        machine.has("artisan", "");
        machine.has("public/index.php", "");
        machine.has("composer.json", "{}");
        machine.has("composer.lock", r#"{"packages":[]}"#);
        machine.has("package.json", r#"{"scripts":{"build":"vite build"}}"#);
        machine.has("package-lock.json", &lock("1.0.0"));
        machine.app.replace(true);
        machine
    }

    pub fn has(&self, name: &'static str, text: &str) {
        self.real.files.borrow_mut().insert(name, text.into());
    }

    pub fn fakes(&self, name: &str) -> PathBuf {
        self.dir.path().join("fakes").join(name)
    }

    /// One build of the app as it is now.
    pub fn deploy(&self) -> JobStatus {
        self.deploy_with(|_| {})
    }

    pub fn deploy_with(&self, edit: impl FnOnce(&mut BuildWork)) -> JobStatus {
        self.calls.take();
        let _ = fs::remove_file(self.dir.path().join(format!("jobs/{ID}.log")));
        self.build(|work| {
            work.frontend = Some(node::frontend("24"));
            edit(work);
        })
    }

    pub fn refused(&self, call: &str) -> Result<Option<i32>> {
        let Some(refuses) = self.real.refuses.get() else {
            return Ok(None);
        };
        if !refuses.call.iter().all(|part| call.contains(part)) {
            return Ok(None);
        }
        if refuses.for_good {
            let call = ["", ""];
            self.real.refuses.set(Some(Refuses { call, ..refuses }));
        }
        ensure!(refuses.code.is_some(), "Resource temporarily unavailable");
        Ok(refuses.code)
    }

    pub fn run_really(&self, args: &[&str], input: &[u8], hear: Hear) -> Result<Option<i32>> {
        let mut places: Vec<(String, String, bool)> = Vec::new();
        for arg in args {
            let (rest, writes) = match arg.strip_prefix("--property=BindPaths=") {
                Some(rest) => (rest, true),
                None => match arg.strip_prefix("--property=BindReadOnlyPaths=") {
                    Some(rest) => (rest, false),
                    None => continue,
                },
            };
            if let Some((outside, inside)) = rest
                .split_once(':')
                .filter(|(_, inside)| inside.starts_with("/var/build"))
            {
                places.push((inside.into(), outside.into(), writes));
            }
        }
        // `/var/build/app` must not take the front of a longer name.
        places.sort_by_key(|(inside, ..)| std::cmp::Reverse(inside.len()));
        let real = |text: &str| {
            let mut text = text.replace("/usr/sbin/sokmo-agent build unpack", "tar -xf - --strip-components=1");
            for (inside, outside, _) in &places {
                text = text.replace(inside.as_str(), outside);
            }
            text
        };
        let app = PathBuf::from(real(APP));
        let at = args.iter().position(|arg| *arg == "--").unwrap();
        let command: Vec<_> = args[at + 1..].iter().map(|arg| real(arg)).collect();
        if command[0].ends_with("sokmo-agent") {
            for (name, text) in &*self.real.files.borrow() {
                fs::create_dir_all(app.join(name).parent().unwrap())?;
                fs::write(app.join(name), text)?;
            }
            return Ok(Some(0));
        }
        for (name, text) in [("build", self.real.build.get()), ("install", self.real.install.get())] {
            fs::write(self.fakes(name), text)?;
        }
        let closed: Vec<_> = places
            .iter()
            // The step that packs the app would pack the rights along, which a real unit does not change.
            .filter(|(inside, _, writes)| !writes && inside != APP)
            .map(|(_, outside, _)| outside)
            .collect();
        let lock = |mode: &str| {
            for path in &closed {
                if Path::new(path).starts_with(self.dir.path()) && Path::new(path).exists() {
                    Command::new("/bin/chmod").args(["-R", mode, path]).status().unwrap();
                }
            }
        };
        lock("a-w");
        let path = format!(
            "{}:{}",
            self.fakes("").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let mut child = Command::new(&command[0]);
        child
            .args(&command[1..])
            .current_dir(&app)
            .env_clear()
            .env("PATH", path)
            .env("FAKES", self.fakes(""))
            .stdin(Stdio::piped());
        let clean = sokmo_engine::job::readable_line;
        let done = listen::run_with(&mut child, input, Duration::from_millis(20), clean, hear);
        lock("u+w");
        Ok(done?.0.code())
    }
}

/// Where a program of this computer is.
pub fn program(name: &str) -> String {
    let found = Command::new("/usr/bin/which").arg(name).output().unwrap().stdout;
    String::from_utf8(found).unwrap().trim().to_owned()
}

/// A lock file with one package that has an install script.
pub fn lock(version: &str) -> String {
    serde_json::json!({ "lockfileVersion": 3, "packages": {
        "": { "name": "shop" },
        "node_modules/esbuild": {
            "version": version,
            "resolved": format!("https://registry.example.com/esbuild-{version}.tgz"),
            "integrity": "sha512-planted",
            "hasInstallScript": true
        }
    } })
    .to_string()
}
