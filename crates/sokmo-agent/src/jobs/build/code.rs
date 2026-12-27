//! `sokmo-agent build fetch`: gets the code of one commit and unpacks it into the folder it runs in.
//!
//! It runs inside a build, as the user of builds and without any right of root. Only what `git archive`
//! writes is read: folders, files and links. A path or a link that leads out ends it, and so does more than
//! a repository can have.

use std::fs::{self, OpenOptions};
use std::io::{self, BufReader, ErrorKind, Read, Write};
use std::os::unix::{ffi::OsStrExt, fs::OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use flate2::read::GzDecoder;
use sokmo_engine::{build::is_code_address, job::JobProblem};

/// What the code may be after unpacking.
#[derive(Clone, Copy)]
pub struct Limits {
    pub bytes: u64,
    pub files: u32,
}

const LIMITS: Limits = Limits {
    bytes: 1024 * 1024 * 1024,
    files: 100_000,
};
/// For the name of a file and what git says about the archive.
const LONGEST_NOTE: u64 = 64 * 1024;
const WAITS: [u64; 2] = [2, 6];
const POINTER: &[u8] = b"version https://git-lfs.github.com/spec/v1";
/// `storage:link` makes it on the server, and packing removes it. Some repositories have one that leads to a
/// folder on somebody's computer.
const PUBLIC_STORAGE: &str = "public/storage";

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
    let unpacked = unpack(BufReader::new(&mut code), folder, LIMITS);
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

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Unpacked {
    pub files: u32,
    pub bytes: u64,
}

/// One entry of the archive, with the longer names that came before it.
struct Entry {
    kind: u8,
    size: u64,
    executable: bool,
    path: PathBuf,
    link: PathBuf,
}

/// Unpacks what `git archive` wrote, without its first folder.
pub fn unpack(packed: impl Read, folder: &Path, limits: Limits) -> Result<Unpacked, JobProblem> {
    let mut archive = Archive {
        // The note about a file and the padding count too, so nothing small grows without an end.
        reader: GzDecoder::new(packed).take(limits.bytes.saturating_add(u64::from(limits.files) * 1024)),
        notes: Notes::default(),
    };
    let mut unpacked = Unpacked::default();
    let mut links = Vec::new();
    while let Some(entry) = archive.next()? {
        unpacked.files += 1;
        unpacked.bytes = unpacked.bytes.saturating_add(entry.size);
        if unpacked.files > limits.files || unpacked.bytes > limits.bytes {
            return Err(JobProblem::CodeTooLarge);
        }
        let Some(path) = inside(&entry.path)? else {
            continue;
        };
        let target = folder.join(&path);
        match entry.kind {
            b'5' => fs::create_dir_all(&target).map_err(written)?,
            b'2' if path == Path::new(PUBLIC_STORAGE) => {}
            b'2' => {
                stays_inside(&path, &entry.link)?;
                links.push((target, entry.link));
            }
            _ => {
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent).map_err(written)?;
                }
                archive.file(&target, &path, &entry)?;
            }
        }
    }
    // Last, so that nothing is ever written through one.
    for (path, target) in links {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(written)?;
        }
        std::os::unix::fs::symlink(target, path).map_err(written)?;
    }
    if unpacked.files == 0 {
        return Err(JobProblem::CodeFailed);
    }
    Ok(unpacked)
}

/// The path below the first folder of the archive, or none for that folder itself.
fn inside(path: &Path) -> Result<Option<PathBuf>, JobProblem> {
    let mut parts = path.components();
    let plain = |part: &Component<'_>| matches!(part, Component::Normal(_));
    if !path.components().all(|part| plain(&part)) || parts.next().is_none() {
        return Err(JobProblem::CodeUnsafe);
    }
    let rest = parts.as_path();
    Ok((!rest.as_os_str().is_empty()).then(|| rest.to_owned()))
}

/// Whether a link leads to something in the folder. It may go up only at its start, and from there not above
/// the top: after a folder, `..` could be the parent of what another link leads to.
fn stays_inside(path: &Path, link: &Path) -> Result<(), JobProblem> {
    let depth = path.components().count().saturating_sub(1);
    let up = link
        .components()
        .filter(|part| *part != Component::CurDir)
        .take_while(|part| *part == Component::ParentDir)
        .count();
    let rest = link
        .components()
        .filter(|part| *part != Component::CurDir)
        .skip(up)
        .all(|part| matches!(part, Component::Normal(_)));
    if up <= depth && rest && !link.as_os_str().is_empty() {
        Ok(())
    } else {
        println!("The link {} leads out of the code.", path.display());
        Err(JobProblem::CodeUnsafe)
    }
}

#[derive(Default)]
struct Notes {
    path: Option<PathBuf>,
    link: Option<PathBuf>,
    size: Option<u64>,
}

struct Archive<R> {
    reader: R,
    notes: Notes,
}

