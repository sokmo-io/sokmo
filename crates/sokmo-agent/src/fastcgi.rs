//! Asks a site's own PHP-FPM for one page, with the values Caddy would send. This needs no DNS and no
//! certificate, and it is the only way to ask a server that no visitor can reach yet.

use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use sokmo_engine::laravel_php::{ENTRY, PUBLIC};

/// Laravel's headers are far smaller. The rest of an answer is read and thrown away.
const HEADERS: usize = 64 * 1024;

const BEGIN: u8 = 1;
const END: u8 = 3;
const PARAMS: u8 = 4;
const STDIN: u8 = 5;
const STDOUT: u8 = 6;

/// A `GET` over HTTPS.
pub struct Page<'a> {
    pub domain: &'a str,
    /// Such as `/up`.
    pub path: &'a str,
    /// The release's own folder, not `current`.
    pub release: &'a str,
}

/// The HTTP status of the page. `owner` is who must own the socket, for one in a folder that the
/// site can write to.
pub fn status(socket: &str, owner: Option<u32>, page: &Page, limit: Duration) -> Result<u16> {
    let public = format!("{}/{PUBLIC}", page.release);
    let script = format!("{public}/{ENTRY}");
    let name = format!("/{ENTRY}");
    let deadline = Instant::now() + limit;
    let stream = open(socket, owner, limit)?;
    let answer = ask(
        stream,
        &[
            ("GATEWAY_INTERFACE", "CGI/1.1"),
            ("SERVER_SOFTWARE", "sokmo-agent"),
            ("SERVER_PROTOCOL", "HTTP/1.1"),
            ("SERVER_NAME", page.domain),
            ("SERVER_PORT", "443"),
            ("REQUEST_SCHEME", "https"),
            ("HTTPS", "on"),
            ("REMOTE_ADDR", "127.0.0.1"),
            ("REQUEST_METHOD", "GET"),
            ("REQUEST_URI", page.path),
            ("QUERY_STRING", ""),
            ("DOCUMENT_ROOT", &public),
            ("DOCUMENT_URI", &name),
            ("SCRIPT_NAME", &name),
            ("SCRIPT_FILENAME", &script),
            ("HTTP_HOST", page.domain),
            ("HTTP_USER_AGENT", "sokmo-agent"),
        ],
        deadline,
    )?;
    http_status(&answer)
}

/// The numbers of PHP-FPM itself, as JSON.
pub fn fpm_status(socket: &str, owner: u32, limit: Duration) -> Result<String> {
    let answer = get(
        socket,
        Some(owner),
        &[
            ("REQUEST_METHOD", "GET"),
            ("SCRIPT_NAME", "/status"),
            ("SCRIPT_FILENAME", "/status"),
            ("QUERY_STRING", "json"),
        ],
        limit,
    )?;
    body(answer)
}

/// What a script of the agent prints in the PHP-FPM that visitors use, up to [`HEADERS`]. It is in no release.
pub fn script(socket: &str, path: &str, values: &[(&str, &str)], limit: Duration) -> Result<String> {
    let (folder, _) = path.rsplit_once('/').context("Not a whole path")?;
    let mut params = vec![
        ("REQUEST_METHOD", "GET"),
        ("SCRIPT_NAME", path),
        ("SCRIPT_FILENAME", path),
        ("DOCUMENT_ROOT", folder),
        ("QUERY_STRING", ""),
    ];
    params.extend(values);
    body(get(socket, None, &params, limit)?)
}

fn body(answer: Vec<u8>) -> Result<String> {
    let text = String::from_utf8(answer)?;
    let (_, body) = text.split_once("\r\n\r\n").context("An answer without headers")?;
    Ok(body.to_owned())
}

fn get(socket: &str, owner: Option<u32>, params: &[(&str, &str)], limit: Duration) -> Result<Vec<u8>> {
    let give_up = Instant::now() + limit;
    ask(open(socket, owner, limit)?, params, give_up)
}

/// Connects to a socket that `owner` must own. See [`status`].
pub fn open(socket: &str, owner: Option<u32>, limit: Duration) -> Result<UnixStream> {
    // Connecting has no time limit of its own, and waits while the server's queue is full. A thread
    // that still waits ends with the process.
    let (sender, connected) = mpsc::channel();
    let path = socket.to_owned();
    thread::spawn(move || sender.send(connect(&path, owner)));
    connected
        .recv_timeout(limit)
        .map_err(anyhow::Error::from)
        .flatten()
        .with_context(|| format!("No answer on {socket}"))
}

