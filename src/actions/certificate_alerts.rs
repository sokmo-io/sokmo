//! Only a fresh look at the certificates can start or end a warning.

use std::collections::HashMap;
use std::time::Duration;

use laravel::db;
use laravel::task;
use laravel::time::Timestamp;
use sokmo_engine::security::Certificate;

use super::{security, site_domains};
use crate::models::{Server, ServerSecurity, SetupStatus, Site};
use crate::notifications::{certificate_notice, notify};
use crate::services::dns::{DnsStatus, Resolver};
use crate::support::writes::boxed_transaction;

// Caddy (CertMagic's DefaultRenewalWindowRatio) and Nginx's certbot normally renew with a third left,
// about 30 days out of 90. Waiting for the last week and the last fifth leaves time for repeated tries
// by certbot.timer (docs/decisions/0029, https://eff-certbot.readthedocs.io/en/stable/using.html#renewing-certificates).
const WARNING_DAYS: i64 = 7;

/// Names whose DNS is asked at the same time, and for how long in all. The next look asks the rest.
const AT_ONCE: usize = 8;
const LOOKUPS: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    Warn,
    Recovered,
}

fn change(cert: &Certificate, now: i64, warned: Option<i64>) -> Option<Change> {
    let from = Timestamp::from_second(cert.from?).ok()?.as_second();
    let end = Timestamp::from_second(cert.until?).ok()?.as_second();
    if from > now || end <= now || warned.is_some_and(|old| from <= old) {
        return None;
    }
    let left = end - now;
    if left <= WARNING_DAYS * 86_400 && left * 5 <= end - from {
        Some(Change::Warn)
    } else if cert.trusted && warned.is_some() {
        Some(Change::Recovered)
    } else {
        None
    }
}

pub(super) async fn check(server: &Server, at: Timestamp, readings: &[Certificate]) -> laravel::Result<()> {
    if readings.is_empty() || security::too_old(at) {
        return Ok(());
    }
    let server_id = server.id;
    let open: HashMap<_, _> = db::query!(
        "SELECT a.site_id, a.name, a.begins FROM certificate_alerts a
         JOIN sites s ON s.id = a.site_id WHERE s.server_id = {server_id}"
    )
    .select_as::<(i64, String, i64)>()
    .await?
    .into_iter()
    .map(|(id, name, begins)| ((id as u64, name), begins))
    .collect();
    let mut changed: Vec<_> = readings
        .iter()
        .filter_map(|cert| {
            let warned = open.get(&(cert.site, cert.name.clone())).copied();
            Some((cert.clone(), change(cert, at.as_second(), warned)?))
        })
        .collect();
    if changed.is_empty() {
        return Ok(());
    }
    changed.sort_by_key(|(cert, _)| cert.until);
    let dns = laravel::resolve::<dyn Resolver>().await?;
    let addresses = server.public_addresses();
    let end = tokio::time::Instant::now() + LOOKUPS;
    let found = task::map(changed, AT_ONCE, async |(cert, change)| {
        let asked = tokio::time::timeout_at(end, site_domains::dns_of(&cert.name, &addresses, &*dns)).await;
        // Without an answer nobody knows whether visitors see this certificate.
        let found = asked.ok().and_then(Result::ok);
        Ok::<_, laravel::Error>(found.map(|found| (cert, change, found)))
    })
    .await?;
    for (cert, change, found) in found.into_iter().flatten() {
        if let Err(error) = Box::pin(tell(server, at, &cert, change, &found)).await {
            tracing::warn!(%error, site_id = cert.site, "could not record a certificate alert");
        }
    }
    Ok(())
}

/// Whether visitors of this name get the certificate of the server itself. One site can have names behind a proxy
/// and names that lead straight to the server, so the DNS of the name decides before the settings of the site.
fn is_shown(site: &Site, name: &String, dns: &DnsStatus) -> bool {
    site.hostnames().contains(name)
        && match dns.status {
            "matches" => true,
            "proxied" => false,
            _ => site.arrival.is_direct() && !site.behind.contains_key(name),
        }
}

