//! How much the sites of a server refused: numbers for each hour, without addresses. One visit asks once
//! for all sites, brings the server what it should have, and notices what a person has to look at.

use std::collections::{BTreeMap, HashMap};

use laravel::db::{self, Json};
use laravel::model::{row, update};
use laravel::time::civil::Date;
use laravel::time::{Dates, Timestamp, ToSpan};
use sokmo_engine::protection::{self, Check, Hour, SEEN_DAYS, Sums};

use super::site_protection::{self, Known};
use super::{deployments, site_alerts};
use crate::models::{
    ProtectionAlert, ProtectionMode, ProtectionNeed, Runtime, Server, SetupStatus, Site, SiteProtectionDay,
};
use crate::notifications::{check_refuses_much, watch_over};
use crate::services::commands::capture_data;
use crate::services::remote::Connection;

/// For how long the panel keeps the numbers.
pub const DAYS_KEPT: i64 = 90;
/// Days that say what is usual.
const BEFORE_DAYS: u64 = 7;
const HOUR: u64 = 60 * 60;
const DAY: u64 = 24 * HOUR;
/// Fewer in an hour are never "far more", also when there were none before.
const LEAST: u64 = 50;
/// The same while nobody knows what is usual.
const LEAST_UNKNOWN: u64 = 100;
const TIMES: u64 = 10;

type Hours = BTreeMap<u64, Hour>;

/// Four questions to the database for a server, however many sites it has. A site that is not in step costs
/// some more.
pub async fn refresh(connection: &Connection, server: &Server) -> laravel::Result<()> {
    if !connection.agent() || !site_protection::supported(server) {
        return Ok(());
    }
    let mut sites = Site::for_work()
        .filter(Site::server_id.eq(server.id) & Site::protection_since.is_not_null())
        .filter(Site::removing_at.is_null())
        .filter(
            Site::setup_status.eq(SetupStatus::Ok)
                | (Site::setup_status.eq(SetupStatus::Failed) & Site::protection_freed.is_not_null()),
        )
        .order_by(Site::id)
        .get()
        .await?;
    if sites.is_empty() {
        return Ok(());
    }
    bring(connection, server, &mut sites).await?;
    sites.retain(|site| site.setup_status == SetupStatus::Ok);
    sites.retain(|site| site.protection_mode != ProtectionMode::Off);
    if sites.is_empty() {
        return Ok(());
    }
    let hours = count(connection, &sites).await?;
    let none = Hours::new();
    for site in &sites {
        let hours = hours.get(&site.id).unwrap_or(&none);
        if let Err(error) = Box::pin(notice(site, hours)).await {
            tracing::warn!(site_id = site.id, %error, "could not note what the protection found");
        }
    }
    site_alerts::tell().await;
    Ok(())
}

/// Sends what a server does not have yet: the code of an app was read, a domain moved behind a proxy, the
/// health path changed, or an older panel or agent was here in between. Not while a deploy works on the site:
/// the pages of its release were let through, see [`site_protection::let_through`]. After a setup that failed only
/// those come back. After a restore nothing goes there until a person saves.
async fn bring(connection: &Connection, server: &Server, sites: &mut [Site]) -> laravel::Result<()> {
    let mut known = Known::of(sites.iter().map(|site| site.id).collect()).await?;
    for site in sites.iter_mut().filter(|site| !site.protection_held) {
        let known = known.remove(&site.id).unwrap_or_default();
        let ok = site.setup_status == SetupStatus::Ok;
        if ok && site_protection::in_step(site, &site_protection::wanted(site, server, &known)) {
            continue;
        }
        let id = site.id;
        let turn = &site_protection::turn(site)?;
        // A setup that has the turn brings it too.
        let sent = turn.get(async || {
            // First this: a deploy that begins now waits for the turn, and one that ended has saved its release.
            if !deployments::only_building(site).await? {
                return Ok(());
            }
            // All of it again: a setup can have brought something since. One that still waits brings the newest.
            let Some(mut now) = Site::for_work().find(id).await? else {
                return Ok(());
            };
            let connection = &connection.of_site(None, &now);
            match now.setup_status {
                _ if now.setup_waiting_at.is_some() || now.protection_held => {}
                SetupStatus::Ok => {
                    let wanted = site_protection::wanted(&now, server, &Known::load(id).await?);
                    if !site_protection::in_step(&now, &wanted) {
                        Box::pin(site_protection::send(turn, connection, &mut now, &wanted)).await?;
                    }
                }
                SetupStatus::Failed => Box::pin(site_protection::refuse_again(turn, connection, &mut now)).await?,
                _ => {}
            }
            *site = now;
            Ok(())
        });
        if let Err(error) = Box::pin(sent).await {
            tracing::warn!(site_id = id, %error, "could not bring the protection of a site in step");
        }
    }
    Ok(())
}