/// A site could put a link to another program's socket there, between any check and the connection.
/// So the check and the connection use one open file.
#[cfg(target_os = "linux")]
fn connect(socket: &str, owner: Option<u32>) -> Result<UnixStream> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};

    let Some(owner) = owner else {
        return Ok(UnixStream::connect(socket)?);
    };
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
        .open(socket)?;
    let found = file.metadata()?;
    ensure!(found.file_type().is_socket() && found.uid() == owner, "Unsafe socket");
    Ok(UnixStream::connect(format!("/proc/self/fd/{}", file.as_raw_fd()))?)
}

/// Only for tests on a developer's computer.
#[cfg(not(target_os = "linux"))]
fn connect(socket: &str, _: Option<u32>) -> Result<UnixStream> {
    Ok(UnixStream::connect(socket)?)
}

fn ask(mut stream: UnixStream, values: &[(&str, &str)], give_up: Instant) -> Result<Vec<u8>> {
    let mut params = Vec::new();
    for (key, value) in values {
        for text in [key, value] {
            // The long form is allowed for every length.
            params.extend((u32::try_from(text.len())? | 1 << 31).to_be_bytes());
        }
        params.extend(key.bytes().chain(value.bytes()));
    }
    stream.set_write_timeout(Some(left(give_up)?))?;
    let mut request = Vec::new();
    // A responder that closes the connection afterwards.
    record(&mut request, BEGIN, &[0, 1, 0, 0, 0, 0, 0, 0])?;
    record(&mut request, PARAMS, &params)?;
    record(&mut request, PARAMS, &[])?;
    record(&mut request, STDIN, &[])?;
    stream.write_all(&request)?;

    let mut answer = Vec::new();
    loop {
        let mut head = [0; 8];
        fill(&mut stream, &mut head, give_up)?;
        let mut body = vec![0; usize::from(u16::from_be_bytes([head[4], head[5]])) + usize::from(head[6])];
        fill(&mut stream, &mut body, give_up)?;
        body.truncate(body.len() - usize::from(head[6]));
        match head[1] {
            STDOUT if answer.len() < HEADERS => answer.extend(body),
            END => {
                ensure!(body.get(4) == Some(&0), "PHP-FPM refused the request");
                return Ok(answer);
            }
            _ => {}
        }
    }
}

fn record(out: &mut Vec<u8>, kind: u8, body: &[u8]) -> Result<()> {
    let [high, low] = u16::try_from(body.len())?.to_be_bytes();
    out.extend([1, kind, 0, 1, high, low, 0, 0]);
    out.extend(body);
    Ok(())
}

