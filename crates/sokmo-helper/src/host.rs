use std::fs::{self, File, Permissions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, ensure};
use tempfile::NamedTempFile;

pub trait Host {
    fn run(&self, program: &str, args: &[&str], input: &[u8], allowed: &[i32]) -> Result<String>;

    fn config(&self, path: &str) -> Result<Option<String>> {
        read(path)
    }

    fn install(&self, path: &str, content: Option<&str>) -> Result<()> {
        match content {
            Some(text) => replace(path, text.as_bytes(), 0o644),
            None => remove(path),
        }
    }

    fn exec(&self, program: &str, args: &[&str]) -> Result<String> {
        self.run(program, args, &[], &[0])
    }
}

pub struct System;

impl Host for System {
    fn run(&self, program: &str, args: &[&str], input: &[u8], allowed: &[i32]) -> Result<String> {
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(if input.is_empty() {
                Stdio::inherit()
            } else {
                Stdio::piped()
            })
            .spawn()
            .with_context(|| format!("starting {program}"))?;
        if let Some(mut pipe) = child.stdin.take() {
            pipe.write_all(input)?;
        }
        let out = child.wait_with_output()?;
        if !out.status.success() && !input.is_empty() {
            // Only relay the fixed ownership errors. psql can quote a failed statement.
            let error = String::from_utf8_lossy(&out.stderr);
            ensure!(
                !error.contains("Sokmo did not make it"),
                "A PostgreSQL role already exists for another site."
            );
            ensure!(
                !error.contains("another owner"),
                "The PostgreSQL database has another owner."
            );
        }
        ensure!(
            out.status.code().is_some_and(|s| allowed.contains(&s)),
            "{program} {} failed ({})",
            args.join(" "),
            out.status
        );
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

pub fn metadata(path: &str) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(m) => Ok(Some(m)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub fn read(path: &str) -> Result<Option<String>> {
    let Some(m) = metadata(path)? else { return Ok(None) };
    ensure!(
        m.is_file() && m.uid() == 0 && m.mode() & 0o022 == 0 && m.nlink() == 1,
        "Unsafe file {path}"
    );
    Ok(Some(fs::read_to_string(path)?))
}

pub fn replace(path: &str, bytes: &[u8], mode: u32) -> Result<()> {
    let dir = Path::new(path).parent().context("missing parent")?;
    let mut temp = NamedTempFile::new_in(dir)?;
    temp.write_all(bytes)?;
    temp.as_file().set_permissions(Permissions::from_mode(mode))?;
    temp.as_file().sync_all()?;
    temp.persist(path)?;
    File::open(dir)?.sync_all()?;
    Ok(())
}

pub fn remove(path: &str) -> Result<()> {
    if metadata(path)?.is_some() {
        fs::remove_file(path)?;
    }
    Ok(())
}

pub fn private_dir(path: &str) -> Result<()> {
    if metadata(path)?.is_none() {
        fs::create_dir(path)?;
    }
    let m = fs::symlink_metadata(path)?;
    ensure!(
        m.is_dir() && m.uid() == 0 && m.mode() & 0o022 == 0,
        "Unsafe registry directory {path}"
    );
    fs::set_permissions(path, Permissions::from_mode(0o700))?;
    Ok(())
}

pub fn account(host: &impl Host, user: &str, expected: Option<u32>, import: bool, create: bool) -> Result<u32> {
    let home = format!("/home/{user}");
    let mut entry = host.run("/usr/bin/getent", &["passwd", user], &[], &[0, 2])?;
    let new = entry.is_empty();
    if new {
        ensure!(
            create && expected.is_none() && !import && metadata(&home)?.is_none(),
            "Missing registered account or unmanaged home {home}"
        );
        host.exec(
            "/usr/sbin/useradd",
            &["-M", "-U", "-d", &home, "-s", "/usr/sbin/nologin", "-p", "*", user],
        )?;
        entry = host.exec("/usr/bin/getent", &["passwd", user])?;
    } else {
        ensure!(expected.is_some() || import, "Unmanaged user {user}");
    }
    let fields: Vec<_> = entry.trim_end().split(':').collect();
    ensure!(
        fields.len() == 7 && fields[0] == user && fields[5] == home && fields[6] == "/usr/sbin/nologin",
        "Unsafe account {user}"
    );
    let uid: u32 = fields[2].parse()?;
    let gid: u32 = fields[3].parse()?;
    ensure!(
        uid != 0 && gid != 0 && expected.is_none_or(|id| id == uid),
        "UID mismatch for {user}"
    );
    if new {
        fs::create_dir(&home)?;
        fs::set_permissions(&home, Permissions::from_mode(0o750))?;
        std::os::unix::fs::chown(&home, Some(uid), Some(gid))?;
    }
    let m = fs::symlink_metadata(&home)?;
    ensure!(
        m.is_dir() && m.uid() == uid && m.gid() == gid && m.mode() & 0o7777 == 0o750,
        "Unsafe home {home}"
    );
    let group = host.exec("/usr/bin/getent", &["group", fields[3]])?;
    let members: Vec<_> = group.trim_end().split(':').collect();
    ensure!(
        members.len() == 4 && members[0] == user && (members[3].is_empty() || members[3] == user),
        "Expected a private group for {user}"
    );
    let passwd = host.exec("/usr/bin/getent", &["passwd"])?;
    for line in passwd.lines() {
        let other: Vec<_> = line.split(':').collect();
        ensure!(
            other.len() == 7 && (other[0] == user || (other[2] != fields[2] && other[3] != fields[3])),
            "Shared UID or group for {user}"
        );
    }
    let mut groups = host.exec("/usr/bin/id", &["-nG", user])?;
    if (new || import) && groups.trim() == user {
        host.exec("/usr/sbin/usermod", &["-aG", "sokmo-sites", user])?;
        groups = host.exec("/usr/bin/id", &["-nG", user])?;
    }
    ensure!(
        groups.trim() == format!("{user} sokmo-sites"),
        "Unexpected group memberships for {user}"
    );
    Ok(uid)
}
