//! What a build prints, in a file that the panel reads while it grows. Each line has its step in front.

use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use anyhow::Result;
use sokmo_engine::build::{LOG_PART, LogLine, LogPart};
use sokmo_engine::job::JobStep;

/// What one step may print before only its end is kept.
const ROOM: usize = 96 * 1024;
/// About as long as the name of a step.
const NAME: usize = 20;
/// How many lines of the end are kept.
const LAST: usize = 100;
/// The longest line, in characters.
const LINE: usize = 1000;
const HIDDEN: &str = "[hidden]";

pub struct Log {
    file: File,
    step: JobStep,
    room: usize,
    last: VecDeque<String>,
    left_out: usize,
    secrets: Vec<String>,
}

impl Log {
    /// Every one of `secrets` is replaced in every line.
    pub fn new(path: &Path, secrets: Vec<String>) -> Result<Self> {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)?;
        Ok(Self {
            file,
            step: JobStep::Starting,
            room: ROOM,
            last: VecDeque::new(),
            left_out: 0,
            secrets,
        })
    }

    /// Ends the lines of one step and begins those of the next.
    pub fn step(&mut self, step: JobStep) {
        self.end();
        self.step = step;
        self.room = ROOM;
    }

    pub fn say(&mut self, line: &str) {
        let line = self.fit(line);
        if line.is_empty() {
            return;
        }
        if let Some(room) = self.room.checked_sub(line.len() + NAME) {
            self.room = room;
            self.write(&line);
            return;
        }
        self.room = 0;
        self.last.push_back(line);
        if self.last.len() > LAST {
            self.last.pop_front();
            self.left_out += 1;
        }
    }

    /// The reason for a failure is mostly at the end.
    pub fn end(&mut self) {
        if self.left_out > 0 {
            self.write(&format!("({} lines are left out here)", self.left_out));
            self.left_out = 0;
        }
        for line in std::mem::take(&mut self.last) {
            self.write(&line);
        }
    }

    fn fit(&self, line: &str) -> String {
        let mut line = line.to_owned();
        // Before the cut, which could leave the start of one.
        for secret in &self.secrets {
            if line.contains(secret) {
                line = line.replace(secret, HIDDEN);
            }
        }
        match line.char_indices().nth(LINE) {
            Some((end, _)) => format!("{} ...", &line[..end]),
            None => line,
        }
    }

    fn write(&mut self, line: &str) {
        let step = serde_json::to_string(&self.step).unwrap_or_default();
        // A full disk ends the build by itself, and a line less is no reason to.
        let _ = self
            .file
            .write_all(format!("{}\t{line}\n", step.trim_matches('"')).as_bytes());
    }
}

/// The lines from a position on, as many as fit into one answer.
pub fn read(path: &Path, from: u64) -> Result<LogPart> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Ok(LogPart {
                next: from,
                ..LogPart::default()
            });
        }
        Err(error) => return Err(error.into()),
    };
    let size = file.metadata()?.len();
    file.seek(SeekFrom::Start(from.min(size)))?;
    let mut data = Vec::new();
    file.take(LOG_PART as u64).read_to_end(&mut data)?;
    // A line that is being written comes the next time.
    let end = data.iter().rposition(|byte| *byte == b'\n').map_or(0, |at| at + 1);
    let lines = String::from_utf8_lossy(&data[..end])
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .map(|(step, text)| LogLine {
            step: serde_json::from_value(step.into()).unwrap_or(JobStep::Unknown),
            text: text.to_owned(),
        })
        .collect();
    let next = from.min(size) + end as u64;
    Ok(LogPart {
        next,
        more: end > 0 && next < size,
        lines,
    })
}
