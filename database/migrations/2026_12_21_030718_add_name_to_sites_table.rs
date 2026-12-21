use laravel::db::{self, Transaction};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("sites", |table| {
            table.string("name").length(60).nullable();
        })
        .await?;

    for row in tx.query("SELECT id, repository, domain FROM sites").select().await? {
        let id: u64 = row.try_get("id")?;
        let repository: String = row.try_get("repository")?;
        let domain: String = row.try_get("domain")?;
        let name = site_name(&repository, &domain);
        db::query!(tx, "UPDATE sites SET name = {name} WHERE id = {id}")
            .update()
            .await?;
    }

    tx.query("ALTER TABLE sites ALTER COLUMN name SET NOT NULL")
        .statement()
        .await?;
    Ok(())
}

fn site_name(repository: &str, domain: &str) -> String {
    let short = repository
        .rsplit_once('/')
        .map(|(_, repo)| repo.trim())
        .filter(|repo| !repo.is_empty() && !repo.contains(char::is_control))
        .unwrap_or_else(|| domain.split('.').next().unwrap_or(domain));
    let name: String = short.chars().take(60).collect();
    name.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::site_name;

    #[test]
    fn backfills_site_names_from_the_repository_or_first_domain_label() {
        assert_eq!(site_name("acme/Shop.web", "store.example.com"), "Shop.web");
        for repository in ["", "acme/", "acme/  ", "acme", "acme/bad\nname"] {
            assert_eq!(site_name(repository, "store.example.com"), "store");
        }
        assert_eq!(
            site_name(&format!("acme/{}", "界".repeat(61)), "store.test"),
            "界".repeat(60)
        );
        assert_eq!(site_name("", &format!("{}.test", "x".repeat(63))), "x".repeat(60));
    }
}
