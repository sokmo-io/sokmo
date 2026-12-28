//! `redis mend`: takes away what a lost power leaves behind the data, before each start of a Redis and as its user.
//!
//! The disk can know the new size of a file before it has what was written last. Then the file ends in zeros, and Valkey
//! does not start with it. It writes no zero after its last command, so they are never data. What was not written
//! whole before them Valkey leaves out itself (`aof-load-truncated`).
//!
//! Only the last file of its list is mended. When an earlier one lost its end, the commands of the next would run on
//! data that is not theirs, so this must not hide it. With zeros in an earlier one, Valkey refuses to start.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::Path;

use anyhow::{Context, Result};

const BLOCK: u64 = 64 * 1024;

/// systemd says in `STATE_DIRECTORY` where the data is.
pub fn mend(data: Option<&OsStr>) -> Result<()> {
    last_file(Path::new(data.context("No folder")?))
}

fn last_file(data: &Path) -> Result<()> {
    let folder = data.join("appendonlydir");
    // Valkey writes the list and the base whole, and gives them their name after that.
    let list = match fs::read_to_string(folder.join("appendonly.aof.manifest")) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        list => list?,
    };
    let Some(name) = list.lines().rev().find_map(added_to) else {
        return Ok(());
    };
    let cut = without_zeros(&mut File::options().read(true).write(true).open(folder.join(name))?)?;
    if cut > 0 {
        println!("Took {cut} empty bytes off the end of {name}");
    }
    Ok(())
}

/// From `file appendonly.aof.2.incr.aof seq 2 type i`.
fn added_to(line: &str) -> Option<&str> {
    let words: Vec<_> = line.split_whitespace().collect();
    let after = |key| {
        words
            .chunks(2)
            .find(|pair| pair[0] == key)
            .and_then(|pair| pair.get(1).copied())
    };
    (after("type") == Some("i")).then(|| after("file"))?
}

/// How many zeros it took off the end.
fn without_zeros(file: &mut File) -> Result<u64> {
    let size = file.metadata()?.len();
    let mut end = size;
    while end > 0 {
        let from = end.saturating_sub(BLOCK);
        file.seek(SeekFrom::Start(from))?;
        let mut block = Vec::new();
        file.by_ref().take(end - from).read_to_end(&mut block)?;
        if let Some(last) = block.iter().rposition(|byte| *byte != 0) {
            end = from + u64::try_from(last)? + 1;
            break;
        }
        end = from;
    }
    if end < size {
        file.set_len(end)?;
        file.sync_all()?;
    }
    Ok(size - end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(zeros: usize) -> Vec<u8> {
        [b"*2\r\n$3\r\nGET\r\n$3\r\na\0b\r\n".as_slice(), &vec![0; zeros]].concat()
    }

    #[test]
    fn only_zeros_at_the_end_go() {
        let data = tempfile::tempdir().unwrap();
        last_file(data.path()).unwrap();
        let folder = data.path().join("appendonlydir");
        fs::create_dir(&folder).unwrap();
        last_file(data.path()).unwrap();
        let list = "file appendonly.aof.1.base.rdb seq 1 type b\nfile appendonly.aof.1.incr.aof seq 1 type i\n";
        fs::write(folder.join("appendonly.aof.manifest"), list).unwrap();
        let file = folder.join("appendonly.aof.1.incr.aof");
        for (before, after) in [
            (with(0), with(0)),
            (with(3), with(0)),
            // More than one block.
            (with(200_000), with(0)),
            (vec![0; 70_000], Vec::new()),
            (Vec::new(), Vec::new()),
        ] {
            fs::write(&file, before).unwrap();
            last_file(data.path()).unwrap();
            assert!(fs::read(&file).unwrap() == after);
        }
    }

    #[test]
    fn only_the_last_file_of_the_list_is_mended() {
        let data = tempfile::tempdir().unwrap();
        let folder = data.path().join("appendonlydir");
        fs::create_dir(&folder).unwrap();
        let list = "file appendonly.aof.1.base.rdb seq 1 type b\nfile appendonly.aof.1.incr.aof seq 1 type h\n\
                    file appendonly.aof.2.incr.aof seq 2 type i\nfile appendonly.aof.10.incr.aof seq 10 type i\n";
        fs::write(folder.join("appendonly.aof.manifest"), list).unwrap();
        let others = ["1.base.rdb", "1.incr.aof", "2.incr.aof", "11.incr.aof"];
        for name in others.iter().chain(&["10.incr.aof"]) {
            fs::write(folder.join(format!("appendonly.aof.{name}")), with(3)).unwrap();
        }
        last_file(data.path()).unwrap();
        for name in others {
            assert!(
                fs::read(folder.join(format!("appendonly.aof.{name}"))).unwrap() == with(3),
                "{name}"
            );
        }
        assert!(fs::read(folder.join("appendonly.aof.10.incr.aof")).unwrap() == with(0));
    }
}
