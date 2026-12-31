//! Read the database definition as data. Nothing else printed by pg_restore goes to psql.
use super::{Context, JobProblem, Programs, Result, Stdio, Write, collect, runuser_failed};

const LIMIT: usize = 64 * 1024;

pub(super) fn read(programs: &Programs, head: &[u8]) -> Result<Locale> {
    let mut child = programs
        .command("pg_restore")
        // --create always includes DATABASE. An empty list excludes the rest of the schema.
        .args([
            "--create",
            "--schema-only",
            "--file=-",
            "--use-list=/dev/null",
            "--no-owner",
            "--format=custom",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context(JobProblem::DatabaseUnavailable)?;
    let output = collect(child.stdout.take().context("no output")?, LIMIT + 1);
    // As with --list, the reader can close the pipe before the end of the head.
    let _ = child.stdin.take().context("no input")?.write_all(head);
    let ended = child.wait()?;
    let script = output.join().unwrap_or_default();
    if runuser_failed(ended) {
        return Err(JobProblem::DatabaseUnavailable.into());
    }
    if !ended.success() || script.len() > LIMIT {
        return Err(JobProblem::BackupLocaleUnknown.into());
    }
    definition(&script).context(JobProblem::BackupLocaleUnknown)
}

fn definition(script: &str) -> Option<Locale> {
    let mut lines = script.lines().map(str::trim).filter(|line| !line.is_empty());
    let line = lines.find(|line| {
        !line.starts_with("--")
            && !line.starts_with("\\restrict ")
            && !line.starts_with("SET ")
            && !line.starts_with("SELECT pg_catalog.set_config('search_path', ")
    })?;
    let locale = parse(line)?;
    // Versions with \restrict lift it just before the connection to the new database.
    if let Some(next) = lines.next()
        && !next.starts_with("\\connect ")
        && !next.starts_with("\\unrestrict ")
    {
        return None;
    }
    (!lines.any(|line| line.to_ascii_uppercase().starts_with("CREATE DATABASE "))).then_some(locale)
}

// Server encodings, excluding the client-only encodings after KOI8U.
const ENCODINGS: &[&str] = &[
    "SQL_ASCII",
    "EUC_JP",
    "EUC_CN",
    "EUC_KR",
    "EUC_TW",
    "EUC_JIS_2004",
    "UTF8",
    "MULE_INTERNAL",
    "LATIN1",
    "LATIN2",
    "LATIN3",
    "LATIN4",
    "LATIN5",
    "LATIN6",
    "LATIN7",
    "LATIN8",
    "LATIN9",
    "LATIN10",
    "WIN1256",
    "WIN1258",
    "WIN866",
    "WIN874",
    "KOI8R",
    "WIN1251",
    "WIN1252",
    "ISO_8859_5",
    "ISO_8859_6",
    "ISO_8859_7",
    "ISO_8859_8",
    "WIN1250",
    "WIN1253",
    "WIN1254",
    "WIN1255",
    "WIN1257",
    "KOI8U",
];

#[derive(Debug)]
enum Provider {
    Libc,
    Icu(String, Option<String>),
    Builtin(String),
}

#[derive(Debug)]
pub(super) struct Locale {
    encoding: &'static str,
    collate: String,
    ctype: String,
    provider: Provider,
}

pub(super) fn parse(line: &str) -> Option<Locale> {
    if line.len() > 4096 || line.contains(['\0', '\n', '\r']) || line.contains("--") {
        return None;
    }
    let mut input = Input(line.strip_suffix(';')?);
    input.word("CREATE")?;
    input.word("DATABASE")?;
    input.identifier()?;
    input.word("WITH")?;
    input.key("TEMPLATE")?;
    input.word("template0")?;
    let locale = input.locale()?;
    if input.key("COLLATION_VERSION").is_some() {
        input.literal(64, "._-")?;
    }
    if input.key("TABLESPACE").is_some() {
        input.identifier()?;
    }
    input.0.is_empty().then_some(locale)
}

impl Locale {
    pub(super) fn sql(&self) -> String {
        let Self {
            encoding,
            collate,
            ctype,
            provider,
        } = self;
        let mut sql = format!(
            "TEMPLATE template0 ENCODING '{encoding}' LC_COLLATE '{collate}' LC_CTYPE '{ctype}' LOCALE_PROVIDER "
        );
        match provider {
            Provider::Libc => sql.push_str("libc"),
            Provider::Builtin(name) => sql.push_str(&format!("builtin BUILTIN_LOCALE '{name}'")),
            Provider::Icu(name, rules) => {
                sql.push_str(&format!("icu ICU_LOCALE '{name}'"));
                if let Some(rules) = rules {
                    sql.push_str(&format!(" ICU_RULES '{rules}'"));
                }
            }
        }
        sql
    }
}

struct Input<'a>(&'a str);

impl<'a> Input<'a> {
    fn locale(&mut self) -> Option<Locale> {
        self.key("ENCODING")?;
        let name = self.literal(16, "_")?;
        let encoding = *ENCODINGS.iter().find(|value| value.eq_ignore_ascii_case(name))?;
        self.key("LOCALE_PROVIDER")?;
        let provider = self.token();
        let (collate, ctype) = if self.key("LOCALE").is_some() {
            let both = self.literal(128, "._-@")?;
            (both, both)
        } else {
            self.key("LC_COLLATE")?;
            let collate = self.literal(128, "._-@")?;
            self.key("LC_CTYPE")?;
            (collate, self.literal(128, "._-@")?)
        };
        let provider = match provider.to_ascii_lowercase().as_str() {
            "libc" => Provider::Libc,
            "builtin" => {
                self.key("BUILTIN_LOCALE")?;
                Provider::Builtin(self.literal(128, "._-")?.into())
            }
            "icu" => {
                self.key("ICU_LOCALE")?;
                let name = self.literal(128, "._-@=")?;
                let rules = if self.key("ICU_RULES").is_some() {
                    Some(self.literal(1024, " &<>=,._-")?.into())
                } else {
                    None
                };
                Provider::Icu(name.into(), rules)
            }
            _ => return None,
        };
        Some(Locale {
            encoding,
            collate: collate.into(),
            ctype: ctype.into(),
            provider,
        })
    }

    fn token(&mut self) -> &'a str {
        let (word, rest) = self.0.split_once(' ').unwrap_or((self.0, ""));
        self.0 = rest.trim_start_matches(' ');
        word
    }

    fn word(&mut self, expected: &str) -> Option<()> {
        if !self.0.split(' ').next()?.eq_ignore_ascii_case(expected) {
            return None;
        }
        self.token();
        Some(())
    }

    fn key(&mut self, name: &str) -> Option<()> {
        let mut rest = Input(self.0);
        rest.word(name)?;
        rest.word("=")?;
        *self = rest;
        Some(())
    }

    fn literal(&mut self, limit: usize, extra: &str) -> Option<&'a str> {
        let (value, rest) = self.0.strip_prefix('\'')?.split_once('\'')?;
        if !(1..=limit).contains(&value.len()) || !value.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
        {
            return None;
        }
        self.after_quote(rest)?;
        Some(value)
    }

    fn after_quote(&mut self, rest: &'a str) -> Option<()> {
        self.0 = if rest.is_empty() {
            rest
        } else {
            rest.strip_prefix(' ')?.trim_start_matches(' ')
        };
        Some(())
    }

    // Neither identifier is used. PostgreSQL doubles a quote inside a quoted name.
    fn identifier(&mut self) -> Option<()> {
        if let Some(mut rest) = self.0.strip_prefix('"') {
            let mut length = 0;
            loop {
                let (part, tail) = rest.split_once('"')?;
                if !part.chars().all(|c| c.is_ascii_alphanumeric() || " _.-".contains(c)) {
                    return None;
                }
                length += part.len();
                let Some(more) = tail.strip_prefix('"') else {
                    self.after_quote(tail)?;
                    return (1..=63).contains(&length).then_some(());
                };
                length += 1;
                rest = more;
            }
        }
        let name = self.token();
        (name.len() <= 63
            && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$')))
        .then_some(())
    }
}
