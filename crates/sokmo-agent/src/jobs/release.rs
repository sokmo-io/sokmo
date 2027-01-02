//! Copies the live release of a site to another server, by way of storage. See [`sokmo_engine::release_copy`].
//!
//! The source packs it as the user of the site, see [`pack`]. Its unit can only read the homes. The destination keeps
//! it in `ready/<job>`, where a build leaves its release, so the deploy takes it from there in the same way. Until
//! every check is done the folder is `ready/<job>.part`. No build has such a name, so a job that failed or was cut off
//! removes only what is its own, before it has a result. What nobody took goes after a day, see
//! [`super::build::forget_ready`].
//!
//! Neither job holds a lock of a site, so no deploy waits for a slow upload.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, ErrorKind, Read, Seek, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use sokmo_engine::SiteTarget;
use sokmo_engine::job::{JobKind, JobProblem, JobState, JobStatus, JobWork, Upload};
use sokmo_engine::release_copy::{MOST_PACKED, ReleaseCopy};
use sokmo_engine::restore::Download;

use super::build::{self, RELEASE};
use super::download::{Got, Object, open};
use super::stream::follow;
use super::{Jobs, PROGRESS, problem};
use crate::host::Host;
use crate::{registry, release};

mod check;
mod entry;
pub mod pack;

/// What the deploy needs beyond the release, in files: a folder and the packed file here, the same once more in the
/// folder of the site, and the marks and links of the deploy. With some room.
const MORE_FILES: u64 = 100;

/// Where the releases for deploys are, from the folder of the jobs beside it.
pub(super) fn ready(jobs: &Path) -> PathBuf {
    jobs.with_file_name("builds").join("ready")
}

/// What the unit of a job may write.
pub(super) fn writes(work: &JobWork, jobs: &Path) -> String {
    match work {
        JobWork::TakeRelease { .. } => format!("{} {}", jobs.display(), ready(jobs).display()),
        _ => jobs.display().to_string(),
    }
}

/// What such a unit sees of the homes.
pub(super) fn homes(work: &JobWork) -> &'static str {
    match work {
        JobWork::SendRelease { .. } => "read-only",
        _ => "yes",
    }
}

/// Whether the site of this owner is still here and asleep. The account was looked at before the job began: its unit
/// does not see the home.
fn asleep(host: &impl Host, site: u64, owner: &str) -> Result<()> {
    let record = registry::one(host, site)?;
    let same = record.is_some_and(|record| record.site.owner == owner && !record.may_run());
    ensure!(
        same && !host.exists(&registry::removing(site))?,
        JobProblem::SiteChanged
    );
    Ok(())
}

/// Passes on what it counts and sums up, and no more than `most` bytes.
struct Summed<W> {
    out: W,
    sum: Sha256,
    bytes: u64,
    most: u64,
    over: bool,
}

impl<W> Summed<W> {
    fn new(out: W, most: u64) -> Self {
        Self {
            out,
            sum: Sha256::new(),
            bytes: 0,
            most,
            over: false,
        }
    }
}

impl<W: Write> Write for Summed<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.len() as u64 > self.most - self.bytes {
            self.over = true;
            return Err(ErrorKind::FileTooLarge.into());
        }
        let written = self.out.write(data)?;
        self.sum.update(&data[..written]);
        self.bytes += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// Passes on what the command packs, and says what it was. The problem comes with the place in the release.
fn send(
    command: Command,
    folder: String,
    out: impl Write,
    most: u64,
    tell: &mut dyn FnMut() -> Result<()>,
) -> Result<Result<ReleaseCopy, (JobProblem, Option<String>)>> {
    let mut out = Summed::new(out, most);
    let ended = follow(command, &mut out, |_| tell());
    if out.over {
        return Ok(Err((JobProblem::TooLarge, None)));
    }
    let ended = ended?;
    // runuser reports a signal as 128 and more.
    ensure!(ended.code.is_some_and(|code| code < 128), "The packing was stopped");
    Ok(pack::said(&ended).map(|packed| ReleaseCopy {
        folder,
        sha256: build::hex(out.sum.finalize()),
        bytes: out.bytes,
        files: packed.files,
        unpacked: packed.unpacked,
    }))
}

