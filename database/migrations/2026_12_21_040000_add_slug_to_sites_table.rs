use std::collections::{HashMap, HashSet};

use laravel::db::{self, Transaction};
use sokmo_engine::SiteTarget;

use crate::support::site_name;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("sites", |table| {
            table.string("slug").length(63).nullable();
        })
        .await?;

    let mut names = HashMap::new();
    for row in tx
        .query("SELECT id, team_id, name, domain FROM sites ORDER BY id")
        .select()
        .await?
    {
        let id: u64 = row.try_get("id")?;
        let team_id: u64 = row.try_get("team_id")?;
        let old: String = row.try_get("name")?;
        let domain: String = row.try_get("domain")?;
        let (name, slug) = backfill(&mut names, team_id, &old, &domain);
        db::query!(tx, "UPDATE sites SET name = {name}, slug = {slug} WHERE id = {id}")
            .update()
            .await?;
    }

    tx.query("ALTER TABLE sites ALTER COLUMN slug SET NOT NULL, ALTER COLUMN name TYPE varchar(40)")
        .statement()
        .await?;
    tx.schema()
        .alter("sites", |table| {
            table.unique(["team_id", "name"]);
            table.unique(["server_id", "slug"]);
        })
        .await
}

fn backfill(names: &mut HashMap<u64, HashSet<String>>, team_id: u64, old: &str, domain: &str) -> (String, String) {
    let taken = names.entry(team_id).or_default();
    let name = site_name::suggest(old, taken);
    taken.insert(name.clone());
    (name, SiteTarget::slug_for_domain(domain))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deduplicates_within_a_team_and_preserves_server_slugs() {
        let mut names = HashMap::new();
        assert_eq!(
            backfill(&mut names, 1, "My Shop", "shop.example.com"),
            ("my-shop".into(), "shop-example-com".into())
        );
        assert_eq!(
            backfill(&mut names, 1, "my_shop", "xn--abc.test"),
            ("my-shop-2".into(), "xn--abc-test".into())
        );
        assert_eq!(backfill(&mut names, 2, "My Shop", "other.test").0, "my-shop");
    }
}