async fn tell(
    server: &Server,
    at: Timestamp,
    cert: &Certificate,
    change: Change,
    found: &DnsStatus,
) -> laravel::Result<()> {
    let name = &cert.name;
    let sites = || {
        Site::for_work()
            .filter(Site::server_id.eq(server.id) & Site::team_id.eq(server.team_id))
            .filter(Site::setup_status.eq(SetupStatus::Ok) & Site::removing_at.is_null())
    };
    Box::pin(boxed_transaction(async || {
        let site = sites().lock_for_update().find(cert.site).await?;
        let Some(site) = site.filter(|site| is_shown(site, name, found)) else {
            return Ok(());
        };
        // A newer look or a change to the site can overtake the DNS question.
        if !ServerSecurity::query()
            .filter(ServerSecurity::server_id.eq(server.id) & ServerSecurity::certificates_at.eq(at))
            .exists()
            .await?
        {
            return Ok(());
        }
        let id = site.id;
        let (Some(begins), Some(ends)) = (cert.from, cert.until) else {
            return Ok(());
        };
        let claimed = match change {
            Change::Warn => {
                db::query!(
                    "INSERT INTO certificate_alerts (site_id, name, begins) VALUES ({id}, {name}, {begins})
                     ON CONFLICT (site_id, name) DO UPDATE SET begins = excluded.begins
                     WHERE certificate_alerts.begins < excluded.begins"
                )
                .update()
                .await?
            }
            Change::Recovered => {
                db::query!(
                    "DELETE FROM certificate_alerts WHERE site_id = {id} AND name = {name} AND begins < {begins}"
                )
                .delete()
                .await?
            }
        };
        if claimed != 0 {
            let notice = certificate_notice(&site, found, Timestamp::from_second(ends)?, change);
            if notify(notice).await? == 0 && change == Change::Warn {
                db::query!("DELETE FROM certificate_alerts WHERE site_id = {id} AND name = {name}")
                    .delete()
                    .await?;
            }
        }
        Ok(())
    }))
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400;
    const NOW: i64 = 1_800_000_000;

    fn reading(left: i64, lifetime: i64) -> Certificate {
        Certificate {
            from: Some(NOW + left - lifetime),
            until: Some(NOW + left),
            trusted: true,
            ..Certificate::default()
        }
    }

    #[test]
    fn only_the_last_week_after_normal_renewal_counts() {
        let state = |left, days| change(&reading(left, days * DAY), NOW, None);
        assert_eq!(state(30 * DAY, 90), None);
        assert_eq!(state(7 * DAY + 1, 90), None);
        assert_eq!(state(7 * DAY, 90), Some(Change::Warn));
        assert_eq!(state(2 * DAY, 6), None);
        assert_eq!(state(DAY, 6), Some(Change::Warn));
        assert_eq!(state(0, 90), None);
    }

    #[test]
    fn only_a_new_good_certificate_ends_a_warning() {
        let first = reading(DAY, 90 * DAY);
        let warned = |cert: &Certificate| change(cert, NOW, first.from);
        assert_eq!(warned(&reading(DAY, 90 * DAY)), None);
        assert_eq!(warned(&reading(6 * DAY, 90 * DAY)), Some(Change::Warn));
        // A new one can end earlier than the one that it replaces.
        assert_eq!(warned(&reading(DAY - 1, DAY)), Some(Change::Recovered));
        assert_eq!(warned(&reading(89 * DAY, 90 * DAY)), Some(Change::Recovered));
        assert_eq!(
            warned(&Certificate {
                trusted: false,
                ..reading(90 * DAY, 90 * DAY)
            }),
            None
        );
    }

    #[test]
    fn unreadable_or_impossible_dates_neither_open_nor_close_an_alert() {
        for (from, until) in [
            (None, Some(NOW + DAY)),
            (Some(NOW - DAY), None),
            (Some(NOW + DAY), Some(NOW + 2 * DAY)),
            (Some(NOW), Some(NOW)),
            (Some(i64::MIN), Some(NOW + DAY)),
            (Some(NOW), Some(i64::MAX)),
        ] {
            let cert = Certificate {
                from,
                until,
                trusted: true,
                ..Certificate::default()
            };
            for warned in [None, Some(NOW - 90 * DAY)] {
                assert_eq!(change(&cert, NOW, warned), None);
            }
        }
    }
}
