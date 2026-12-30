//! Changes files together: all of them, or none. The old ones go back without needing new room.

use anyhow::{Result, ensure};

use crate::host::Host;

/// Validate the whole set together. For example, every site shares one web server configuration.
pub fn change<'a>(
    host: &impl Host,
    files: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
    apply: impl FnOnce() -> Result<()>,
) -> Result<()> {
    install_files(host, files, |changed| if changed { apply() } else { Ok(()) })
}

pub(crate) fn install_files<'a>(
    host: &impl Host,
    files: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
    apply: impl FnOnce(bool) -> Result<()>,
) -> Result<()> {
    let mut before = Vec::new();
    let result = (|| {
        for (path, next) in files {
            let old = host.config(path)?;
            if old.as_deref() != next {
                // Without room for the copy, this file does not change at all. One that goes away needs none.
                if old.is_some()
                    && let Err(error) = host.keep(path)
                    && next.is_some()
                {
                    return Err(error);
                }
                before.push((path, old));
                host.install(path, next)?;
            }
        }
        apply(!before.is_empty())
    })();
    if let Err(error) = result {
        // One that cannot go back must not keep the others from it.
        let restore = |(path, old): (&str, Option<String>)| {
            let failed = go_back(host, path, old.as_deref()).err();
            forget(host, path);
            Some(format!("{path} ({:#})", failed?))
        };
        let failed: Vec<_> = before.into_iter().rev().filter_map(restore).collect();
        ensure!(
            failed.is_empty(),
            "Failed to restore {} after {error:#}",
            failed.join(", ")
        );
        return Err(error);
    }
    for (path, old) in &before {
        if old.is_some() {
            forget(host, path);
        }
    }
    Ok(())
}

/// One that stays does no harm. The next change of the file replaces it.
pub(super) fn forget(host: &impl Host, path: &str) {
    if let Err(error) = host.forget(path) {
        eprintln!("Could not remove the copy of {path}: {error:#}");
    }
}

/// The copy first: it needs no room.
fn go_back(host: &impl Host, path: &str, old: Option<&str>) -> Result<()> {
    if let Some(old) = old
        && host.put_back(path, old).unwrap_or(false)
    {
        return Ok(());
    }
    host.install(path, old)
}
