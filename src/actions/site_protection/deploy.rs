//! Page rules during a change of release.

use super::*;
use tokio::time::Instant;

pub const TURN_MINUTES: i64 = 1;

/// Before another release goes live: the server stops refusing the pages that this one can have itself. Its
/// next visit brings back what the live release allows, also when this one never got there: all that the site
/// should have, or after a setup that failed only what [`refuse_again`] says. A deploy and a
/// rollback go on when this does not work: the protection must not keep a site from its way out of an outage.
/// `false` only when the change could end after `latest`. Then there is no time for the switch either.
pub async fn let_through(
    connection: &Connection,
    server: &Server,
    site: &Site,
    coming: &Release,
    latest: Instant,
) -> bool {
    if !in_setup(connection, server, site) {
        return true;
    }
    let work = async {
        let turn = &turn(site)?;
        let work = turn.block(TURN_MINUTES.minutes()).get(async || {
            let mut now = Site::find_or_fail(site.id).await?;
            if now.protection_unsure && now.setup_status == SetupStatus::Failed {
                // Nobody knows what the server has, and what the site should have did not work.
                return Ok(true);
            }
            let mut rules = if now.protection_unsure {
                without_limits(&wanted(&now, server, &Known::load(now.id).await?))
            } else {
                now.protection_sent
                    .as_ref()
                    .map(|sent| *sent.0.clone())
                    .unwrap_or_default()
            };
            let has = pages_of(&now, coming.id).await?;
            let mut freed = now
                .protection_freed
                .as_ref()
                .map_or_else(Vec::new, |freed| freed.0.clone());
            rules.pages.retain(|kind| {
                let stays = *kind == Check::SecretFiles || has.as_ref().is_some_and(|has| !has.contains(kind));
                if !stays {
                    freed.push(*kind);
                }
                stays
            });
            if (rules.mode == Mode::On || now.protection_unsure) && !in_step(&now, &rules) {
                let command = protection::apply(now.id, &rules)?;
                if Instant::now() + command.ssh_time() > latest {
                    return Ok(false);
                }
                let freed = [Some(freed.clone()), Some(freed)];
                Box::pin(send_with(turn, connection, &mut now, &rules, freed, command)).await?;
            }
            Ok(true)
        });
        Box::pin(work).await
    };
    match Box::pin(work).await {
        Ok(ready) => ready,
        Err(error) => {
            tracing::warn!(site_id = site.id, %error, "could not let the pages of a coming release through");
            true
        }
    }
}

/// After [`let_through`], for a site whose setup failed: nothing new goes there, but the server refuses again
/// what the live release does not have itself. That is what it refused before when the coming one never got there.
pub async fn refuse_again(turn: &cache::Lock, connection: &Connection, site: &mut Site) -> laravel::Result<()> {
    let (Some(freed), Some(live), Some(sent)) =
        (&site.protection_freed, site.current_release_id, &site.protection_sent)
    else {
        return Ok(());
    };
    let Some(has) = pages_of(site, live).await? else {
        return Ok(());
    };
    let (stay, back): (Vec<Check>, Vec<Check>) = freed.0.iter().partition(|kind| has.contains(kind));
    let mut rules = *sent.0.clone();
    // When the answer got lost, the freed ones are still in what the server took last.
    let refused = |kind: &Check| back.contains(kind) || (rules.pages.contains(kind) && !freed.0.contains(kind));
    rules.pages = Check::PAGES.into_iter().filter(refused).collect();
    if in_step(site, &rules) {
        return Ok(());
    }
    // Remembered until the server has them back, so the next visit tries again.
    let freed = [Some(freed.0.clone()), Some(stay).filter(|stay| !stay.is_empty())];
    let command = protection::apply(site.id, &rules)?;
    Box::pin(send_with(turn, connection, site, &rules, freed, command)).await
}

/// The kinds of pages that a release has itself. `None` when nobody has read it.
async fn pages_of(site: &Site, release_id: u64) -> laravel::Result<Option<Vec<Check>>> {
    if let Some(code) = site
        .protection_code
        .as_ref()
        .filter(|code| code.release_id == release_id)
    {
        return Ok(code.pages.clone());
    }
    let reading = SiteAppReading::first_where(SiteAppReading::release_id.eq(release_id)).await?;
    Ok(reading.and_then(|reading| reading.facts.0.pages))
}
