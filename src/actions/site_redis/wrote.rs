//! What Sokmo set for the Redis of a site, and what stood there before. It comes from the changes that worked.

use super::super::environments;
use super::settings::Setting;
use crate::models::{RedisChangeKind, RedisChangeState, Site, SiteRedisChange, Wrote};

/// How the page tells about these lines later. No secret is in it.
pub(super) fn told(settings: &[Setting]) -> Vec<Wrote> {
    settings
        .iter()
        .map(|setting| Wrote {
            key: setting.key.to_owned(),
            was: setting.now.clone(),
            hidden: setting.hidden,
            value: setting.new.clone().filter(|_| !setting.new_hidden),
            value_hidden: setting.new_hidden,
            why: setting.why,
        })
        .collect()
}

/// Several changes as one: what stood there before the first of them, and what the last one wrote.
fn together(changes: impl IntoIterator<Item = Vec<Wrote>>) -> Vec<Wrote> {
    let mut lines: Vec<Wrote> = Vec::new();
    for line in changes.into_iter().flatten() {
        match lines.iter_mut().find(|known| known.key == line.key) {
            Some(known) => {
                known.value = line.value;
                known.value_hidden = line.value_hidden;
                known.why = known.why.or(line.why);
            }
            None => lines.push(line),
        }
    }
    lines.retain(|line| line.hidden || line.value_hidden || line.was != line.value);
    lines
}

/// What Sokmo set for the Redis that the site has now. A line that somebody changed since is not among them.
pub async fn wrote(site: &Site) -> laravel::Result<Vec<Wrote>> {
    let changes = SiteRedisChange::query()
        .filter(SiteRedisChange::site_id.eq(site.id) & SiteRedisChange::state.eq(RedisChangeState::Done))
        .filter(SiteRedisChange::kind.is_in([RedisChangeKind::Add, RedisChangeKind::Move, RedisChangeKind::Remove]))
        .order_by(SiteRedisChange::id.desc())
        .limit(50)
        .get()
        .await?;
    let mut mine = Vec::new();
    for change in changes {
        if change.kind == RedisChangeKind::Remove {
            break;
        }
        let first = change.kind == RedisChangeKind::Add;
        mine.push(change.wrote.0);
        if first {
            break;
        }
    }
    let environment = environments::contents(site);
    let mut lines = together(mine.into_iter().rev());
    lines.retain(|line| {
        let now = environments::value_in(environment, &line.key, site.runtime);
        line.value_hidden && now.is_some() || now.flatten() == line.value
    });
    for line in &mut lines {
        hide(line, environment, &site.environment_config_keys);
    }
    Ok(lines)
}

/// Somebody can have marked a key as Secret since the change.
fn hide(line: &mut Wrote, environment: &str, config: &[String]) {
    if environments::raw_values(environment, &line.key).next().is_some() && !config.contains(&line.key) {
        line.hidden |= line.was.take().is_some();
        line.value_hidden |= line.value.take().is_some();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(key: &str, was: Option<&str>, value: Option<&str>) -> Wrote {
        Wrote {
            key: key.to_owned(),
            was: was.map(str::to_owned),
            hidden: false,
            value: value.map(str::to_owned),
            value_hidden: false,
            why: None,
        }
    }

    #[test]
    fn a_key_that_became_secret_shows_nothing_any_more() {
        let environment = "REDIS_HOST=/run/shop-redis/redis.sock\n";
        let was = line("REDIS_HOST", Some("127.0.0.1"), Some("/run/shop-redis/redis.sock"));
        let mut open = was.clone();
        hide(&mut open, environment, &["REDIS_HOST".to_owned()]);
        assert_eq!(open, was);
        hide(&mut open, environment, &[]);
        assert_eq!(
            (open.was, open.hidden, open.value, open.value_hidden),
            (None, true, None, true)
        );
    }

    #[test]
    fn a_line_tells_what_stood_there_first_and_what_is_there_now() {
        let added = vec![
            line("REDIS_HOST", Some("127.0.0.1"), Some("/run/shop-redis/redis.sock")),
            line("CACHE_STORE", Some("file"), Some("redis")),
        ];
        let moved = vec![line("QUEUE_CONNECTION", Some("database"), Some("redis"))];
        let back = vec![line("QUEUE_CONNECTION", Some("redis"), Some("database"))];
        let lines = together([added.clone(), moved.clone(), back]);
        assert_eq!(lines, added, "the queue is where it was");
        assert_eq!(together([added, moved]).len(), 3);
    }

    #[test]
    fn a_secret_is_named_and_not_shown() {
        let told = told(&[Setting {
            key: "REDIS_PASSWORD",
            now: None,
            hidden: true,
            new: None,
            new_hidden: false,
            why: None,
        }]);
        assert_eq!(
            together([told.clone()]),
            told,
            "the line that was taken out stays in the list"
        );
    }
}
