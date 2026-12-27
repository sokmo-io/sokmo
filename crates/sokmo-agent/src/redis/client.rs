//! Asks the Redis of a site. The site's user can put a server of its own at the socket, so an answer is only
//! what somebody says: it has an end in time and in size, and nothing in it is believed.

use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};

use crate::fastcgi;

/// All answers of one connection together. A look at 10,000 keys takes far less.
const MOST: usize = 16 * 1024 * 1024;

/// A list in a list in a list.
const DEEPEST: u8 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Text(Vec<u8>),
    Number(i64),
    List(Vec<Reply>),
    Nothing,
}

impl Reply {
    /// Words for people. A key can have any bytes.
    pub fn text(&self) -> Result<&str> {
        match self {
            Self::Text(text) => Ok(std::str::from_utf8(text)?),
            _ => bail!("Redis gave no text"),
        }
    }
}

/// Sends the commands together and reads one answer for each. When Redis refuses one, there is no answer at all.
pub fn ask(socket: &str, owner: u32, commands: &[&[&str]], limit: Duration) -> Result<Vec<Reply>> {
    let give_up = Instant::now() + limit;
    talk(fastcgi::open(socket, Some(owner), limit)?, commands, give_up)
}

fn talk(mut stream: UnixStream, commands: &[&[&str]], give_up: Instant) -> Result<Vec<Reply>> {
    let mut request = Vec::new();
    for words in commands {
        request.extend(format!("*{}\r\n", words.len()).bytes());
        for word in *words {
            request.extend(format!("${}\r\n{word}\r\n", word.len()).bytes());
        }
    }
    stream.set_write_timeout(Some(fastcgi::left(give_up)?))?;
    stream.write_all(&request)?;
    let mut answers = Answers {
        stream,
        give_up,
        came: Vec::new(),
        read: 0,
    };
    commands.iter().map(|_| answers.next(DEEPEST)).collect()
}

struct Answers {
    stream: UnixStream,
    give_up: Instant,
    came: Vec<u8>,
    /// How much of `came` is read.
    read: usize,
}

impl Answers {
    fn next(&mut self, deep: u8) -> Result<Reply> {
        let line = String::from_utf8(self.line()?).context("Not an answer of Redis")?;
        let mut rest = line.chars();
        let (kind, rest) = (rest.next(), rest.as_str());
        Ok(match kind {
            Some('+') => Reply::Text(rest.into()),
            Some(':') => Reply::Number(rest.parse()?),
            // Its text can name a key.
            Some('-') => bail!(
                "Redis refused a command: {}",
                rest.split(' ').next().unwrap_or_default()
            ),
            Some('$' | '*') if rest == "-1" => Reply::Nothing,
            Some('$') => {
                let size: usize = rest.parse()?;
                ensure!(size <= MOST, "The answer of Redis is too large");
                let mut text = self.take(size + 2)?;
                text.truncate(size);
                Reply::Text(text)
            }
            Some('*') => {
                ensure!(deep > 0, "Not an answer of Redis");
                // Each entry takes bytes, so `more` ends a list without an end.
                let count: usize = rest.parse()?;
                let mut list = Vec::new();
                for _ in 0..count {
                    list.push(self.next(deep - 1)?);
                }
                Reply::List(list)
            }
            _ => bail!("Not an answer of Redis"),
        })
    }

    fn line(&mut self) -> Result<Vec<u8>> {
        let mut looked = 0;
        let size = loop {
            let rest = &self.came[self.read..];
            if let Some(at) = rest[looked..].iter().position(|byte| *byte == b'\n') {
                break looked + at + 1;
            }
            looked = rest.len();
            self.more()?;
        };
        let mut line = self.take(size)?;
        ensure!(line.ends_with(b"\r\n"), "Not an answer of Redis");
        line.truncate(size - 2);
        Ok(line)
    }

    fn take(&mut self, size: usize) -> Result<Vec<u8>> {
        while self.came.len() - self.read < size {
            self.more()?;
        }
        let taken = self.came[self.read..self.read + size].to_vec();
        self.read += size;
        Ok(taken)
    }

    fn more(&mut self) -> Result<()> {
        ensure!(self.came.len() <= MOST, "The answer of Redis is too large");
        self.stream.set_read_timeout(Some(fastcgi::left(self.give_up)?))?;
        let mut part = [0; 16 * 1024];
        match self.stream.read(&mut part) {
            Ok(0) => bail!("The answer was cut off"),
            Ok(size) => self.came.extend(&part[..size]),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOON: Duration = Duration::from_secs(5);

    /// The answers of a server that says `bytes`, and what it was asked.
    fn said(bytes: &[u8], commands: &[&[&str]], limit: Duration) -> (Result<Vec<Reply>>, String) {
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        theirs.write_all(bytes).unwrap();
        let answer = talk(ours, commands, Instant::now() + limit);
        let mut asked = String::new();
        theirs.read_to_string(&mut asked).unwrap();
        (answer, asked)
    }

    #[test]
    fn each_command_has_its_answer() {
        let (answer, asked) = said(
            b"+OK\r\n*2\r\n$1\r\n0\r\n*2\r\n$8\r\nqueues:a\r\n$2\r\n\r\n\r\n:12\r\n$-1\r\n",
            &[&["SELECT", "0"], &["SCAN", "0"], &["LLEN", "é"], &["GET", "x"]],
            SOON,
        );
        let text = |text: &str| Reply::Text(text.into());
        assert_eq!(
            answer.unwrap(),
            [
                text("OK"),
                Reply::List(vec![text("0"), Reply::List(vec![text("queues:a"), text("\r\n")])]),
                Reply::Number(12),
                Reply::Nothing
            ]
        );
        assert!(asked.starts_with("*2\r\n$6\r\nSELECT\r\n$1\r\n0\r\n"));
        assert!(asked.contains("$4\r\nLLEN\r\n$2\r\né\r\n"));
    }

    #[test]
    fn a_false_server_cannot_hold_the_agent_or_fill_its_memory() {
        let ask = |bytes: &[u8], limit| said(bytes, &[&["PING"]], limit).0;
        assert!(ask(b"-OOM secret-key is too large\r\n", SOON).is_err_and(|e| !format!("{e:#}").contains("secret")));
        for bytes in [
            &b"*1\r\n*1\r\n*1\r\n*1\r\n:1\r\n"[..],
            b"$99999999999\r\n",
            b"$-5\r\n",
            b"HTTP/1.1 200 OK\r\n",
            b"+OK\n",
            b"\r\n",
            b"\xff\r\n",
        ] {
            assert!(ask(bytes, SOON).is_err(), "{bytes:?}");
        }
        // It says nothing more.
        let begun = Instant::now();
        assert!(ask(b"*9999999999\r\n:1\r\n", Duration::from_millis(100)).is_err());
        assert!(begun.elapsed() < SOON);
    }
}