/// Reads the numbers since the last visit, keeps them, and answers with those of the last days.
async fn count(connection: &Connection, sites: &[Site]) -> laravel::Result<HashMap<u64, Hours>> {
    let now = laravel::now().timestamp();
    let last = |site: &Site| site.protection_counted_at.or(site.protection_since).unwrap_or(now);
    let oldest = sites.iter().map(last).min().unwrap_or(now);
    // An hour is read again until it is over, also when the clock of the server is late.
    let since = seconds(oldest).saturating_sub(HOUR) / HOUR * HOUR;
    let since = since.max(seconds(now).saturating_sub(SEEN_DAYS * DAY) / HOUR * HOUR);
    let answer = capture_data(&*connection.runner, &protection::sums(since)).await?;
    if !answer.succeeded {
        return Err(laravel::Error::msg(format!(
            "The server did not finish ({}): {}",
            answer.exit,
            answer.last_line()
        )));
    }
    let sums: Sums = serde_json::from_str(&answer.lines.join("\n"))?;

    // Its settings there are missing or damaged. The next visit brings them again.
    let lost = sites.iter().filter(|site| {
        let active = site.protection_sent.as_ref().is_some_and(|sent| sent.is_active());
        active && !site.protection_held && !sums.sites.iter().any(|sums| sums.site == site.id)
    });
    let lost: Vec<u64> = lost.map(|site| site.id).collect();
    if !lost.is_empty() {
        tracing::warn!(sites = ?lost, "the server lost the protection settings of these sites");
        update!(Site::for_work().filter(Site::id.is_in(lost)) {
            protection_unsure: true
        })
        .await?;
    }

    // Almost never: only when a deploy brought such a file or took it away, or the server cannot keep ours.
    for says in [(false, false), (true, false), (false, true), (true, true)] {
        let changed = sites.iter().filter(|site| {
            says != (site.protection_own_prepend, site.protection_no_file)
                && sums
                    .sites
                    .iter()
                    .any(|sums| sums.site == site.id && says == (sums.own_prepend, sums.no_file))
        });
        let changed: Vec<u64> = changed.map(|site| site.id).collect();
        if !changed.is_empty() {
            update!(Site::for_work().filter(Site::id.is_in(changed)) {
                protection_own_prepend: says.0,
                protection_no_file: says.1
            })
            .await?;
        }
    }

    let ids: Vec<u64> = sites.iter().map(|site| site.id).collect();
    let first = day(since.min(seconds(now).saturating_sub((BEFORE_DAYS + 1) * DAY)))?;
    let mut days: BTreeMap<(u64, Date), Hours> = SiteProtectionDay::query()
        .filter(SiteProtectionDay::site_id.is_in(ids.clone()) & SiteProtectionDay::day.ge(first))
        .get()
        .await?
        .into_iter()
        .map(|row| ((row.site_id, row.day), row.hours.0))
        .collect();
    let mut changed: BTreeMap<(u64, Date), Hours> = BTreeMap::new();
    let latest = seconds(now) + DAY;
    // A server speaks only about its own sites.
    for site in sums.sites.into_iter().filter(|sums| ids.contains(&sums.site)) {
        for (at, hour) in site.hours {
            if at < since || at > latest || at % HOUR != 0 {
                continue;
            }
            let key = (site.site, day(at)?);
            let hours = days.entry(key).or_default();
            merge(hours.entry(at).or_default(), hour);
            changed.insert(key, hours.clone());
        }
    }
    let rows: Vec<_> = changed
        .into_iter()
        .map(|((site_id, day), hours)| {
            row!(SiteProtectionDay {
                site_id,
                day,
                hours: Json(hours)
            })
        })
        .collect();
    db::transaction(async |_| {
        if !rows.is_empty() {
            SiteProtectionDay::upsert(
                rows,
                (SiteProtectionDay::site_id, SiteProtectionDay::day),
                (SiteProtectionDay::hours,),
            )
            .await?;
        }
        update!(Site::for_work().filter(Site::id.is_in(ids)) {
            protection_counted_at: Some(now)
        })
        .await?;
        Ok(())
    })
    .await?;
    let mut hours: HashMap<u64, Hours> = HashMap::new();
    for ((site, _), day) in days {
        hours.entry(site).or_default().extend(day);
    }
    Ok(hours)
}

