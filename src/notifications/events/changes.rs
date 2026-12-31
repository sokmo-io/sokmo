use laravel::time::Timestamp;
use sokmo_engine::database::DatabaseKind;

use super::{clock, some_of};
use crate::actions::server_changes;
use crate::models::{LostService, Server, ServerChange, Site};
use crate::notifications::{EventType, Fact, Message, Notice, Severity, panel_url};

/// The one alert for all sites that began to fail next to a change of their server, each with the time
/// of its first failed check.
pub(crate) fn sites_stopped(server: &Server, change: &ServerChange, down: &[(&Site, Timestamp)]) -> Notice {
    let since = down.iter().map(|(_, since)| *since).min().unwrap_or(change.happened_at);
    let domains: Vec<String> = down.iter().map(|(site, _)| site.domain.clone()).collect();
    let who = match down {
        [(site, _)] => site.name.clone(),
        many => format!("{} sites", many.len()),
    };
    let text = if change.restarted && since < change.happened_at {
        // The first failed check can come before the restart is known.
        let first = if down.len() > 1 { "The first of " } else { "" };
        format!(
            "{first}{who} stopped answering at {}, and {} restarted at {}.",
            clock(since),
            server.name,
            clock(change.happened_at)
        )
    } else if change.restarted {
        format!(
            "{who} stopped answering after {} restarted at {}.",
            server.name,
            clock(change.happened_at)
        )
    } else {
        format!(
            "{who} stopped answering at {}, right after {}.",
            clock(since),
            change
                .said_programs()
                .unwrap_or_else(|| "packages were updated".to_owned())
        )
    };
    let mut facts = vec![
        Fact::new("Server", &server.name),
        Fact::new(if down.len() == 1 { "Site" } else { "Sites" }, some_of(&domains)),
    ];
    facts.extend(about_change(change));

    Notice {
        team_id: server.team_id,
        event: EventType::SiteDown,
        also: None,
        message: Message {
            title: match down {
                [(site, _)] => format!("{} is down", site.name),
                many => format!("{} sites on {} are down", many.len(), server.name),
            },
            text: format!(
                "{text} Sokmo checks every minute and tells you when {} back.",
                if down.len() == 1 { "the site is" } else { "each site is" }
            ),
            severity: Severity::Danger,
            url: Some(panel_url(&match down {
                [(site, _)] => format!("/sites/{}", site.public_id),
                _ => format!("/servers/{}/updates", server.public_id),
            })),
            facts,
            picture: None,
        },
    }
}

/// The message when services did not come back while every site answers.
pub(crate) fn services_stopped(server: &Server, change: &ServerChange) -> Notice {
    let names: Vec<String> = change.services.0.iter().map(LostService::name).collect();
    let who = match names.as_slice() {
        [one] => server_changes::capital(one),
        many => format!("{} services", many.len()),
    };
    let after = match change.said_programs() {
        Some(programs) if !change.restarted => format!("{programs} at {}", clock(change.happened_at)),
        _ => format!("{} restarted at {}", server.name, clock(change.happened_at)),
    };
    let mut text = format!("{who} did not start again after {after}.");
    mention_unchecked(&mut text, change);
    let mut facts = vec![Fact::new("Server", &server.name)];
    facts.extend(about_change(change));

    Notice {
        team_id: server.team_id,
        event: EventType::ServiceStopped,
        also: Some(EventType::SiteDown),
        message: Message {
            title: format!("{who} did not start again on {}", server.name),
            text,
            severity: Severity::Danger,
            url: Some(panel_url(&format!("/servers/{}/updates", server.public_id))),
            facts,
            picture: None,
        },
    }
}

fn mention_unchecked(text: &mut String, change: &ServerChange) {
    if let Some(missed) = change.unchecked_sites() {
        text.push_str(&format!(" {missed}. Review the Sites tab on the server page."));
    }
}

pub(super) fn about_change(change: &ServerChange) -> Vec<Fact> {
    let updated: Vec<String> = change
        .programs
        .0
        .iter()
        .map(|program| {
            let (from, to) = program.versions();
            format!("{} {from} → {to}", program.name())
        })
        .collect();
    // A message shows only the first ones, and nobody else tells about a database that it names.
    let database = |service: &&LostService| DatabaseKind::ALL.into_iter().any(|kind| service.is(kind));
    let (databases, others): (Vec<_>, Vec<_>) = change.services.0.iter().partition(database);
    let services: Vec<String> = databases.into_iter().chain(others).map(LostService::name).collect();
    [("Updated", updated), ("Did not start again", services)]
        .into_iter()
        .filter(|(_, names)| !names.is_empty())
        .map(|(label, names)| Fact::new(label, some_of(&names)))
        .collect()
}

/// What comes before a database is started again on a disk with so little room.
pub(super) fn almost_full_disk(used_percent: i16) -> String {
    format!(
        " The disk of the server is {used_percent}% full, and a full disk can stop a database. Free some space first."
    )
}
