use sokmo_engine::redis::MOST_LIMIT;

use crate::actions::site_redis::{Fullness, Room};
use crate::models::{Server, Site};
use crate::notifications::{EventType, Fact, Message, Notice, Severity, panel_url};

/// `room` is what the server has for this Redis now. With `only_cache` the app keeps neither jobs
/// nor sign-ins there.
pub(crate) fn redis_nearly_full(site: &Site, server: &Server, full: Fullness, room: &Room, only_cache: bool) -> Notice {
    let Fullness {
        used_mb,
        limit_mb,
        percent,
    } = full;
    let more = match room.choices().last().copied() {
        Some(most) if room.most.is_some() && u64::from(most) > limit_mb => {
            format!("You can raise the limit on the site's Redis tab, up to {most} MB.")
        }
        _ if limit_mb >= u64::from(MOST_LIMIT) => {
            "This is the highest limit that Redis can have, so let your app keep less in it.".to_owned()
        }
        // Without a reading of the memory, nobody knows how high.
        _ if room.most.is_none() => {
            "You can raise the limit on the site's Redis tab if the server has room.".to_owned()
        }
        _ => format!(
            "{} has no room for a higher limit now. Give the server more memory, or lower the limit of another Redis \
             there. Then raise this one on the site's Redis tab.",
            server.name
        ),
    };
    // What happens at the limit is `maxmemory-policy` in `site-redis.conf`.
    let then = if only_cache {
        "Your app keeps its cache there, and it is usual for a cache to fill up: Redis then drops saved answers that \
         have an end time. Items without an end time stay. If nothing can go, Redis refuses new data, and your app \
         gets errors."
    } else {
        "When it is full, Redis first drops items with an end time, like saved answers, locks, and sign-ins if you \
         keep them there. Jobs and items without an end time stay. If nothing can go, Redis refuses new jobs and new \
         data, and your app gets errors."
    };
    let text = format!(
        "It uses {used_mb} MB of its {limit_mb} MB limit. {then} {more} Sokmo tells you when there is room again."
    );
    about(
        site,
        format!("Redis of {} is {percent}% full", site.name),
        text,
        full,
        Severity::Warning,
    )
}

pub(crate) fn redis_has_room(site: &Site, full: Fullness) -> Notice {
    let Fullness {
        used_mb,
        limit_mb,
        percent,
    } = full;
    about(
        site,
        format!("Redis of {} has room again", site.name),
        format!("It uses {used_mb} MB of its {limit_mb} MB limit, which is {percent}%. There is nothing to do."),
        full,
        Severity::Success,
    )
}

fn about(site: &Site, title: String, text: String, full: Fullness, severity: Severity) -> Notice {
    Notice {
        team_id: site.team_id,
        event: EventType::RedisFull,
        also: None,
        message: Message {
            title,
            text,
            severity,
            url: Some(panel_url(&format!("/sites/{}/redis", site.public_id))),
            facts: vec![
                Fact::new("Site", &site.domain),
                Fact::data("Now", format!("{}%", full.percent)),
                Fact::data("Limit", format!("{} MB", full.limit_mb)),
            ],
            picture: None,
        },
    }
}