/// The server drops rows when its list is full, so a later answer for the same hour can be smaller.
fn merge(known: &mut Hour, new: Hour) {
    known.through = known.through.max(new.through);
    known.unknown |= new.unknown;
    for (check, count) in new.refused {
        let known = known.refused.entry(check).or_default();
        *known = (*known).max(count);
    }
    for (check, count) in new.visitors {
        let known = known.visitors.entry(check).or_default();
        *known = (*known).max(count);
    }
    if let Some(new) = new.files {
        let known = known.files.get_or_insert_default();
        known.reached = known.reached.max(new.reached);
        known.scripts = known.scripts.max(new.scripts);
        known.unchecked = known.unchecked.max(new.unchecked);
        known.at_least |= new.at_least;
    }
}

/// Saves what a person has to look at, and tells them once.
async fn notice(site: &Site, hours: &Hours) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    let known = site.protection_alert.as_ref().map(|alert| &*alert.0);
    let (alert, over) = match site.protection_mode {
        ProtectionMode::Off => return Ok(()),
        ProtectionMode::Watch => {
            let over = site.protection_watch_ends_at.is_some_and(|ends_at| ends_at <= now);
            (None, over && site.protection_needs.is_none())
        }
        ProtectionMode::On => (far_more(site, hours, known, now), false),
    };
    if alert.as_ref() == known && !over {
        return Ok(());
    }
    db::transaction(async |_| {
        let mut site = {
            let found = Site::for_work().lock_for_update().find(site.id).await?;
            // Somebody has changed it since the numbers were read.
            let same = |now: &Site| now.protection_since == site.protection_since && now.protection == site.protection;
            let Some(now) = found.filter(same) else {
                return Ok(());
            };
            now
        };
        let needs = if over {
            let since = seconds(site.protection_since.unwrap_or(site.created_at)) / HOUR * HOUR;
            let watched = || hours.range(since..).map(|(_, hour)| hour);
            let of = |check: Check| -> u64 { watched().filter_map(|hour| hour.refused.get(&check)).sum() };
            let files = of(Check::Uploads);
            let all: u64 = watched().flat_map(|hour| hour.refused.values()).sum();
            let unknown = watched().any(|hour| hour.unknown);
            site_alerts::owe(watch_over(&site, all - files, files, unknown)).await?;
            let asks = of(Check::SignIn) + of(Check::Site) > 0 && !site.protection.sign_in.answered;
            Some(if asks || files > 0 {
                ProtectionNeed::Look
            } else {
                ProtectionNeed::Ready
            })
        } else {
            match (&site.protection_alert, &alert) {
                (None, Some(alert)) => {
                    site_alerts::owe(check_refuses_much(&site, alert)).await?;
                    Some(ProtectionNeed::Alert)
                }
                (_, None) => None,
                // An answer that somebody gave stays.
                (Some(_), Some(_)) => site.protection_needs,
            }
        };
        update!(site {
            protection_needs: needs,
            protection_alert: alert.map(|alert| Json(Box::new(alert))),
        })
        .await?;
        Ok(())
    })
    .await
}

