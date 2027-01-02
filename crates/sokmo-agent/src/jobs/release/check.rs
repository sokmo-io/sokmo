//! Looks at all of a packed release before it counts as one. Nothing is unpacked here: that is done later by the user
//! of the site, with `tar`.

use std::io::{self, BufRead, Read};
use std::path::PathBuf;

use flate2::bufread::GzDecoder;
use sokmo_engine::job::JobProblem;
use sokmo_engine::release_copy::ReleaseCopy;

use super::entry::{BLOCK, END, Entry, Kind, cut, padding};
use super::pack::left_out;

/// Whether the file holds only what belongs into a release, and exactly as much as `release` says.
pub fn check(packed: &mut impl BufRead, release: &ReleaseCopy) -> Result<(), JobProblem> {
    let mut plain = GzDecoder::new(packed);
    let (mut files, mut unpacked) = (0, 0_u64);
    let mut last = PathBuf::new();
    // The folders around the last entry. A link is never one of them, so nothing is written through it.
    let mut folders = vec![PathBuf::new()];
    while let Some(entry) = Entry::read(&mut plain)? {
        let parent = entry.path.parent().unwrap_or(&entry.path);
        while folders.last().is_some_and(|folder| folder != parent) {
            folders.pop();
        }
        // In order, so no name comes twice.
        if folders.is_empty() || entry.path <= last || left_out(&entry.path, matches!(entry.kind, Kind::Link(_))) {
            return Err(JobProblem::ReleaseUnsafe);
        }
        files += 1;
        if let Kind::File(size) = entry.kind {
            unpacked = unpacked.saturating_add(size);
        }
        // Before the content is read: a small file can unpack into an endless one.
        if files > release.files || unpacked > release.unpacked {
            return Err(JobProblem::BackupDamaged);
        }
        match entry.kind {
            Kind::File(size) => skip(&mut plain, size)?,
            Kind::Folder => folders.push(entry.path.clone()),
            Kind::Link(_) => {}
        }
        last = entry.path;
    }
    let mut end = Vec::new();
    // To its end, where gzip checks its sum. `gzip` itself reads more than one part, and `tar` what comes later.
    let rest = (&mut plain).take(END.len() as u64).read_to_end(&mut end);
    rest.map_err(|error| cut(&error))?;
    if end != END[BLOCK..] || !plain.into_inner().fill_buf().map_err(|error| cut(&error))?.is_empty() {
        return Err(JobProblem::ReleaseUnsafe);
    }
    if files != release.files || unpacked != release.unpacked {
        return Err(JobProblem::BackupDamaged);
    }
    Ok(())
}

fn skip(plain: &mut impl Read, size: u64) -> Result<(), JobProblem> {
    let read = io::copy(&mut plain.take(size), &mut io::sink()).map_err(|error| cut(&error))?;
    let mut filler = [0; BLOCK];
    let filler = &mut filler[..padding(size)];
    plain.read_exact(filler).map_err(|error| cut(&error))?;
    match (read == size, filler.iter().all(|byte| *byte == 0)) {
        (true, true) => Ok(()),
        (true, false) => Err(JobProblem::ReleaseUnsafe),
        (false, _) => Err(JobProblem::BackupDamaged),
    }
}