impl<H: Host> Jobs<'_, H> {
    /// A build of this ID can wait for its deploy, and has a status of its own.
    pub(super) fn without_release(&self, id: &str) -> Result<()> {
        ensure!(
            !ready(&self.dir).join(id).try_exists()?,
            "A release waits here under this ID already. Send the job with a new one."
        );
        Ok(())
    }

    /// Before a release comes.
    pub(super) fn admit_release(&self, site: u64, owner: &str) -> Result<()> {
        let (record, _) = registry::for_job(self.host, site, owner)?;
        ensure!(!record.may_run(), "Put this site to sleep first.");
        // The unit can only get a folder that is there, and this server may never have built anything.
        let ready = ready(&self.dir);
        for folder in [ready.parent().context("Bad path")?, &ready] {
            self.host.private_folder(folder.to_str().context("Bad path")?)?;
        }
        Ok(())
    }

    /// Where a release is until it is whole.
    fn part(&self, id: &str) -> PathBuf {
        ready(&self.dir).join(format!("{id}.part"))
    }

    /// Sends the release that is live now. A deploy meanwhile changes nothing: the folder is read only once.
    pub(super) fn send_release(
        &self,
        status: &mut JobStatus,
        (site, owner): (u64, &str),
        upload: &Upload,
        command: impl FnOnce(&SiteTarget, &str) -> Command,
    ) -> Result<Option<JobProblem>> {
        let site = match registry::for_job(self.host, site, owner) {
            Ok((_, site)) => site,
            Err(error) => return problem(Err(error)),
        };
        let folder = match release::live(self.host, &site) {
            Ok(Some(folder)) => folder,
            // Also when `current` leads to something that no deploy made.
            Ok(None) | Err(_) => return Ok(Some(JobProblem::NoLiveRelease)),
        };
        let mut sent = Err(None);
        let problem = self.seal(status, upload, |sealed, tell| {
            let (problem, said) = match send(command(&site, &folder), folder, sealed, MOST_PACKED, tell)? {
                Ok(copy) => (None, Ok(copy)),
                Err((problem, place)) => (Some(problem), Err(place)),
            };
            sent = said;
            Ok(problem)
        })?;
        match sent {
            // Storage can still have refused the end.
            Ok(copy) => status.release_copy = problem.is_none().then_some(copy),
            Err(place) => status.in_the_way = place,
        }
        Ok(problem)
    }

    /// Keeps a release for the deploy. Nothing else on the server changes.
    pub(super) fn take_release(
        &self,
        status: &mut JobStatus,
        site: (u64, &str),
        release: &ReleaseCopy,
        download: &Download,
        object: impl for<'o> FnOnce(&'o Download, &'o Got) -> Object<'o>,
    ) -> Result<Option<JobProblem>> {
        let got = Got::default();
        let result = self.keep_release(status, site, release, object(download, &got), download, &got);
        let problem = problem(result)?;
        if problem == Some(JobProblem::DiskSpace) && status.space.is_none() {
            // It was there when the job began.
            status.space = self.lacks(release).ok().flatten().and_then(build::Short::space);
        }
        Ok(problem)
    }

    fn keep_release(
        &self,
        status: &mut JobStatus,
        (site, owner): (u64, &str),
        release: &ReleaseCopy,
        object: Object<'_>,
        download: &Download,
        got: &Got,
    ) -> Result<()> {
        asleep(self.host, site, owner)?;
        if let Some(short) = self.lacks(release)? {
            status.space = short.space();
            return Err(match status.space {
                Some(_) => JobProblem::DiskSpace.into(),
                None => JobProblem::DiskFiles.into(),
            });
        }
        let part = self.part(&status.id);
        fs::create_dir(&part).map_err(unsaved)?;
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(part.join(RELEASE))
            .map_err(unsaved)?;
        let key = download.key().context("Invalid key")?;
        let sum = self.fetch(status, object, key, got, &mut Summed::new(&file, release.bytes))?;
        ensure!(
            sum == (release.bytes, release.sha256.clone()),
            JobProblem::BackupDamaged
        );
        file.sync_all().map_err(unsaved)?;
        file.rewind()?;
        check::check(&mut BufReader::with_capacity(64 * 1024, file), release)?;
        // Somebody can have woken or removed it meanwhile.
        asleep(self.host, site, owner)?;
        File::open(&part)?.sync_all()?;
        let ready = ready(&self.dir);
        // Never over a folder with something in it.
        fs::rename(part, ready.join(&status.id))?;
        File::open(ready)?.sync_all()?;
        status.release_copy = Some(release.clone());
        Ok(())
    }

    /// Reads the object to its end, where the seal is checked. Returns the size and the sum of what was in it.
    fn fetch(
        &self,
        status: &mut JobStatus,
        object: Object<'_>,
        key: [u8; 16],
        got: &Got,
        out: &mut Summed<impl Write>,
    ) -> Result<(u64, String)> {
        let mut plain = open(object, key)?;
        let mut buffer = vec![0; 64 * 1024];
        let mut reported = Instant::now();
        loop {
            let read = match plain.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => read,
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(_) => return Err(got.problem.get().unwrap_or(JobProblem::BackupDamaged).into()),
            };
            if let Err(error) = out.write_all(&buffer[..read]) {
                // More than the other server said.
                ensure!(!out.over, JobProblem::BackupDamaged);
                return Err(unsaved(error));
            }
            status.bytes = got.bytes.get();
            if reported.elapsed() >= PROGRESS {
                self.write(status)?;
                reported = Instant::now();
            }
        }
        Ok((out.bytes, build::hex(out.sum.finalize_reset())))
    }

    /// Room for the packed file here and once more in the folder of the site, and for what is in it.
    fn lacks(&self, release: &ReleaseCopy) -> Result<Option<build::Short>> {
        let room = self.host.room(&ready(&self.dir).to_string_lossy())?;
        let needed = build::reserve(&room) + 2 * release.bytes + release.unpacked;
        Ok(build::short(&room, needed, u64::from(release.files) + MORE_FILES))
    }

    /// What a job that ends without a release left. The daily clean-up tries again, so this is no reason to keep a
    /// result back.
    pub(super) fn drop_taken(&self, status: &JobStatus, state: JobState) {
        if status.kind != JobKind::TakeRelease || state == JobState::Succeeded {
            return;
        }
        if let Err(error) = build::remove_folder(&self.part(&status.id)) {
            eprintln!("Cannot remove the release of a job that failed: {error:#}");
        }
    }
}

fn unsaved(error: io::Error) -> anyhow::Error {
    match error.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => JobProblem::DiskSpace.into(),
        _ => error.into(),
    }
}

#[cfg(test)]
mod tests;
