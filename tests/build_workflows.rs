//! Runs the shell steps of the build workflows Sokmo gives out, with stand-in compilers.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use sokmo_engine::target::parse_built_with;

const RUST: &str = include_str!("../ops/github-actions/deploy-rust.yml");
const GO: &str = include_str!("../ops/github-actions/deploy-go.yml");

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
            let output = self
                .command("bash")
                .args(["-e", "-c", &script(workflow, step)])
                .output()
                .unwrap();
            assert!(output.status.success(), "{step}: {output:?}");
        }
    }

    fn released(&self, file: &str) -> String {
        let output = self
            .command("tar")
            .args(["-xzOf", "dist/release.tar.gz", &format!("./{file}")])
            .output()
            .unwrap();
        assert!(output.status.success(), "{file}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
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
