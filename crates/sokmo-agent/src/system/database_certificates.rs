//! Looks at the certificates of the databases. `configure` renews them.

use crate::host::Host;
use anyhow::{Context, Result, ensure};
use sokmo_engine::database::DatabaseKind;
use sokmo_engine::provision::ProvisionRole;

use super::mysql_config;

/// What is wrong with the certificates of the databases that sites reach over the internet. Every site there
/// checks them, so one that ended stops them all.
pub(super) fn problems(host: &impl Host) -> Vec<String> {
    let programs = super::role(host).and_then(|role| match role {
        ProvisionRole::Database => crate::remote_db::public_programs(host),
        _ => Ok(Vec::new()),
    });
    let programs = match programs {
        Ok(programs) => programs,
        Err(error) => {
            return vec![format!(
                "Could not read which sites use the databases: {}",
                super::reason(&error)
            )];
        }
    };
    let wrong = |kind: DatabaseKind| {
        let name = kind.name();
        match certificate(host, kind) {
            Ok(None) => None,
            Ok(Some(State::Ends(date, true))) => Some(format!(
                "The certificate of {name} expired on {date}. Sokmo tries to renew it every hour."
            )),
            Ok(Some(State::Ends(date, false))) => Some(format!(
                "The certificate of {name} expires on {date}. Sokmo tries to renew it every hour."
            )),
            Ok(Some(State::NoCopy)) => Some(format!(
                "{name} lost its copy of the certificate. Sokmo tries to put it back every hour."
            )),
            Ok(Some(State::Unused(None))) => Some(format!(
                "{name} may not use its new certificate yet. Sokmo tries again every hour."
            )),
            Ok(Some(State::Unused(Some(date)))) => Some(format!(
                "{name} may still use its old certificate, which ends on {date}. Sokmo tries again every hour."
            )),
            Err(error) => Some(format!(
                "Could not read the certificate of {name} ({}). Sokmo tries to renew it every hour.",
                super::reason(&error)
            )),
        }
    };
    programs.into_iter().filter_map(wrong).collect()
}

enum State {
    /// Soon, or already.
    Ends(String, bool),
    /// There is a new one, and nobody has seen the program show it. With the end of the old one.
    Unused(Option<String>),
    /// The program still shows it, but would miss it at its next start.
    NoCopy,
}

fn certificate(host: &impl Host, kind: DatabaseKind) -> Result<Option<State>> {
    const LIMIT: usize = 8192;
    let file = crate::remote_db::certificate_file(kind);
    let pem = host
        .config_start(&format!("{file}.pem"), (LIMIT + 1) as u64)?
        .context("the file is missing")?;
    ensure!(!pem.is_empty(), "the file is empty");
    ensure!(pem.len() <= LIMIT, "the file is too large");
    let answer = host
        .run(
            "/usr/bin/openssl",
            &["x509", "-noout", "-enddate"],
            pem.as_bytes(),
            &[0],
        )
        .context("could not check the end date")?;
    let (date, until) = end(&answer).context("unknown end date")?;
    let now = i64::try_from(host.now()?)?;
    if until < now.saturating_add(60 * 86_400) {
        return Ok(Some(State::Ends(date, until <= now)));
    }
    if kind != DatabaseKind::Postgresql && !mysql_config::has_certificate(host)? {
        return Ok(Some(State::NoCopy));
    }
    let old = host.config_start(&format!("{file}.old"), 100)?;
    Ok(old.map(|text| State::Unused(end(&text).map(|(date, _)| date))))
}

/// `notAfter=Jan 28 08:00:00 2027 GMT` for people, and in Unix seconds.
fn end(answer: &str) -> Option<(String, i64)> {
    let text = answer.trim().strip_prefix("notAfter=")?;
    let until = crate::security::unix(text)?;
    let words: Vec<_> = text.split_whitespace().collect();
    let [month, day, time, year, "GMT"] = words[..] else {
        return None;
    };
    Some((format!("{day} {month} {year}, {} UTC", time.get(..5)?), until))
}
