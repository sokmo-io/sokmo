//! The form of a packed release: a tar as GNU writes it, and of that only folders, files and links.
//!
//! Each entry can be written in one way only, and [`Entry::read`] refuses every other way. So nothing in such a file
//! means one thing here and another thing to the `tar` that unpacks it later. An agent of another version reads what
//! this one writes, so another form needs a kind of job of its own.

use std::ffi::OsStr;
use std::io::{ErrorKind, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

use sokmo_engine::job::JobProblem;

use super::super::build::archive::link_stays;

pub const BLOCK: usize = 512;
/// Two empty blocks end the file.
pub const END: [u8; 2 * BLOCK] = [0; 2 * BLOCK];
/// Linux takes no longer path.
const LONGEST: usize = 4096;
/// The name of an entry that holds only a longer name for the next one.
const LONG: &[u8] = b"././@LongLink";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Folder,
    /// With its size.
    File(u64),
    /// With what it leads to.
    Link(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// From the folder of the release.
    pub path: PathBuf,
    pub mode: u32,
    /// Seconds since 1970. Browsers ask with it whether a file changed.
    pub changed: u64,
    pub kind: Kind,
}

impl Entry {
    /// The mode that an entry gets: never more open than it was, and its owner can always read it.
    pub fn mode(kind: &Kind, mode: u32) -> u32 {
        match kind {
            Kind::Folder => mode & 0o755 | 0o700,
            Kind::File(_) => mode & 0o755 | 0o600,
            Kind::Link(_) => 0o777,
        }
    }

    /// All that stands before the content.
    pub fn header(&self) -> Vec<u8> {
        let (sign, size, link) = match &self.kind {
            Kind::Folder => (b'5', 0, Path::new("")),
            Kind::File(size) => (b'0', *size, Path::new("")),
            Kind::Link(to) => (b'2', 0, to.as_path()),
        };
        let (path, link) = (self.path.as_os_str().as_bytes(), link.as_os_str().as_bytes());
        let mut all = Vec::new();
        for (sign, name) in [(b'K', link), (b'L', path)] {
            if name.len() > 100 {
                all.extend(block(sign, LONG, b"", 0, 0, name.len() as u64 + 1));
                all.extend(name);
                all.resize(all.len() + padding(name.len() as u64 + 1) + 1, 0);
            }
        }
        all.extend(block(sign, path, link, self.mode, self.changed, size));
        all
    }

    /// The next entry, without its content, or `None` at the first empty block.
    pub fn read(reader: &mut impl Read) -> Result<Option<Self>, JobProblem> {
        let mut read = Vec::new();
        let (mut path, mut link) = (None, None);
        loop {
            let at = read.len();
            more(reader, &mut read, BLOCK)?;
            let header = &read[at..];
            if at == 0 && header.iter().all(|byte| *byte == 0) {
                return Ok(None);
            }
            let size = number(&header[124..136])?;
            let sign = header[156];
            if matches!(sign, b'K' | b'L') {
                let length = usize::try_from(size).unwrap_or(usize::MAX);
                // One of each at most, and the link first. A row of them would fill the memory.
                let again = path.is_some() || (sign == b'K' && link.is_some());
                if again || !(2..=LONGEST + 1).contains(&length) {
                    return Err(JobProblem::ReleaseUnsafe);
                }
                let from = read.len();
                more(reader, &mut read, length + padding(size))?;
                let name = name(&read[from..from + length - 1]);
                *if sign == b'K' { &mut link } else { &mut path } = Some(name);
                continue;
            }
            let entry = Self {
                mode: u32::try_from(number(&header[100..108])?).map_err(|_| JobProblem::ReleaseUnsafe)?,
                changed: number(&header[136..148])?,
                kind: match sign {
                    b'5' => Kind::Folder,
                    b'0' => Kind::File(size),
                    b'2' => Kind::Link(link.unwrap_or_else(|| field(&header[157..257]))),
                    // Hard links, devices, pipes, and what other programs write before an entry.
                    _ => return Err(JobProblem::ReleaseUnsafe),
                },
                path: path.unwrap_or_else(|| field(&header[..100])),
            };
            return match entry.header() == read && entry.stays_inside() {
                true => Ok(Some(entry)),
                false => Err(JobProblem::ReleaseUnsafe),
            };
        }
    }

    /// Whether its place, its link and its mode are ones that a release can have.
    fn stays_inside(&self) -> bool {
        let parts = self.path.components();
        let plain = parts.clone().all(|part| matches!(part, Component::Normal(_)))
            // `a//b` and `a/./b` are other ways to write `a/b`.
            && parts.collect::<PathBuf>().as_os_str() == self.path.as_os_str()
            && self.path.file_name().is_some();
        let link = match &self.kind {
            Kind::Link(to) => link_stays(to, self.path.components().count().saturating_sub(1)),
            _ => true,
        };
        plain && link && self.mode == Self::mode(&self.kind, self.mode)
    }
}

/// How many bytes are missing to a whole block.
pub fn padding(size: u64) -> usize {
    let over = (size % BLOCK as u64) as usize;
    (BLOCK - over) % BLOCK
}

fn block(sign: u8, name: &[u8], link: &[u8], mode: u32, changed: u64, size: u64) -> [u8; BLOCK] {
    let mut block = [0; BLOCK];
    let mut put = |at: usize, bytes: &[u8]| block[at..at + bytes.len()].copy_from_slice(bytes);
    put(0, &name[..name.len().min(100)]);
    put(100, format!("{mode:07o}").as_bytes());
    // Of root, which means nothing: the user of the site unpacks it, and then it is theirs.
    put(108, b"0000000");
    put(116, b"0000000");
    put(124, format!("{size:011o}").as_bytes());
    put(136, format!("{:011o}", changed.min(0o777_7777_7777)).as_bytes());
    put(148, b"        ");
    put(156, &[sign]);
    put(157, &link[..link.len().min(100)]);
    put(257, b"ustar  ");
    let sum: u32 = block.iter().map(|byte| u32::from(*byte)).sum();
    block[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    block
}

fn more(reader: &mut impl Read, read: &mut Vec<u8>, bytes: usize) -> Result<(), JobProblem> {
    let from = read.len();
    read.resize(from + bytes, 0);
    reader.read_exact(&mut read[from..]).map_err(|error| cut(&error))
}

/// gzip and a file that ends too early.
pub fn cut(error: &std::io::Error) -> JobProblem {
    match error.kind() {
        ErrorKind::InvalidInput | ErrorKind::InvalidData | ErrorKind::UnexpectedEof => JobProblem::BackupDamaged,
        _ => JobProblem::ReleaseUnreadable,
    }
}

/// In octal digits. Other forms, such as the one for huge numbers, do not survive the comparison in any case.
fn number(field: &[u8]) -> Result<u64, JobProblem> {
    std::str::from_utf8(field)
        .ok()
        .and_then(|text| u64::from_str_radix(text.trim_end_matches('\0'), 8).ok())
        .ok_or(JobProblem::ReleaseUnsafe)
}

fn field(field: &[u8]) -> PathBuf {
    let end = field.iter().position(|byte| *byte == 0).unwrap_or(field.len());
    name(&field[..end])
}

fn name(bytes: &[u8]) -> PathBuf {
    OsStr::from_bytes(bytes).into()
}
