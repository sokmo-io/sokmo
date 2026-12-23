//! Runs the shell steps of the build workflows Sokmo gives out, with stand-in compilers.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use sokmo_engine::target::parse_built_with;

const RUST: &str = include_str!("../../ops/github-actions/deploy-rust.yml");
const GO: &str = include_str!("../../ops/github-actions/deploy-go.yml");
const PHP: &str = include_str!("../../ops/github-actions/deploy-php.yml");

/// An app's repository and the machine that builds it, in a folder of their own.
struct Runner {
    root: PathBuf,
    path: String,
}

impl Runner {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("sokmo-workflow-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for dir in ["bin", "app/public/build", "app/resources/views"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        fs::write(root.join("app/public/build/manifest.json"), "{}").unwrap();
        let path = format!(
            "{}:{}",
            root.join("bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        Self { root, path }
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(self.root.join("app"))
            .env("PATH", &self.path)
            .env("BINARY_NAME", "shop")
            .env("RUNNER_TEMP", &self.root)
            .env("NPM_BUILD_SCRIPT", "build")
            .env("RUSTUP_HOME", self.root.join("rustup"))
            // An answer from the network would hide a wrong choice.
            .env("RUSTUP_AUTO_INSTALL", "0")
            // `cargo test` sets it, and it would win over the repository's file.
            .env_remove("RUSTUP_TOOLCHAIN");
        command
    }

    /// Runs the steps that build, check and package, as GitHub does: each in `bash -e`.
    fn build(&self, workflow: &str) {
        for step in ["Build binary", "Check the build", "Package"] {
            let output = self.step(workflow, step);
            assert!(output.status.success(), "{step}: {output:?}");
        }
    }

    fn step(&self, workflow: &str, step: &str) -> Output {
        self.command("bash")
            .args(["-e", "-c", &script(workflow, step)])
            .output()
            .unwrap()
    }

    fn released(&self, file: &str) -> String {
        self.tar(&["-xzOf", "dist/release.tar.gz", &format!("./{file}")])
    }

    fn tar(&self, args: &[&str]) -> String {
        let output = self.command("tar").args(args).output().unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    }

    fn write(&self, file: &str, contents: &str) {
        let file = self.root.join("app").join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, contents).unwrap();
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn program(path: &Path, body: &str) {
    fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// The `run` of a named step.
fn script(workflow: &str, step: &str) -> String {
    let mut lines = workflow
        .lines()
        .skip_while(|line| line.trim() != format!("- name: {step}"))
        .skip(1)
        .take_while(|line| !line.trim_start().starts_with("- "));
    let run = lines
        .find_map(|line| line.trim().strip_prefix("run: "))
        .unwrap_or_else(|| panic!("no step {step}"));
    if run == "|" {
        lines.collect::<Vec<_>>().join("\n")
    } else {
        run.to_owned()
    }
}

/// A runner with a stable Rust as its default and an older version beside it, or `None` without rustup.
fn rust_runner(name: &str) -> Option<Runner> {
    let runner = Runner::new(name);
    let Ok(rustc) = Command::new("rustc").arg("-vV").output() else {
        return None;
    };
    let rustc = String::from_utf8(rustc.stdout).unwrap();
    let host = rustc.lines().find_map(|line| line.strip_prefix("host: ")).unwrap();
    for (toolchain, version) in [("stable", "1.100.1"), ("1.90.0", "1.90.0")] {
        let bin = runner.root.join(format!("rustup/toolchains/{toolchain}-{host}/bin"));
        fs::create_dir_all(&bin).unwrap();
        program(
            &bin.join("rustc"),
            &format!("echo 'rustc {version} (1159e78c4 2026-01-01)'"),
        );
        program(
            &bin.join("cargo"),
            &format!(
                "[ \"$*\" = 'build --release --locked' ] || exit 1\n\
                 mkdir -p target/release\n\
                 echo 'compiled by {version}' > target/release/shop\n\
                 chmod +x target/release/shop"
            ),
        );
    }
    // What dtolnay/rust-toolchain@stable does once its toolchain is there.
    let stable = runner.command("rustup").args(["default", "stable"]).output();
    if !stable.is_ok_and(|output| output.status.success()) {
        assert!(std::env::var_os("CI").is_none(), "CI needs rustup for this test");
        eprintln!("rustup is not installed; skipping");
        return None;
    }
    Some(runner)
}

#[test]
fn a_rust_toolchain_file_wins_over_the_stable_rust_the_workflow_installs() {
    assert!(RUST.contains("- uses: dtolnay/rust-toolchain@stable") && !RUST.contains("RUSTUP_TOOLCHAIN"));
    let Some(runner) = rust_runner("pinned") else { return };
    fs::write(
        runner.root.join("app/rust-toolchain.toml"),
        "[toolchain]\nchannel = \"1.90.0\"\n",
    )
    .unwrap();

    runner.build(RUST);

    assert_eq!(runner.released("shop"), "compiled by 1.90.0\n");
    let built_with = runner.released(".sokmo-built-with");
    assert_eq!(parse_built_with(built_with.trim_end()), Some("Rust 1.90.0"));
}

#[test]
fn a_rust_app_without_a_toolchain_file_is_built_with_stable() {
    let Some(runner) = rust_runner("stable") else { return };

    runner.build(RUST);

    assert_eq!(runner.released("shop"), "compiled by 1.100.1\n");
    assert_eq!(runner.released(".sokmo-built-with"), "Rust 1.100.1\n");
}

#[test]
fn a_rust_release_has_the_translations_of_the_app() {
    let Some(runner) = rust_runner("lang") else { return };

    runner.build(RUST);
    assert!(!runner.tar(&["-tzf", "dist/release.tar.gz"]).contains("./lang"));

    runner.write("lang/ms.json", r#"{"Welcome":"Selamat datang"}"#);
    runner.build(RUST);
    assert_eq!(runner.released("lang/ms.json"), r#"{"Welcome":"Selamat datang"}"#);
}

#[test]
fn a_go_release_names_the_version_inside_its_binary() {
    let runner = Runner::new("go");
    for (inside, expected) in [
        ("1.27.1", "Go 1.27.1"),
        ("1.27.1 X:jsonv2", "Go 1.27.1"),
        ("1.28rc1", "Go 1.28rc1"),
    ] {
        program(
            &runner.root.join("bin/go"),
            &format!(
                "case \"$*\" in\n\
                   'build -trimpath -o shop .') echo binary > shop; chmod +x shop ;;\n\
                   'version shop') echo 'shop: go{inside}' ;;\n\
                   *) exit 1 ;;\n\
                 esac"
            ),
        );

        runner.build(GO);

        let built_with = runner.released(".sokmo-built-with");
        assert_eq!(built_with, format!("{expected}\n"));
        assert_eq!(parse_built_with(built_with.trim_end()), Some(expected));
    }
}

#[test]
fn an_app_without_a_frontend_is_built_without_a_public_folder() {
    let go = Runner::new("go-plain");
    program(
        &go.root.join("bin/go"),
        "case \"$*\" in\n\
           'version shop') echo 'shop: go1.27.1' ;;\n\
           *) echo binary > shop; chmod +x shop ;;\n\
         esac",
    );
    fs::remove_dir_all(go.root.join("app/public")).unwrap();
    go.build(include_str!("../fixtures/build-files/go-no-frontend.yml"));
    assert_eq!(go.released("shop"), "binary\n");

    let Some(rust) = rust_runner("rust-plain") else { return };
    fs::remove_dir_all(rust.root.join("app/public")).unwrap();
    rust.build(include_str!("../fixtures/build-files/rust-no-frontend.yml"));
    assert_eq!(rust.released("shop"), "compiled by 1.100.1\n");
}

/// A Laravel PHP app whose Composer and npm write what the real ones do, and what they were given.
fn php_runner(name: &str) -> Runner {
    let runner = Runner::new(name);
    program(
        &runner.root.join("bin/composer"),
        "[ \"$1\" = config ] && { echo \"$RUNNER_TEMP/home\"; exit; }\n\
         echo \"$* auth=${COMPOSER_AUTH-none} saved=$(cat \"$RUNNER_TEMP/home/auth.json\" 2>/dev/null)\" >> \"$RUNNER_TEMP/composer.log\"\n\
         mkdir -p vendor && echo '<?php' > vendor/autoload.php",
    );
    program(&runner.root.join("bin/php"), "echo 'PHP 8.5.14'");
    fs::create_dir_all(runner.root.join("home")).unwrap();
    fs::write(runner.root.join("home/auth.json"), "token").unwrap();
    for file in [
        "artisan",
        "app/Models/User.php",
        "public/index.php",
        "routes/web.php",
        "storage/logs/laravel.log",
        ".git/config",
        ".github/workflows/sokmo.yml",
        "node_modules/vite/index.js",
        "vendor/acme/pdf/storage/font.ttf",
        ".env",
        ".env.production",
        "auth.json",
        "public/hot",
        "bootstrap/app.php",
        "bootstrap/cache/config.php",
        "bootstrap/cache/routes-v7.php",
        "bootstrap/cache/packages.php",
    ] {
        runner.write(file, file);
    }
    std::os::unix::fs::symlink(
        runner.root.join("app/storage/app/public"),
        runner.root.join("app/public/storage"),
    )
    .unwrap();
    runner
}

#[test]
fn a_php_release_holds_the_app_and_nothing_private() {
    let runner = php_runner("php");
    runner.write("vite.config.js", "export default {}");

    for step in [
        "Install PHP packages",
        "Prepare PHP packages",
        "Check the build",
        "Package",
    ] {
        let output = runner.step(PHP, step);
        assert!(output.status.success(), "{step}: {output:?}");
    }

    let archive = runner.root.join("release.tar.gz").display().to_string();
    let list = runner.tar(&["-tzf", &archive]);
    let held = |file: &str| list.lines().any(|line| line == format!("./{file}"));
    for file in [
        "artisan",
        "app/Models/User.php",
        "public/index.php",
        "public/build/manifest.json",
        "vendor/autoload.php",
        "vendor/acme/pdf/storage/font.ttf",
        "bootstrap/cache/packages.php",
        ".sokmo-built-with",
    ] {
        assert!(held(file), "{file} is missing:\n{list}");
    }
    for file in [
        ".env",
        ".env.production",
        "auth.json",
        "public/hot",
        "public/storage",
        "storage/logs/laravel.log",
        ".git/config",
        ".github/workflows/sokmo.yml",
        "node_modules/vite/index.js",
        "bootstrap/cache/config.php",
        "bootstrap/cache/routes-v7.php",
    ] {
        assert!(!held(file), "{file} is in the release:\n{list}");
    }
    let built_with = runner.tar(&["-xzOf", &archive, "./.sokmo-built-with"]);
    assert_eq!(parse_built_with(built_with.trim_end()), Some("PHP 8.5.14"));
}

#[test]
fn a_php_build_without_its_vite_manifest_stops() {
    let runner = php_runner("php-vite");
    assert!(runner.step(PHP, "Prepare PHP packages").status.success());
    fs::remove_file(runner.root.join("app/public/build/manifest.json")).unwrap();
    // Blade or Livewire without a frontend build.
    assert!(runner.step(PHP, "Check the build").status.success());
    runner.write("vite.config.ts", "export default {}");
    let output = runner.step(PHP, "Check the build");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("::error::No Vite manifest"));
}

#[test]
fn no_code_of_the_app_runs_while_the_php_build_can_read_a_secret() {
    let steps: Vec<&str> = PHP.split("\n            - ").skip(1).collect();
    let with_secret: Vec<_> = steps.iter().filter(|step| step.contains("secrets.")).collect();
    assert_eq!(with_secret.len(), 1, "{with_secret:?}");
    assert!(with_secret[0].starts_with("name: Install PHP packages"));
    assert!(!PHP.contains("secrets.GITHUB_TOKEN") && !PHP.contains("github.token"));
    assert!(PHP.contains("persist-credentials: false"));

    let runner = php_runner("php-secret");
    let secret = script(PHP, "Install PHP packages");
    let output = runner
        .command("bash")
        .args(["-e", "-c", &secret])
        .env("COMPOSER_AUTH", "{}")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(runner.step(PHP, "Prepare PHP packages").status.success());
    let log = fs::read_to_string(runner.root.join("composer.log")).unwrap();
    let [first, second] = log.lines().collect::<Vec<_>>()[..] else {
        panic!("{log}");
    };
    assert!(first.contains("--no-scripts --no-plugins") && first.ends_with("auth={} saved=token"));
    assert!(
        !second.contains("--no-scripts") && second.ends_with("auth=none saved="),
        "{second}"
    );
}
