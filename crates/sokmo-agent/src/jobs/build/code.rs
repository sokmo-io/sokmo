//! `sokmo-agent build fetch`: gets the code of one commit and unpacks it into the folder it runs in.
//!
//! It runs inside a build, as the user of builds and without any right of root. Only what `git archive`
//! writes is read: folders, files and links. A path or a link that leads out ends it, and so does more than
//! a repository can have.

use std::fs;
use std::io::{self, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use flate2::read::GzDecoder;
use sokmo_engine::{build::is_code_address, job::JobProblem};

use super::archive::{Limits, Unpacked, unpack};

const LIMITS: Limits = Limits {
    bytes: 1024 * 1024 * 1024,
    files: 100_000,
    repository: true,
};

const WAITS: [u64; 2] = [2, 6];
/// How `build fetch` tells its reason to the agent outside. Composer and shells use small numbers.
const CODES: [(i32, JobProblem); 8] = [
    (120, JobProblem::CodeRefused),
    (121, JobProblem::CodeFailed),
    (122, JobProblem::CodeTooLarge),
    (123, JobProblem::CodeUnsafe),
    (124, JobProblem::CodeUsesLfs),
    (125, JobProblem::CodeUsesSubmodules),
    (126, JobProblem::NotLaravel),
    (127, JobProblem::NeedsNode),
];

pub fn problem(code: Option<i32>) -> JobProblem {
    CODES
        .iter()
        .find(|(known, _)| Some(*known) == code)
        .map_or(JobProblem::CodeFailed, |(_, problem)| *problem)
}

/// Reads curl's settings with the address from standard input. `frontend`: a later step builds it.
pub fn fetch(frontend: bool) -> Result<i32> {
    let mut settings = String::new();
    io::stdin().lock().take(8192).read_to_string(&mut settings)?;
    ensure!(only_an_address(&settings), "This is not an address of code");
    let folder = Path::new(".");
    let mut waits = WAITS.iter();
    let result = loop {
        match download(settings.as_bytes(), folder)? {
            Err(JobProblem::CodeFailed) => {}
            result => break result,
        }
        let Some(wait) = waits.next() else {
            break Err(JobProblem::CodeFailed);
        };
        println!("The code did not arrive whole. Trying again.");
        std::thread::sleep(Duration::from_secs(*wait));
        empty(folder)?;
    };
    let result = result.and_then(|unpacked| {
        println!("{} files, {} KB", unpacked.files, unpacked.bytes / 1000);
        look(folder, frontend)
    });
    Ok(match result {
        Ok(()) => 0,
        Err(problem) => CODES
            .iter()
            .find(|(_, known)| *known == problem)
            .map_or(1, |(code, _)| *code),
    })
}

/// The address in curl's settings, where a server's list of programs does not show it.
pub fn settings(address: &str) -> String {
    format!("url = \"{address}\"\n")
}

/// Any other setting could write a file. An update can put another version of the agent on the other end, so
/// both keep to this one line.
fn only_an_address(settings: &str) -> bool {
    settings
        .strip_prefix("url = \"")
        .and_then(|rest| rest.strip_suffix("\"\n"))
        .is_some_and(is_code_address)
}

fn download(settings: &[u8], folder: &Path) -> Result<Result<Unpacked, JobProblem>> {
    let mut curl = Command::new("/usr/bin/curl")
        .args(["--disable", "--config", "-", "--silent", "--fail", "--location"])
        .args(["--proto", "=https", "--proto-redir", "=https"])
        .args(["--connect-timeout", "15", "--speed-limit", "1", "--speed-time", "60"])
        .args(["--write-out", "%{stderr}%{http_code}"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("starting curl")?;
    if let Some(mut stdin) = curl.stdin.take() {
        stdin.write_all(settings)?;
    }
    let mut code = curl.stdout.take().context("no output")?;
    let unpacked = unpack(GzDecoder::new(BufReader::new(&mut code)), folder, LIMITS);
    // Without a reader, curl ends too.
    drop(code);
    let output = curl.wait_with_output()?;
    let http: u16 = String::from_utf8_lossy(&output.stderr)
        .trim()
        .parse()
        .unwrap_or_default();
    Ok(match unpacked {
        _ if matches!(http, 400..=499) && !matches!(http, 408 | 429) => Err(JobProblem::CodeRefused),
        Ok(_) if !output.status.success() => Err(JobProblem::CodeFailed),
        other => other,
    })
}

fn empty(folder: &Path) -> Result<()> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            fs::remove_dir_all(entry.path())?;
        } else {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

/// Whether `.gitmodules` names a submodule, with the names of sections read as Git does.
fn has_submodule(text: &str) -> bool {
    text.trim_start_matches('\u{feff}').lines().any(|line| {
        let Some(section) = line.trim_start().strip_prefix('[') else {
            return false;
        };
        let end = section
            .find(|char: char| !char.is_ascii_alphanumeric() && !matches!(char, '-' | '.'))
            .unwrap_or(section.len());
        let (name, rest) = section.split_at(end);
        let name = name.to_ascii_lowercase();
        name.starts_with("submodule.") || (name == "submodule" && rest.trim_start().starts_with('"'))
    })
}

/// Whether the code can be built here at all.
pub fn look(folder: &Path, frontend: bool) -> Result<(), JobProblem> {
    let modules = fs::read(folder.join(".gitmodules")).unwrap_or_default();
    if has_submodule(&String::from_utf8_lossy(&modules)) {
        return Err(JobProblem::CodeUsesSubmodules);
    }
    if ["artisan", "composer.json", "public/index.php"]
        .iter()
        .any(|file| !folder.join(file).is_file())
    {
        return Err(JobProblem::NotLaravel);
    }
    if frontend {
        return Ok(());
    }
    let package = fs::read(folder.join("package.json")).unwrap_or_default();
    let package: serde_json::Value = serde_json::from_slice(&package).unwrap_or_default();
    if package["scripts"]["build"]
        .as_str()
        .is_some_and(|script| !script.trim().is_empty())
    {
        return Err(JobProblem::NeedsNode);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
