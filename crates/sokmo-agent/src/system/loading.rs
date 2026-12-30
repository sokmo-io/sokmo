use super::{Host, Result, SYSTEMCTL, install_files};
use anyhow::Context;

pub(crate) struct Pending<'a> {
    path: &'a str,
    pub(super) interrupted: bool,
}

/// Only loads completed by the same command under the same lock can share a mark.
pub(crate) fn begin<'a>(host: &impl Host, path: &'a str, changed: bool) -> Result<Option<Pending<'a>>> {
    let interrupted = host.exists(path)?;
    if !changed && !interrupted {
        return Ok(None);
    }
    if !interrupted {
        host.save(path, b"")
            .with_context(|| format!("Could not save {path}. Check that /var/lib/sokmo is writable."))?;
    }
    Ok(Some(Pending { path, interrupted }))
}

impl Pending<'_> {
    pub fn finish(self, host: &impl Host) -> Result<()> {
        host.install(self.path, None).with_context(|| {
            format!(
                "Could not remove {}. Check permissions on /var/lib/sokmo before the next run.",
                self.path
            )
        })
    }
}

/// A failed load rolls the files back. After a successful load the caller completes the marked work.
pub(super) fn change_and_load<'a, 'mark>(
    host: &impl Host,
    mark: &'mark str,
    files: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
    load: impl FnOnce() -> Result<()>,
) -> Result<Option<Pending<'mark>>> {
    let files: Vec<_> = files.into_iter().collect();
    let mut changed = false;
    for (path, next) in &files {
        if host.config(path)?.as_deref() != *next {
            changed = true;
            break;
        }
    }
    let pending = begin(host, mark, changed)?;
    if pending.is_some() {
        install_files(host, files, |_| load())?;
    }
    Ok(pending)
}

/// A daemon reload alone cannot finish enabling a timer or replacing its schedule.
pub(crate) fn timer_mark(name: &str) -> String {
    format!("/var/lib/sokmo/{name}-loading")
}

pub(crate) fn reload<'a, 'mark>(
    host: &impl Host,
    mark: &'mark str,
    files: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
) -> Result<Option<Pending<'mark>>> {
    change_and_load(host, mark, files, || host.exec(SYSTEMCTL, &["daemon-reload"]).map(drop))
}
