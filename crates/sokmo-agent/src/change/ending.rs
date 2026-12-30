//! Ends Xdebug and PCOV on a site: in time, or because the agent goes.

use super::*;

/// Takes the temporary extensions away from a site when their time is over. There is no trial: the site
/// ran without them before, and nothing may keep them on.
pub fn end_temporary(host: &impl Host, id: u64) -> Result<()> {
    // The next minute tries again.
    let Some(_own) = host::try_own_lock(host, id)? else {
        return Ok(());
    };
    let _locks = site_locks(host)?;
    // PHP-FPM ends its requests first, and visitors wait on the socket.
    finish(host, id, &["try-restart"]).map(drop)
}

/// The same while dpkg waits to remove the agent. No later minute tries again, so a busy site is an error.
pub fn end_for_removal(host: &impl Host, id: u64) -> Result<()> {
    const BUSY: &str = "a deploy or another change of this site is running";
    let _own = host::try_own_lock(host, id)?.context(BUSY)?;
    let _locks = host::try_site_locks(host)?.context("another command of the agent is running")?;
    // One site can need 12 seconds to end its requests. systemd goes on with that without the agent.
    ensure!(finish(host, id, &["--no-block", "try-restart"])?, BUSY);
    Ok(())
}

/// `restart` is how systemd is asked to restart the web unit. False when a deploy or another change must
/// end first.
fn finish(host: &impl Host, id: u64, restart: &[&str]) -> Result<bool> {
    let Some(_hold) = try_hold(host, id)? else {
        return Ok(false);
    };
    let Some(record) = registry::one(host, id)? else {
        return Ok(true);
    };
    if host.exists(&registry::removing(id))? {
        return Ok(false);
    }
    repair(host, &record)?;
    let (record, site, _, _) = crate::registered(host, std::slice::from_ref(&record), id)?;
    // A deploy checks its release soon.
    if busy(host, &site)? {
        return Ok(false);
    }
    let (lasting, held) = (record.site.php_extensions.lasting(), record.site.php_extensions_held);
    let marker = Marker {
        php: record.site.php.context("Not a PHP site")?,
        settings: None,
        extensions: Some(Chosen {
            on: lasting,
            until: None,
        }),
        held: (held.within(lasting) != held).then_some(held.within(lasting)),
    };
    let (next, files) = on(host, record, marker)?;
    extensions::link(host, &next.site.target()?, next.site.php_extensions_held)?;
    write(host, id, marker, &files)?;
    let restarted = systemctl(host, restart, &[site.web_unit()]).and(systemctl(
        host,
        &["--no-block", "try-restart"],
        &site.worker_units(),
    ));
    next.save(host)?;
    let _ = host.install(&registry::changing(id), None);
    restarted.map(|()| true)
}
