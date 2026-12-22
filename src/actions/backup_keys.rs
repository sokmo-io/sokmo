//! The team's age key, made in the panel. Its private half is all that opens the team's backups.

use age::secrecy::ExposeSecret;
use laravel::db;
use laravel::model::{create, update};

use crate::models::{AuditLog, BackupKey, Team, User};

/// The key as a file that the `age` command reads. Makes the key the first time, and notes that
/// the owner has a copy: before that there are no backups.
pub async fn download(user: &User, team: &Team) -> laravel::Result<String> {
    db::transaction(async |_| {
        // Two clicks must not make two keys.
        Team::query()
            .filter(Team::id.eq(team.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        let mut key = match BackupKey::first_where(BackupKey::team_id.eq(team.id)).await? {
            Some(key) => key,
            None => {
                let (public_key, private_key) = generate();
                create!(BackupKey {
                    team_id: team.id,
                    public_key,
                    private_key,
                })
                .await?
            }
        };
        update!(key {
            downloaded_at: Some(laravel::now().timestamp())
        })
        .await?;
        AuditLog::for_team(user, team.id, "backup_key.download", &team.name, "succeeded", None).await?;
        Ok(format!(
            "# Sokmo backup key. It opens every backup of this team. Keep it safe and private.\n\
             # created: {}\n# public key: {}\n{}\n",
            key.created_at, key.public_key, &**key.private_key
        ))
    })
    .await
}

// The newer post-quantum keys need age 1.3, and a backup must open with the age that Ubuntu has.
#[expect(deprecated)]
fn generate() -> (String, String) {
    let key = age::x25519::Identity::generate();
    (key.to_public().to_string(), key.to_string().expose_secret().to_owned())
}
