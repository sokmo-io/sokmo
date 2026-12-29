use laravel::cache::Lock;

use super::claims;

/// Eight workers share the queue with checks and alerts.
const WAITING_OF_TEAM: usize = 2;
const WAITING_OF_ALL: usize = 4;

/// Finishing or cleaning up a backup needs both places for as long as storage takes.
pub(super) struct Turn {
    team: Lock,
    all: Lock,
}

impl claims::Claim for Turn {
    async fn renew(&mut self) -> laravel::Result<bool> {
        match tokio::join!(self.team.refresh(), self.all.refresh()) {
            (Ok(false), _) | (_, Ok(false)) => Ok(false),
            (team, all) => Ok(team? && all?),
        }
    }
}

impl Turn {
    pub(super) async fn run<T>(mut self, work: impl Future<Output = laravel::Result<T>>) -> laravel::Result<Option<T>> {
        // A worker that was held up between the two places can have lost the first one.
        if !claims::Claim::renew(&mut self).await? {
            self.team.release().await?;
            self.all.release().await?;
            return Ok(None);
        }
        let result = claims::hold(&mut self, work).await;
        let (team, all) = tokio::join!(self.team.release(), self.all.release());
        team?;
        all?;
        result.transpose()
    }
}

pub(super) async fn turn_at_storage(team_id: u64) -> laravel::Result<Option<Turn>> {
    let name = format!("backups:storage:team:{team_id}");
    let Some(team) = place(&name, WAITING_OF_TEAM).await? else {
        return Ok(None);
    };
    let all = place("backups:storage", WAITING_OF_ALL).await;
    if let Ok(Some(all)) = all {
        return Ok(Some(Turn { team, all }));
    }
    team.release().await?;
    all?;
    Ok(None)
}

async fn place(name: &str, places: usize) -> laravel::Result<Option<Lock>> {
    for place in 0..places {
        let lock = claims::lock(&format!("{name}:{place}"))?;
        if lock.acquire().await? {
            return Ok(Some(lock));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use laravel::{Application, cache, time::ToSpan};
    use std::time::Duration;

    #[laravel::test(app = crate::testing::in_memory)]
    async fn places_left_without_workers_are_free_again_soon(app: Application) -> laravel::Result<()> {
        app.freeze_time();
        for team in [1, 1, 2, 2] {
            assert!(turn_at_storage(team).await?.is_some());
        }
        app.travel(80.seconds());
        assert!(turn_at_storage(1).await?.is_none());
        assert!(turn_at_storage(3).await?.is_none());

        app.travel(20.seconds());
        for team in [1, 1, 3, 3] {
            assert!(turn_at_storage(team).await?.is_some(), "team {team} is still waiting");
        }
        Ok(())
    }

    #[laravel::test(app = crate::testing::in_memory)]
    async fn slow_storage_keeps_both_places_until_the_work_ends(app: Application) -> laravel::Result<()> {
        tokio::time::pause();
        app.freeze_time();
        let turn = turn_at_storage(1).await?.unwrap();
        let work = async {
            for _ in 0..6 {
                tokio::time::sleep(Duration::from_secs(21)).await;
                app.travel(21.seconds());
            }
            for team in [1, 2, 2] {
                assert!(turn_at_storage(team).await?.is_some());
            }
            assert!(turn_at_storage(1).await?.is_none());
            assert!(turn_at_storage(3).await?.is_none());
            Ok(())
        };
        assert_eq!(turn.run(work).await?, Some(()));
        assert!(turn_at_storage(1).await?.is_some());
        Ok(())
    }

    #[laravel::test(app = crate::testing::in_memory)]
    async fn losing_either_place_stops_the_storage_work() -> laravel::Result<()> {
        tokio::time::pause();
        for name in ["backups:storage:team:1:0", "backups:storage:0"] {
            let turn = turn_at_storage(1).await?.unwrap();
            let work = async {
                cache::lock(name, 1.minute())?.force_release().await?;
                tokio::time::sleep(Duration::from_secs(30)).await;
                Ok(())
            };
            assert_eq!(turn.run(work).await?, None, "continued without {name}");
        }
        Ok(())
    }

    #[laravel::test(app = crate::testing::in_memory)]
    async fn work_does_not_begin_when_a_place_was_lost_before_it() -> laravel::Result<()> {
        for name in ["backups:storage:team:1:0", "backups:storage:0"] {
            let turn = turn_at_storage(1).await?.unwrap();
            cache::lock(name, 1.minute())?.force_release().await?;
            let mut began = false;
            let work = async {
                began = true;
                Ok(())
            };
            assert_eq!(turn.run(work).await?, None);
            assert!(!began, "began without {name}");
        }
        assert!(turn_at_storage(1).await?.is_some());
        Ok(())
    }
}