/// Like `read_exact`, but a slow answer cannot take longer than the whole limit.
fn fill(stream: &mut UnixStream, mut part: &mut [u8], give_up: Instant) -> Result<()> {
    while !part.is_empty() {
        stream.set_read_timeout(Some(left(give_up)?))?;
        match stream.read(part) {
            Ok(0) => anyhow::bail!("The answer was cut off"),
            Ok(read) => part = &mut part[read..],
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

pub fn left(give_up: Instant) -> Result<Duration> {
    let left = give_up.saturating_duration_since(Instant::now());
    ensure!(!left.is_zero(), "No answer in time");
    Ok(left)
}

/// PHP sends a `Status` header for everything but 200.
fn http_status(answer: &[u8]) -> Result<u16> {
    let text = String::from_utf8_lossy(answer);
    let (headers, _) = text.split_once("\r\n\r\n").context("An answer without headers")?;
    let status = headers
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("status"));
    match status {
        Some((_, value)) => Ok(value.split_whitespace().next().context("An empty status")?.parse()?),
        None => Ok(200),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    const SOON: Duration = Duration::from_secs(5);

    fn page(release: &str) -> Page<'_> {
        Page {
            domain: "shop.example.com",
            path: "/up",
            release,
        }
    }

    /// Asks a server that answers `bytes` and then closes.
    fn answer(bytes: Vec<u8>, limit: Duration) -> Result<u16> {
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        theirs.write_all(&bytes).unwrap();
        let open = limit < SOON;
        if !open {
            theirs.shutdown(std::net::Shutdown::Write).unwrap();
        }
        let status =
            ask(ours, &[("REQUEST_URI", "/x")], Instant::now() + limit).and_then(|answer| http_status(&answer));
        drop(theirs);
        status
    }

    fn records(parts: &[(u8, &[u8])]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for (kind, body) in parts {
            record(&mut bytes, *kind, body).unwrap();
        }
        bytes
    }

    const DONE: (u8, &[u8]) = (END, &[0; 8]);

    #[test]
    fn the_status_is_read_from_whole_and_split_answers() {
        for (parts, expected) in [
            (vec![(STDOUT, &b"X: 1\r\n\r\nStatus: 500"[..]), DONE], 200),
            (
                vec![(STDOUT, &b"Status: 503 Service Unavailable\r\n\r\n"[..]), DONE],
                503,
            ),
            // 7: PHP's error output. Then a header in two pieces.
            (
                vec![
                    (7, &b"Status: 1"[..]),
                    (STDOUT, b"statu"),
                    (STDOUT, b"s: 302\r\n\r\nx"),
                    DONE,
                ],
                302,
            ),
        ] {
            assert_eq!(answer(records(&parts), SOON).unwrap(), expected);
        }
        let mut padded = vec![1, STDOUT, 0, 1, 0, 4, 3, 0];
        padded.extend(b"\r\n\r\npad");
        padded.extend(records(&[DONE]));
        assert_eq!(answer(padded, SOON).unwrap(), 200);
    }

    #[test]
    fn an_answer_without_an_end_is_no_answer() {
        let healthy = (STDOUT, &b"X: 1\r\n\r\n"[..]);
        assert!(answer(records(&[healthy]), SOON).is_err(), "cut off");
        assert!(answer(records(&[(STDOUT, b"no headers"), DONE]), SOON).is_err());
        assert!(
            answer(records(&[(END, &[0, 0, 0, 0, 1, 0, 0, 0])]), SOON).is_err(),
            "refused"
        );
        let started = Instant::now();
        assert!(
            answer(records(&[healthy]), Duration::from_millis(50)).is_err(),
            "too slow"
        );
        assert!(started.elapsed() < SOON);
    }

    /// Against the real program, where this machine has it.
    #[test]
    fn a_real_php_fpm_understands_the_request() {
        let Some(fpm) = ["/usr/sbin/php-fpm8.5".into(), herd()]
            .into_iter()
            .find(|path: &std::path::PathBuf| path.exists())
        else {
            eprintln!("skipped: no php-fpm");
            return;
        };
        let dir = tempfile::Builder::new().prefix("fpm").tempdir_in("/tmp").unwrap();
        let path = |name: &str| dir.path().join(name).display().to_string();
        std::fs::create_dir(path("public")).unwrap();
        std::fs::write(
            path("public/index.php"),
            "<?php $s = $_SERVER; if ($s['REQUEST_URI'] === '/long') { echo str_repeat('x', 300000); exit; }
             $right = [$s['REQUEST_METHOD'], $s['HTTPS'], $s['HTTP_HOST'], $s['SCRIPT_NAME']]
                 === ['GET', 'on', 'shop.example.com', '/index.php'];
             http_response_code($s['REQUEST_URI'] === '/up' && $right ? 200 : 500);",
        )
        .unwrap();
        let socket = path("web.sock");
        std::fs::write(
            path("pool.conf"),
            format!("[global]\nerror_log = /dev/null\n[x]\nlisten = {socket}\npm = static\npm.max_children = 1\n"),
        )
        .unwrap();
        let mut server = Command::new(fpm)
            .args(["--nodaemonize", "--fpm-config", &path("pool.conf")])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let give_up = Instant::now() + Duration::from_secs(20);
        while UnixStream::connect(&socket).is_err() && Instant::now() < give_up {
            std::thread::sleep(Duration::from_millis(50));
        }
        let release = dir.path().display().to_string();
        // SAFETY: getuid takes no arguments and only reads the real user ID.
        let uid = unsafe { libc::getuid() };
        let get = |path| status(&socket, Some(uid), &Page { path, ..page(&release) }, SOON);
        let answers = [get("/up"), get("/other"), get("/long")].map(|answer| answer.ok());
        let missing = status(&socket, Some(uid), &page("/nowhere"), SOON).ok();
        let foreign = status(&socket, Some(uid + 1), &page(&release), SOON).is_err();
        // Killed outright, it would leave its worker behind.
        // SAFETY: the child has not been reaped, so its PID still belongs to it.
        unsafe { libc::kill(server.id() as i32, libc::SIGTERM) };
        server.wait().unwrap();
        assert_eq!(answers, [Some(200), Some(500), Some(200)]);
        assert_eq!(missing, Some(404));
        assert!(foreign || !cfg!(target_os = "linux"));
    }

    fn herd() -> std::path::PathBuf {
        let home = std::env::var("HOME").unwrap_or_default();
        format!("{home}/Library/Application Support/Herd/bin/php85-fpm").into()
    }
}
