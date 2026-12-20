use laravel::db;
use laravel::hash::Password;
use laravel::model::{create, joined, model, update};
use laravel::prelude::*;
use laravel::time::Timestamp;
use sha2::{Digest, Sha256};

use super::{Membership, Team, TeamRole, User};

#[model]
pub struct OwnerSetup {
    pub id: u64,
    #[serde(skip)]
    pub token_hash: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl OwnerSetup {
    pub fn digest(token: &str) -> String {
        hex::encode(Sha256::digest(token))
    }

    pub async fn issue() -> laravel::Result<Option<String>> {
        db::transaction(async |_| {
            let Some(mut setup) = Self::query().lock_for_update().first().await? else {
                return Ok(None);
            };
            if User::query().exists().await? {
                return Ok(None);
            }
            let token = laravel::str::random(48);
            update!(setup {
                token_hash: Self::digest(&token)
            })
            .await?;
            Ok(Some(token))
        })
        .await
    }

    pub async fn verify(digest: &str) -> laravel::Result<Self> {
        let setup = Self::query()
            .filter(Self::token_hash.eq(digest))
            .first_or_fail()
            .await?;
        if setup.updated_at <= laravel::now().minus(24.hours()).timestamp() || User::query().exists().await? {
            return Err(laravel::abort(404));
        }
        Ok(setup)
    }

    pub async fn finish(
        digest: Option<&str>,
        name: &str,
        email: &str,
        password: &Password,
        team_name: &str,
    ) -> laravel::Result<()> {
        db::transaction(async |_| {
            let setup = Self::query().lock_for_update().first_or_fail().await?;
            if let Some(digest) = digest {
                Self::verify(digest).await?;
            } else if User::query().exists().await? {
                return Err(laravel::abort(404));
            }
            let team = create!(Team { name: team_name }).await?;
            let user = create!(User {
                name,
                email,
                password,
                email_verified_at: laravel::now(),
                current_team: &team,
            })
            .await?;
            user.teams()
                .attach((&team, joined!(Membership { role: TeamRole::Owner })))
                .await?;
            setup.delete().await?;
            Ok(())
        })
        .await
    }
}
