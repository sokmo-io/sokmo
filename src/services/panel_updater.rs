//! The root-owned updater on the panel's own server. The panel cannot install anything itself: it
//! sends a version number to a socket, and reads the status and log that the updater writes.
//! `ops/install.sh` sets up the other end.

use std::io;
use std::path::PathBuf;
use std::time::Duration;

use laravel::container::singleton;
use laravel::time::Timestamp;
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::net::UnixStream;

use crate::support::version::Version;

const MAX_STATUS_BYTES: u64 = 16 * 1024;
/// The end of a long log is where the error is.
const MAX_LOG_BYTES: u64 = 64 * 1024;

pub struct PanelUpdater {
    socket: PathBuf,
    state: PathBuf,
    boot_id: PathBuf,
}

#[singleton]
async fn panel_updater() -> laravel::Result<PanelUpdater> {
    Ok(PanelUpdater {
        socket: "/run/sokmo-update.sock".into(),
        state: "/var/lib/sokmo-update".into(),
        boot_id: "/proc/sys/kernel/random/boot_id".into(),
    })
}

/// What the updater last wrote about its run.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Report {
    pub to: String,
    pub state: ReportState,
    pub step: String,
    /// The version that serves now.
    pub serving: String,
    pub boot_id: String,
    pub started_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReportState {
    Running,
    Succeeded,
    Failed,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    Accepted,
    Refused(String),
}

impl PanelUpdater {
    /// An updater whose files are all in one directory, for tests.
    pub fn in_directory(directory: PathBuf) -> Self {
        Self {
            socket: directory.join("socket"),
            boot_id: directory.join("boot_id"),
            state: directory,
        }
    }

    pub fn is_installed(&self) -> bool {
        self.socket.exists()
    }

    pub async fn request(&self, version: Version) -> laravel::Result<Answer> {
        let exchange = async {
            let mut stream = UnixStream::connect(&self.socket).await?;
            stream.write_all(format!("{version}\n").as_bytes()).await?;
            let mut answer = String::new();
            stream.take(256).read_to_string(&mut answer).await?;
            Ok::<_, io::Error>(answer)
        };
        let answer = tokio::time::timeout(Duration::from_secs(15), exchange).await??;
        match answer.trim() {
            "accepted" => Ok(Answer::Accepted),
            answer => match answer.strip_prefix("refused ") {
                Some(reason) => Ok(Answer::Refused(reason.to_owned())),
                None => Err(laravel::Error::msg("the updater gave no valid answer")),
            },
        }
    }

    pub async fn report(&self) -> laravel::Result<Option<Report>> {
        let Some(text) = self.read_end("status.json", MAX_STATUS_BYTES).await? else {
            return Ok(None);
        };
        let report: Report = serde_json::from_str(&text)?;
        Timestamp::from_second(report.updated_at)?;
        Ok(Some(report))
    }

    pub async fn log(&self) -> laravel::Result<String> {
        Ok(self.read_end("log", MAX_LOG_BYTES).await?.unwrap_or_default())
    }

    /// Whether the server started again after the report was written.
    pub async fn restarted_since(&self, report: &Report) -> laravel::Result<bool> {
        let boot_id = tokio::fs::read_to_string(&self.boot_id).await?;
        Ok(boot_id.trim() != report.boot_id)
    }

    async fn read_end(&self, file: &str, limit: u64) -> laravel::Result<Option<String>> {
        let mut file = match tokio::fs::File::open(self.state.join(file)).await {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let size = file.metadata().await?.len();
        file.seek(io::SeekFrom::Start(size.saturating_sub(limit))).await?;
        let mut bytes = Vec::new();
        file.take(limit).read_to_end(&mut bytes).await?;
        Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
    }
}
