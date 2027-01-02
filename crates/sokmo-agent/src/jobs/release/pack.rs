//! `sokmo-agent job pack`: prints the live release of a site, packed, as the user of that site.
//!
//! It only reads. Links are written down and never followed.

use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use flate2::{Compression, write::GzEncoder};
use sha2::{Digest, Sha256};
use sokmo_engine::SiteTarget;
use sokmo_engine::job::{JobProblem, plain_line};
use sokmo_engine::release_copy::{MOST_FILES, MOST_UNPACKED};

use super::super::build::archive::link_stays;
use super::super::stream::Ended;
use super::entry::{END, Entry, Kind, padding};

/// Stands in every complete release, with the name of its folder in it. A deploy takes it away before it removes
/// an old one.
const MARK: &str = ".sokmo-release";

/// What the command says with its exit code. The one that started it is another process of the same agent.
const ENDS: [(i32, JobProblem); 4] = [
    (11, JobProblem::ReleaseChanged),
    (12, JobProblem::ReleaseUnreadable),
    (13, JobProblem::ReleaseUnsafe),
    (14, JobProblem::TooLarge),
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Packed {
    pub files: u32,
    pub unpacked: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Fault {
    /// With the place in the release.
    Of(JobProblem, PathBuf),
    /// Nobody takes the output any more.
    Output,
}

/// The command for it. Everybody on the server can read its arguments.
pub fn command(site: &SiteTarget, folder: &str) -> Command {
    let mut command = Command::new("/usr/sbin/runuser");
    command.args(["-u", &site.user, "--", "/usr/sbin/sokmo-agent", "job", "pack"]);
    command.arg(format!("{}/releases/{folder}", site.base_dir));
    command
}

/// The whole command. Its errors are one line: what it packed, or the place that it could not.
pub fn run(release: &Path) -> i32 {
    let (code, line) = say(pack(release, io::stdout().lock(), (MOST_FILES, MOST_UNPACKED)));
    eprint!("{line}");
    code
}

/// The exit code, and the line.
pub(super) fn say(result: Result<Packed, Fault>) -> (i32, String) {
    match result {
        Ok(packed) => (0, format!("{} {}", packed.files, packed.unpacked)),
        Err(Fault::Of(problem, path)) => {
            let code = ENDS.iter().find(|(_, one)| *one == problem).map(|(code, _)| *code);
            (code.unwrap_or(1), path.display().to_string())
        }
        Err(Fault::Output) => (1, String::new()),
    }
}

/// What [`run`] said: what it packed, or the problem and the place, as a line that is safe to show.
pub(in crate::jobs) fn said(ended: &Ended) -> Result<Packed, (JobProblem, Option<String>)> {
    if ended.code == Some(0) {
        let packed = ended.errors.split_once(' ').and_then(|(files, unpacked)| {
            Some(Packed {
                files: files.parse().ok()?,
                unpacked: unpacked.parse().ok()?,
            })
        });
        return packed.ok_or((JobProblem::ReleaseUnreadable, None));
    }
    let problem = ENDS.iter().find(|(code, _)| Some(*code) == ended.code);
    let place = plain_line(&ended.errors);
    match problem {
        Some((_, problem)) => Err((*problem, Some(place).filter(|place| !place.is_empty()))),
        // Such as a user that cannot start the agent. What it says is not for the panel.
        None => Err((JobProblem::ReleaseUnreadable, None)),
    }
}

/// What belongs to this server and not to the release: secrets and uploads, which are links into `shared`, the marks
/// of the deploys, and what `artisan optimize` makes of the settings. The deploy makes all of it there.
pub fn left_out(path: &Path, link: bool) -> bool {
    let parts: Vec<_> = path.iter().map(OsStrExt::as_bytes).collect();
    match parts[..] {
        [b".env" | b"storage"] => true,
        // An app can have a folder of its own there.
        [b"public", b"storage"] => link,
        [name] => name.starts_with(b".sokmo-") && name != b".sokmo-built-with",
        // Laravel writes `config.php` under a longer name first.
        [b"bootstrap", b"cache", name] => {
            name == b"views"
                || [&b"config."[..], b"events.", b"routes-"]
                    .iter()
                    .any(|one| name.starts_with(one))
        }
        _ => false,
    }
}

/// Packs the release in this folder, with at most so many entries and bytes.
pub fn pack(release: &Path, out: impl Write, most: (u32, u64)) -> Result<Packed, Fault> {
    whole(release)?;
    // Low, because the sites need the processor more than storage needs the room.
    let mut out = GzEncoder::new(out, Compression::new(3));
    let mut packed = Packed::default();
    let before = walk(release, |path, about| {
        let (mut file, kind) = if about.is_dir() {
            (None, Kind::Folder)
        } else if about.is_symlink() {
            match link(release, path)? {
                Some(to) => (None, Kind::Link(to)),
                None => return Ok(()),
            }
        } else {
            let (file, size) = open_file(release, path)?;
            (Some(file), Kind::File(size))
        };
        packed.files += 1;
        if let Kind::File(size) = kind {
            packed.unpacked = packed.unpacked.saturating_add(size);
        }
        if packed.files > most.0 || packed.unpacked > most.1 {
            return Err(Fault::Of(JobProblem::TooLarge, path.to_owned()));
        }
        let entry = Entry {
            mode: Entry::mode(&kind, about.mode()),
            changed: u64::try_from(about.mtime()).unwrap_or_default(),
            kind,
            path: path.to_owned(),
        };
        out.write_all(&entry.header()).map_err(|_| Fault::Output)?;
        match (&mut file, &entry.kind) {
            (Some(file), Kind::File(size)) => content(file, *size, path, about, &mut out),
            _ => Ok(()),
        }
    })?;
    // Files from two moments do not fit together, and each of them alone looks right.
    if walk(release, |_, _| Ok(()))? != before {
        return Err(changed(Path::new("")));
    }
    // A deploy can have begun to remove it meanwhile.
    whole(release)?;
    out.write_all(&END).map_err(|_| Fault::Output)?;
    out.finish().map_err(|_| Fault::Output)?;
    Ok(packed)
}

/// Shows each folder, file and link that belongs to the release, a folder before what is in it and the names in order.
/// The sum is another one when something was added, removed, replaced or written meanwhile. It does not look at the time
/// of a folder, which also changes with what is left out, nor at the one of the inode: a deploy links older files into
/// its new release.
fn walk(release: &Path, mut each: impl FnMut(&Path, &Metadata) -> Result<(), Fault>) -> Result<Vec<u8>, Fault> {
    let mut sum = Sha256::new();
    // The last one comes next.
    let mut open = inside(release, Path::new(""))?;
    while let Some(path) = open.pop() {
        let about = fs::symlink_metadata(release.join(&path)).map_err(|error| unread(&error, &path))?;
        // A socket, a pipe or a device: no release comes with one, so a program made it here.
        let special = !about.is_dir() && !about.is_symlink() && !about.is_file();
        if special || left_out(&path, about.is_symlink()) {
            continue;
        }
        sum.update(path.as_os_str().as_bytes());
        // No name has a zero in it.
        sum.update([0]);
        sum.update(about.ino().to_le_bytes());
        if about.is_dir() {
            open.extend(inside(release, &path)?);
        } else {
            sum.update(about.len().to_le_bytes());
            sum.update(about.mtime().to_le_bytes());
            sum.update(about.mtime_nsec().to_le_bytes());
        }
        each(&path, &about)?;
    }
    Ok(sum.finalize().to_vec())
}

/// Whether the folder has the whole release of its name.
fn whole(release: &Path) -> Result<(), Fault> {
    let mut said = Vec::new();
    let mark = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(release.join(MARK))
        .and_then(|mark| mark.take(100).read_to_end(&mut said));
    let name = release.file_name().unwrap_or_default().as_bytes();
    match mark {
        Ok(_) if said.strip_suffix(b"\n") == Some(name) => Ok(()),
        _ => Err(Fault::Of(JobProblem::ReleaseChanged, MARK.into())),
    }
}

/// What a folder of the release has, the first name last.
fn inside(release: &Path, folder: &Path) -> Result<Vec<PathBuf>, Fault> {
    let unread = |error| unread(&error, folder);
    let entries = fs::read_dir(release.join(folder)).map_err(unread)?;
    let mut paths = entries
        .map(|entry| Ok(folder.join(entry?.file_name())))
        .collect::<io::Result<Vec<_>>>()
        .map_err(unread)?;
    paths.sort_unstable_by(|a, b| b.cmp(a));
    Ok(paths)
}

fn open_file(release: &Path, path: &Path) -> Result<(File, u64), Fault> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(release.join(path))
        .map_err(|error| unread(&error, path))?;
    let about = file.metadata().map_err(|error| unread(&error, path))?;
    match about.is_file() {
        true => Ok((file, about.len())),
        false => Err(changed(path)),
    }
}

/// Writes exactly as much as the header says. A hole comes as zeros.
fn content(file: &mut File, size: u64, path: &Path, before: &Metadata, out: &mut impl Write) -> Result<(), Fault> {
    let mut buffer = vec![0; 64 * 1024];
    let mut left = size;
    while left > 0 {
        let most = usize::try_from(left).unwrap_or(usize::MAX).min(buffer.len());
        match file.read(&mut buffer[..most]) {
            Ok(0) => return Err(changed(path)),
            Ok(read) => {
                out.write_all(&buffer[..read]).map_err(|_| Fault::Output)?;
                left -= read as u64;
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(unread(&error, path)),
        }
    }
    // What was written over an old part would not show in the size.
    let after = file.metadata().map_err(|error| unread(&error, path))?;
    let of = |about: &Metadata| (about.len(), about.mtime(), about.mtime_nsec());
    if of(&after) != of(before) || after.len() != size {
        return Err(changed(path));
    }
    out.write_all(&END[..padding(size)]).map_err(|_| Fault::Output)
}

/// What a link gets in the copy. `None` for one into `shared`, which the destination makes itself.
fn link(release: &Path, path: &Path) -> Result<Option<PathBuf>, Fault> {
    let to = fs::read_link(release.join(path)).map_err(|error| unread(&error, path))?;
    let depth = path.components().count().saturating_sub(1);
    if link_stays(&to, depth) {
        return Ok(Some(to));
    }
    let outside = || Fault::Of(JobProblem::ReleaseUnsafe, path.to_owned());
    let site = release.parent().and_then(Path::parent).ok_or_else(outside)?;
    let place = place(&release.join(path), &to).ok_or_else(outside)?;
    if place.starts_with(site.join("shared")) {
        return Ok(None);
    }
    // `storage:link` writes whole paths, which would lead to this very folder on the other server.
    let inside = place
        .strip_prefix(release)
        .or_else(|_| place.strip_prefix(site.join("current")))
        .map_err(|_| outside())?;
    let up: PathBuf = std::iter::repeat_n("..", depth).collect();
    let to = up.join(inside);
    Ok(Some(if to.as_os_str().is_empty() { ".".into() } else { to }))
}

/// Where a link leads by its words alone, without a look at the disk. After a folder, `..` could be the parent of what
/// another link leads to, so that has no answer.
fn place(link: &Path, to: &Path) -> Option<PathBuf> {
    let mut place = if to.is_absolute() {
        PathBuf::new()
    } else {
        link.parent()?.to_owned()
    };
    let mut down = to.is_absolute();
    for part in to.components() {
        match part {
            Component::RootDir => place.push("/"),
            Component::CurDir => {}
            Component::ParentDir if !down => drop(place.pop()),
            Component::Normal(name) => {
                down = true;
                place.push(name);
            }
            Component::ParentDir | Component::Prefix(_) => return None,
        }
    }
    Some(place)
}

fn changed(path: &Path) -> Fault {
    Fault::Of(JobProblem::ReleaseChanged, path.to_owned())
}

fn unread(error: &io::Error, path: &Path) -> Fault {
    let gone = matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
        // A link stands now where a file was.
        || error.raw_os_error() == Some(libc::ELOOP);
    match gone {
        true => changed(path),
        false => Fault::Of(JobProblem::ReleaseUnreadable, path.to_owned()),
    }
}
