//! The team's age key, made in the panel. Its private half is all that opens the team's backups.

use age::secrecy::ExposeSecret;
use laravel::db;
use laravel::model::{create, update};
use laravel::validation::invalid;

use crate::models::{AuditLog, BackupKey, Team, User};

/// The key as a file that the `age` command reads, and its public half. Makes the key the first time.
pub async fn download(user: &User, team: &Team) -> laravel::Result<(String, String)> {
    db::transaction(async |_| {
        let key = of(team).await?;
        AuditLog::for_team(user, team.id, "backup_key.download", &team.name, "succeeded", None).await?;
        let file = format!(
            "# Sokmo backup key. It opens every backup of this team. Keep it safe and private.\n\
             # created: {}\n# public key: {}\n{}\n",
            key.created_at, key.public_key, &**key.private_key
        );
        Ok((file, key.public_key))
    })
    .await
}

/// Notes that the browser of the owner has the whole file of this key: before that there are no backups. An
/// answer that got lost on its way never comes here.
pub async fn saved(team: &Team, public_key: &str) -> laravel::Result<()> {
    db::transaction(async |_| {
        let key = of(team).await?;
        if key.public_key != public_key {
            invalid!(receipt => "This is not the key of this team. Download it again.");
        }
        note_saved(key).await
    })
    .await
}

pub(super) async fn note_saved(mut key: BackupKey) -> laravel::Result<()> {
    update!(key {
        downloaded_at: Some(laravel::now().timestamp())
    })
    .await?;
    Ok(())
}

/// The team's key, made the first time. Call it in a transaction: it locks the team.
pub(super) async fn of(team: &Team) -> laravel::Result<BackupKey> {
    // Two clicks must not make two keys.
    Team::query()
        .filter(Team::id.eq(team.id))
        .lock_for_update()
        .first_or_fail()
        .await?;
    if let Some(key) = BackupKey::first_where(BackupKey::team_id.eq(team.id)).await? {
        return Ok(key);
    }
    let (public_key, private_key) = generate();
    create!(BackupKey {
        team_id: team.id,
        public_key,
        private_key,
    })
    .await
}

// The newer post-quantum keys need age 1.3, and a backup must open with the age that Ubuntu has.
#[expect(deprecated)]
pub(super) fn generate() -> (String, String) {
    let key = age::x25519::Identity::generate();
    (key.to_public().to_string(), key.to_string().expose_secret().to_owned())
}
