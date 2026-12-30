//! Sends a stream to storage in equal parts, each held in memory until storage has it.

use std::cell::Cell;
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use base64::{Engine, prelude::BASE64_STANDARD};
use md5::{Digest, Md5};
use sokmo_engine::job::{JobProblem, PREFERRED_PARTS, Upload};

/// Seconds to wait before each new try of a part.
const WAITS: &[u64] = &[1, 4, 15, 60];

/// What is left when the writer is gone or inside another one.
#[derive(Default)]
pub struct Sent {
    /// Bytes that storage has accepted.
    pub bytes: Cell<u64>,
    /// Why the upload ended early.
    pub problem: Cell<Option<JobProblem>>,
}

pub struct Parts<'a> {
    upload: &'a Upload,
    sent: &'a Sent,
    waits: &'a [u64],
    part: Vec<u8>,
    size: usize,
    number: usize,
}

impl<'a> Parts<'a> {
    pub fn new(upload: &'a Upload, sent: &'a Sent) -> Self {
        let size = upload.part_mib as usize * 1024 * 1024;
        Self {
            upload,
            sent,
            waits: WAITS,
            part: Vec::with_capacity(size),
            size,
            number: 0,
        }
    }

    /// Sends what is left. Without this the object misses its end, and the panel sees that.
    pub fn finish(mut self) -> io::Result<()> {
        self.send()
    }

    fn send(&mut self) -> io::Result<()> {
        self.number += 1;
        let problem = match self.upload.part_url(self.number) {
            Some(url) => put_with_retries(self.number, self.waits, || put(&url, &self.part)),
            None => Some(JobProblem::TooLarge),
        };
        if let Some(problem) = problem {
            self.sent.problem.set(Some(problem));
            return Err(ErrorKind::Other.into());
        }
        self.sent.bytes.set(self.sent.bytes.get() + self.part.len() as u64);
        self.part.clear();
        Ok(())
    }
}

fn put_with_retries(number: usize, waits: &[u64], mut put: impl FnMut() -> Result<u16>) -> Option<JobProblem> {
    let mut waits = waits.iter();
    loop {
        let answer = put();
        // If storage accepted part 1,001, a later refusal cannot mean a limit of 1,000.
        let limited = number == PREFERRED_PARTS + 1
            && matches!(answer, Ok(status @ 400..=499) if !matches!(status, 401 | 403 | 408 | 429));
        let problem = match answer {
            Ok(200..=299) => return None,
            Ok(404) if limited => return Some(JobProblem::UploadPartLimit),
            // A redirect is another region's answer. The signature is only for this host.
            Ok(300..=399 | 401 | 403 | 404) => return Some(JobProblem::UploadRefused),
            // Storage also says 400 when a part arrived too slowly or damaged, so it gets its tries.
            _ if limited => JobProblem::UploadPartLimit,
            _ => JobProblem::UploadFailed,
        };
        let Some(seconds) = waits.next() else {
            return Some(problem);
        };
        std::thread::sleep(Duration::from_secs(*seconds));
    }
}

impl Write for Parts<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        // Only when more follows, so the last part is never empty.
        if self.part.len() == self.size {
            self.send()?;
        }
        let taken = data.len().min(self.size - self.part.len());
        self.part.extend_from_slice(&data[..taken]);
        Ok(taken)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Others can read a program's arguments, so the URL goes through a pipe.
pub(super) fn curl_pipe(settings: &str) -> Result<io::PipeReader> {
    let (reader, mut writer) = io::pipe()?;
    ensure!(
        // SAFETY: reader owns this open descriptor. F_SETFD takes an integer flag mask.
        unsafe { libc::fcntl(reader.as_raw_fd(), libc::F_SETFD, 0) } == 0,
        "Could not prepare the pipe"
    );
    writer.write_all(settings.as_bytes())?;
    drop(writer);
    Ok(reader)
}

/// One `PUT` with curl. Returns the HTTP status, or 0 when there was no answer.
fn put(url: &str, part: &[u8]) -> Result<u16> {
    let settings = format!(
        "url = \"{url}\"\n\
         upload-file = \"-\"\n\
         header = \"Content-Length: {}\"\n\
         header = \"Content-MD5: {}\"\n\
         header = \"Transfer-Encoding:\"\n\
         header = \"Expect:\"\n\
         output = \"/dev/null\"\n\
         write-out = \"%{{http_code}}\"\n",
        part.len(),
        BASE64_STANDARD.encode(Md5::digest(part)),
    );
    let reader = curl_pipe(&settings)?;
    let mut curl = Command::new("/usr/bin/curl")
        .args(["-q", "--silent", "--http1.1", "--proto", "=https,http"])
        .args(["--connect-timeout", "15", "--max-time", "1800"])
        .args(["--speed-limit", "1000", "--speed-time", "60"])
        .args(["--config", &format!("/dev/fd/{}", reader.as_raw_fd())])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    drop(reader);
    // Storage can answer before it has everything. Its answer says more than the broken pipe.
    let _ = curl.stdin.take().context("no input")?.write_all(part);
    let mut answer = String::new();
    curl.stdout.take().context("no output")?.read_to_string(&mut answer)?;
    curl.wait()?;
    Ok(answer.trim().parse()?)
}

#[cfg(test)]
pub mod tests;
