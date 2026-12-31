//! Reads a backup from storage as one stream, and goes on where it was after a break.

use std::cell::Cell;
use std::io::{self, BufReader, ErrorKind, Read};
use std::os::fd::AsRawFd;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use age::{DecryptError, Decryptor, stream::StreamReader};
use age_core::format::{FileKey, Stanza};
use anyhow::{Context, Result, ensure};
use sokmo_engine::job::JobProblem;
use sokmo_engine::restore::Download;

/// Seconds to wait before each new try without any progress.
const WAITS: &[u64] = &[1, 4, 15, 60];
/// How long storage may send nothing while the restore waits for it.
const SILENCE: Duration = Duration::from_secs(120);

/// What is left when the reader is inside another one.
#[derive(Default)]
pub struct Got {
    /// Bytes read from storage.
    pub bytes: Cell<u64>,
    /// Why the download ended early.
    pub problem: Cell<Option<JobProblem>>,
}

pub struct Object<'a> {
    download: &'a Download,
    got: &'a Got,
    waits: &'a [u64],
    tries: usize,
    curl: Option<Child>,
}

impl Drop for Object<'_> {
    fn drop(&mut self) {
        if let Some(mut curl) = self.curl.take() {
            let _ = curl.kill();
            let _ = curl.wait();
        }
    }
}

impl<'a> Object<'a> {
    pub fn new(download: &'a Download, got: &'a Got) -> Self {
        Self {
            download,
            got,
            waits: WAITS,
            tries: 0,
            curl: None,
        }
    }

    #[cfg(test)]
    pub fn waiting(mut self, waits: &'a [u64]) -> Self {
        self.waits = waits;
        self
    }

    fn fail(&self, problem: JobProblem) -> io::Error {
        self.got.problem.set(Some(problem));
        ErrorKind::Other.into()
    }

    /// Bytes from the running curl. None means that it has no more.
    fn piece(&mut self, buffer: &mut [u8]) -> Result<usize> {
        #[cfg(test)]
        if let Some(data) = self.download.url.strip_prefix("data:;base64,") {
            use base64::{Engine, prelude::BASE64_STANDARD};
            let bytes = BASE64_STANDARD.decode(data)?;
            return Ok((&bytes[self.got.bytes.get() as usize..]).read(buffer)?);
        }
        if self.curl.is_none() {
            self.curl = Some(get(&self.download.url, self.got.bytes.get())?);
        }
        let curl = self.curl.as_mut().context("no curl")?;
        let stdout = curl.stdout.as_mut().context("no output")?;
        let mut wait = libc::pollfd {
            fd: stdout.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: wait is one writable pollfd and stdout stays open during the call.
        let ready = unsafe { libc::poll(&raw mut wait, 1, SILENCE.as_millis() as libc::c_int) };
        if ready == 0 {
            let _ = curl.kill();
            return Ok(0);
        }
        ensure!(ready > 0, io::Error::last_os_error());
        Ok(stdout.read(buffer)?)
    }

    /// What curl said at its end: its exit code, and the HTTP status or 0.
    fn ended(&mut self) -> Result<(Option<i32>, u16)> {
        let mut curl = self.curl.take().context("no curl")?;
        let mut said = String::new();
        curl.stderr.take().context("no errors")?.read_to_string(&mut said)?;
        Ok((curl.wait()?.code(), said.trim().parse().unwrap_or_default()))
    }
}

impl Read for Object<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            let left = self.download.bytes - self.got.bytes.get();
            if left == 0 || buffer.is_empty() {
                return Ok(0);
            }
            let most = buffer.len().min(usize::try_from(left).unwrap_or(usize::MAX));
            match self.piece(&mut buffer[..most]) {
                Ok(read) if read > 0 => {
                    self.tries = 0;
                    self.got.bytes.set(self.got.bytes.get() + read as u64);
                    return Ok(read);
                }
                Err(error) if error.downcast_ref().map(io::Error::kind) == Some(ErrorKind::Interrupted) => continue,
                _ => {}
            }
            match self.ended() {
                // Storage gave all it has, and that is less than the backup was.
                Ok((Some(0), 200..=299)) => return Err(self.fail(JobProblem::BackupDamaged)),
                // A redirect is another region's answer. The signature is only for this host.
                Ok((_, 300..=399 | 401 | 403 | 404 | 410 | 416)) => {
                    return Err(self.fail(JobProblem::DownloadRefused));
                }
                _ => {}
            }
            let Some(seconds) = self.waits.get(self.tries) else {
                return Err(self.fail(JobProblem::DownloadFailed));
            };
            self.tries += 1;
            std::thread::sleep(Duration::from_secs(*seconds));
        }
    }
}

/// One `GET` with curl, from this byte on. PostgreSQL can be slower than storage, so there is no
/// limit on time or speed here.
fn get(url: &str, from: u64) -> Result<Child> {
    let resume = if from > 0 {
        format!("continue-at = {from}\n")
    } else {
        String::new()
    };
    let settings = format!("url = \"{url}\"\n{resume}write-out = \"%{{stderr}}%{{http_code}}\"\n");
    let reader = super::upload::curl_pipe(&settings)?;
    Ok(Command::new("/usr/bin/curl")
        .args(["-q", "--silent", "--fail", "--http1.1", "--proto", "=https,http"])
        .args(["--connect-timeout", "15", "--keepalive-time", "30"])
        .args(["--config", &format!("/dev/fd/{}", reader.as_raw_fd())])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?)
}

/// Knows the key of one file, and nothing about whose it is.
struct OneFile([u8; 16]);

impl age::Identity for OneFile {
    fn unwrap_stanza(&self, _: &Stanza) -> Option<Result<FileKey, DecryptError>> {
        Some(Ok(FileKey::new(Box::new(self.0))))
    }
}

pub type Plain<'a> = StreamReader<BufReader<Object<'a>>>;

/// The backup as `pg_dump` wrote it. age checks every piece, and that the last one is there.
pub fn open<'a>(object: Object<'a>, key: [u8; 16]) -> Result<Plain<'a>, JobProblem> {
    let got = object.got;
    let because = |problem| got.problem.get().unwrap_or(problem);
    let sealed = BufReader::with_capacity(64 * 1024, object);
    let sealed = Decryptor::new_buffered(sealed).map_err(|_| because(JobProblem::BackupDamaged))?;
    sealed
        .decrypt(std::iter::once(&OneFile(key) as _))
        .map_err(|error| match error {
            DecryptError::Io(_) => because(JobProblem::BackupDamaged),
            _ => because(JobProblem::BackupKey),
        })
}