/// Whether a limit or the check of files refuses far more than usual. The one that is known goes on until a whole day was calm.
fn far_more(site: &Site, hours: &Hours, known: Option<&ProtectionAlert>, now: Timestamp) -> Option<ProtectionAlert> {
    let settings = &site.protection.0;
    let refuses = |check: Check| match check {
        Check::SignIn => settings.limits && settings.sign_in.on && !settings.sign_in.only_watches,
        Check::Site => settings.limits && settings.site.on,
        Check::Uploads => settings.uploads.on && settings.uploads.arrive && site.runtime == Runtime::Php,
        _ => false,
    };
    let from = seconds(site_protection::counted_from(site));
    // The hour in which the server took it has what was let through too, so the first whole one counts.
    let refused_from = |check: Check| {
        let since = site.protection_refuses.of(check);
        since.map_or(u64::MAX, |since| seconds(since).div_ceil(HOUR) * HOUR)
    };
    let checks = match known {
        Some(alert) => vec![alert.check],
        None => vec![Check::SignIn, Check::Site, Check::Uploads],
    };
    checks
        .into_iter()
        .filter(|check| refuses(*check))
        .find_map(|check| judge(hours, check, from, refused_from(check), seconds(now), known))
}

/// `from`: since when there are numbers. `refused_from`: since when they were refused, and not only counted.
fn judge(
    hours: &Hours,
    check: Check,
    from: u64,
    refused_from: u64,
    now: u64,
    known: Option<&ProtectionAlert>,
) -> Option<ProtectionAlert> {
    let count = |hour: &Hour| hour.refused.get(&check).copied().unwrap_or(0);
    let this_hour = now / HOUR * HOUR;
    let recent = this_hour.saturating_sub(HOUR);
    let start = known.map_or(recent, |alert| seconds(alert.since) / HOUR * HOUR);
    let days = (start.saturating_sub(from) / DAY).min(BEFORE_DAYS);
    let before = || {
        hours
            .range(start.saturating_sub(days * DAY)..start)
            .map(|(_, hour)| hour)
    };
    let busiest = before().map(count).max().unwrap_or(0);
    let much = if days == 0 {
        LEAST_UNKNOWN
    } else {
        LEAST.max(busiest * TIMES)
    };
    let mut high = hours
        .range(recent..=this_hour)
        .filter(|(at, hour)| **at >= refused_from && count(hour) >= much);
    let first = high.next().map(|(at, _)| *at);
    let last = high.next().map(|(at, _)| *at).or(first);
    let since = match known {
        Some(alert) => {
            let last = last.unwrap_or(seconds(alert.last));
            if last + DAY < now {
                return None;
            }
            start
        }
        None => first?,
    };
    let during = || hours.range(since..).map(|(_, hour)| hour);
    let visitors = during().filter_map(|hour| hour.visitors.get(&check)).max();
    Some(ProtectionAlert {
        check,
        since: moment(since)?,
        refused: during().map(count).sum(),
        addresses: visitors.copied().unwrap_or(0),
        before: before().map(count).sum(),
        before_days: days,
        last: last.and_then(moment).or(known.map(|alert| alert.last))?,
    })
}

fn seconds(at: Timestamp) -> u64 {
    u64::try_from(at.as_second()).unwrap_or(0)
}

fn moment(seconds: u64) -> Option<Timestamp> {
    Timestamp::from_second(i64::try_from(seconds).ok()?).ok()
}

/// The day in UTC.
fn day(at: u64) -> laravel::Result<Date> {
    let at = moment(at).ok_or_else(|| laravel::Error::msg("The clock of the server is wrong."))?;
    Ok(at.in_tz("UTC")?.date())
}

/// The first day whose numbers a page or the panel still needs.
pub fn first_day(days: i64) -> laravel::Result<Date> {
    Ok(laravel::now().minus(days.days()).timestamp().in_tz("UTC")?.date())
}

#[cfg(test)]
mod tests {
    use sokmo_engine::protection::Files;

    use super::*;

    const NOW: u64 = 1_800_000_000 / HOUR * HOUR + 600;

    fn hours(counts: &[(u64, u64)]) -> Hours {
        counts
            .iter()
            .map(|(ago, count)| {
                let hour = Hour {
                    through: None,
                    refused: BTreeMap::from([(Check::SignIn, *count)]),
                    visitors: BTreeMap::from([(Check::SignIn, 3)]),
                    ..Default::default()
                };
                (NOW / HOUR * HOUR - ago * HOUR, hour)
            })
            .collect()
    }

