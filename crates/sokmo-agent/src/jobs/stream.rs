//! What a command prints, on its way to storage: read as it comes, sealed, and sent in parts.

use std::io::{ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::process::{Command, Stdio};
use std::time::Instant;

use age::stream::StreamWriter;
use anyhow::{Context, Result, ensure};
use sokmo_engine::job::{JobProblem, JobStatus, Upload};

use super::upload::{Parts, Sent};
use super::{Jobs, PROGRESS};
use crate::host::Host;

// The newer post-quantum keys need age 1.3, and a backup must open with the age that Ubuntu has.
#[expect(deprecated)]
pub(super) fn recipient(upload: &Upload) -> Result<age::x25519::Recipient> {
    upload
        .recipient
        .parse()
        .map_err(|_| anyhow::anyhow!("Invalid public key"))
}

/// What takes the data, and what says now and then how much storage has.
type Sealed<'a> = StreamWriter<Parts<'a>>;
type Tell<'a> = &'a mut dyn FnMut() -> Result<()>;

impl<H: Host> Jobs<'_, H> {
    /// Data leaves this process encrypted or not at all. `send` writes it. When that ends with a problem, storage
    /// does not get the end.
    pub(super) fn seal(
        &self,
        status: &mut JobStatus,
        upload: &Upload,
        send: impl FnOnce(&mut Sealed<'_>, Tell<'_>) -> Result<Option<JobProblem>>,
    ) -> Result<Option<JobProblem>> {
        let sent = Sent::default();
        let recipient = recipient(upload)?;
        let encryptor = age::Encryptor::with_recipients(std::iter::once(&recipient as _))?;
        let result = (|| {
            let mut sealed = encryptor.wrap_output(Parts::new(upload, &sent))?;
            let problem = send(&mut sealed, &mut || {
                status.bytes = sent.bytes.get();
                self.write(status)
            })?;
            if problem.is_none() {
                sealed.finish()?.finish()?;
            }
            Ok(problem)
        })();
        status.bytes = sent.bytes.get();
        // When storage fails, the command fails too. Storage is the reason to report.
        sent.problem.get().map_or(result, |problem| Ok(Some(problem)))
    }
}

/// How a command ended.
pub(super) struct Ended {
    /// `None` after a signal.
    pub code: Option<i32>,
    /// How much it printed.
    pub bytes: u64,
    /// The start of its errors.
    pub errors: String,
}

/// Passes on and counts what the command prints. An error means that `out` takes no more.
pub(super) fn follow(
    mut command: Command,
    out: &mut impl Write,
    mut progress: impl FnMut(u64) -> Result<()>,
) -> Result<Ended> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdout = child.stdout.take().context("no output")?;
    let mut stderr = child.stderr.take().context("no errors")?;
    let mut fds = [stdout.as_raw_fd(), stderr.as_raw_fd()].map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    let (mut bytes, mut errors) = (0, Vec::new());
    let mut buffer = vec![0; 64 * 1024];
    let mut reported = Instant::now();
    while fds.iter().any(|entry| entry.fd >= 0) {
        // SAFETY: both pipes have a writable pollfd. Watching both keeps a full pipe from blocking the other.
        if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) } < 0 {
            let error = std::io::Error::last_os_error();
            ensure!(error.kind() == ErrorKind::Interrupted, error);
            continue;
        }
        if fds[0].revents != 0 {
            match stdout.read(&mut buffer)? {
                0 => fds[0].fd = -1,
                read => {
                    out.write_all(&buffer[..read])?;
                    bytes += read as u64;
                }
            }
        }
        if fds[1].revents != 0 {
            match stderr.read(&mut buffer)? {
                0 => fds[1].fd = -1,
                read if errors.len() < buffer.len() => errors.extend_from_slice(&buffer[..read]),
                _ => {}
            }
        }
        if reported.elapsed() >= PROGRESS {
            progress(bytes)?;
            reported = Instant::now();
        }
    }
    let code = child.wait()?.code();
    progress(bytes)?;
    Ok(Ended {
        code,
        bytes,
        errors: String::from_utf8_lossy(&errors).into_owned(),
    })
}