impl<R: Read> Archive<R> {
    /// The next folder, file or link. A file has to be read before the next call.
    fn next(&mut self) -> Result<Option<Entry>, JobProblem> {
        loop {
            let mut header = [0; 512];
            self.exactly(&mut header)?;
            if header.iter().all(|byte| *byte == 0) {
                // The rest is padding. Reading it lets gzip check its sum.
                io::copy(&mut self.reader, &mut io::sink()).map_err(|_| JobProblem::CodeFailed)?;
                return Ok(None);
            }
            let sum: u64 = header
                .iter()
                .enumerate()
                .map(|(at, byte)| u64::from(if (148..156).contains(&at) { b' ' } else { *byte }))
                .sum();
            if number(&header[148..156]) != Some(sum) {
                return Err(JobProblem::CodeFailed);
            }
            let size = number(&header[124..136]).ok_or(JobProblem::CodeFailed)?;
            match header[156] {
                kind @ (b'g' | b'x') => {
                    if size > LONGEST_NOTE {
                        return Err(JobProblem::CodeTooLarge);
                    }
                    let mut note = vec![0; usize::try_from(size).map_err(|_| JobProblem::CodeTooLarge)?];
                    self.exactly(&mut note)?;
                    self.skip_padding(size)?;
                    // The one for all files is only the name of the commit.
                    if kind == b'x' {
                        self.notes = notes(&note).ok_or(JobProblem::CodeFailed)?;
                    }
                }
                kind @ (0 | b'0' | b'2' | b'5') => {
                    let notes = std::mem::take(&mut self.notes);
                    let mut path = PathBuf::new();
                    if header[257..262] == *b"ustar" {
                        path.push(text(&header[345..500]));
                    }
                    path.push(text(&header[..100]));
                    let is_file = matches!(kind, 0 | b'0');
                    return Ok(Some(Entry {
                        kind,
                        size: if is_file { notes.size.unwrap_or(size) } else { 0 },
                        executable: number(&header[100..108]).is_some_and(|mode| mode & 0o100 != 0),
                        path: notes.path.unwrap_or(path),
                        link: notes.link.unwrap_or_else(|| text(&header[157..257]).into()),
                    }));
                }
                // Devices, hard links and what else git never writes.
                _ => return Err(JobProblem::CodeUnsafe),
            }
        }
    }

    fn file(&mut self, target: &Path, path: &Path, entry: &Entry) -> Result<(), JobProblem> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(if entry.executable { 0o755 } else { 0o644 })
            .open(target)
            .map_err(written)?;
        let mut start = Vec::new();
        let first = entry.size.min(1024);
        self.part(first, &mut start)?;
        if entry.size < 1024 && start.starts_with(POINTER) {
            println!("{} is in Git LFS.", path.display());
            return Err(JobProblem::CodeUsesLfs);
        }
        file.write_all(&start).map_err(written)?;
        self.part(entry.size - first, &mut file)?;
        self.skip_padding(entry.size)
    }

    fn part(&mut self, bytes: u64, out: &mut impl Write) -> Result<(), JobProblem> {
        let copied = io::copy(&mut (&mut self.reader).take(bytes), out).map_err(written)?;
        if copied == bytes {
            Ok(())
        } else {
            Err(JobProblem::CodeFailed)
        }
    }

    fn skip_padding(&mut self, size: u64) -> Result<(), JobProblem> {
        self.part(size.next_multiple_of(512) - size, &mut io::sink())
    }

    fn exactly(&mut self, buffer: &mut [u8]) -> Result<(), JobProblem> {
        self.reader.read_exact(buffer).map_err(|_| JobProblem::CodeFailed)
    }
}

/// gzip tells of damage with these, and the disk with others.
fn written(error: io::Error) -> JobProblem {
    match error.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded | ErrorKind::FileTooLarge => JobProblem::CodeTooLarge,
        // Two entries want the same place.
        ErrorKind::AlreadyExists | ErrorKind::NotADirectory | ErrorKind::IsADirectory => JobProblem::CodeUnsafe,
        _ => JobProblem::CodeFailed,
    }
}

fn text(field: &[u8]) -> &Path {
    let end = field.iter().position(|byte| *byte == 0).unwrap_or(field.len());
    Path::new(std::ffi::OsStr::from_bytes(&field[..end]))
}

/// A number in octal digits, as tar writes it.
fn number(field: &[u8]) -> Option<u64> {
    let text = std::str::from_utf8(field).ok()?;
    let digits = text.trim_matches(['\0', ' ']);
    if digits.is_empty() {
        return Some(0);
    }
    u64::from_str_radix(digits, 8).ok()
}

/// Lines such as `27 path=shop-4f2a9c1/a file\n`, each with its own length.
fn notes(mut data: &[u8]) -> Option<Notes> {
    let mut notes = Notes::default();
    while !data.is_empty() {
        let space = data.iter().position(|byte| *byte == b' ')?;
        let length: usize = std::str::from_utf8(&data[..space]).ok()?.parse().ok()?;
        let line = data.get(space + 1..length.checked_sub(1)?)?;
        let equals = line.iter().position(|byte| *byte == b'=')?;
        let value = &line[equals + 1..];
        let path = || Some(PathBuf::from(std::ffi::OsStr::from_bytes(value)));
        match &line[..equals] {
            b"path" => notes.path = path(),
            b"linkpath" => notes.link = path(),
            b"size" => notes.size = Some(std::str::from_utf8(value).ok()?.parse().ok()?),
            _ => {}
        }
        data = &data[length..];
    }
    Some(notes)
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