    fn after_days(days: u64, counts: &[(u64, u64)], known: Option<&ProtectionAlert>) -> Option<ProtectionAlert> {
        let from = NOW - days * DAY - 2 * HOUR;
        judge(&hours(counts), Check::SignIn, from, from, NOW, known)
    }

    #[test]
    fn far_more_is_ten_times_the_busiest_hour_and_never_a_few() {
        assert_eq!(after_days(7, &[(0, 49)], None), None);
        assert!(after_days(7, &[(0, 50)], None).is_some(), "nothing before");
        assert_eq!(after_days(7, &[(30, 9), (60, 9), (0, 89)], None), None);
        let alert = after_days(7, &[(30, 9), (60, 9), (0, 90)], None).unwrap();
        assert_eq!((alert.refused, alert.before, alert.before_days), (90, 18, 7));
        assert_eq!(alert.addresses, 3);
        // What was long ago says nothing about now.
        assert!(after_days(7, &[(24 * 9, 500), (0, 90)], None).is_some());
    }

    #[test]
    fn without_days_before_it_takes_more() {
        assert_eq!(after_days(0, &[(0, 99)], None), None);
        let alert = after_days(0, &[(0, 100)], None).unwrap();
        assert_eq!((alert.before, alert.before_days), (0, 0));
    }

    #[test]
    fn hours_that_were_only_counted_say_what_is_usual_and_are_no_alert() {
        let this_hour = NOW / HOUR * HOUR;
        let after = |refused_from: u64, counts: &[(u64, u64)]| {
            let from = NOW - 7 * DAY - 2 * HOUR;
            judge(&hours(counts), Check::SignIn, from, refused_from, NOW, None)
        };
        assert_eq!(after(this_hour + HOUR, &[(1, 900), (0, 900)]), None);
        assert_eq!(after(this_hour, &[(1, 900), (0, 9)]), None);
        assert_eq!(after(this_hour, &[(5, 90), (0, 899)]), None);
        assert!(after(this_hour, &[(5, 90), (0, 900)]).is_some());
    }

    #[test]
    fn it_grows_and_goes_after_a_calm_day() {
        let first = after_days(7, &[(1, 60), (0, 200)], None).unwrap();
        assert_eq!(first.refused, 260);
        assert_eq!(seconds(first.last), NOW / HOUR * HOUR);
        let quiet = after_days(7, &[(20, 60), (0, 3)], Some(&ago(&first, 20))).unwrap();
        assert_eq!(quiet.refused, 63);
        assert_eq!(after_days(7, &[(30, 60), (0, 3)], Some(&ago(&first, 30))), None);
    }

    fn ago(alert: &ProtectionAlert, hours: u64) -> ProtectionAlert {
        let at = moment(NOW / HOUR * HOUR - hours * HOUR).unwrap();
        ProtectionAlert {
            since: at,
            last: at,
            ..alert.clone()
        }
    }

    #[test]
    fn a_smaller_answer_later_takes_nothing_away() {
        let mut known = Hour {
            through: Some(9),
            refused: BTreeMap::from([(Check::Site, 40)]),
            ..Default::default()
        };
        merge(
            &mut known,
            Hour {
                through: None,
                refused: BTreeMap::from([(Check::Site, 12), (Check::SignIn, 2)]),
                ..Default::default()
            },
        );
        assert_eq!(known.through, Some(9));
        assert_eq!(known.refused, BTreeMap::from([(Check::SignIn, 2), (Check::Site, 40)]));

        let files = |reached, scripts, at_least| Files {
            reached,
            scripts,
            unchecked: 0,
            at_least,
        };
        for (new, all) in [
            (files(9, 1, false), files(9, 1, false)),
            (files(4, 2, true), files(9, 2, true)),
        ] {
            merge(
                &mut known,
                Hour {
                    files: Some(new),
                    ..Default::default()
                },
            );
            assert_eq!(known.files, Some(all));
        }
    }
}
