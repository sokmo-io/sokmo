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

    /// The setup a link stands for, or `None` when it no longer works for any reason. Both questions are asked for
    /// every link, so the time of the answer does not tell a stranger whether there was one or whether there is an owner.
    pub async fn open(digest: &str) -> laravel::Result<Option<Self>> {
        let setup = Self::query().filter(Self::token_hash.eq(digest)).first().await?;
        let has_owner = User::query().exists().await?;
        let oldest = laravel::now().minus(24.hours()).timestamp();
        Ok(setup.filter(|setup| !has_owner && setup.updated_at > oldest))
    }

    /// Makes the first team and its owner, and uses the link up. All of it is saved together, and only the caller
    /// that made the account gets the user. `None` when the link no longer works, or when there is an owner already.
    pub async fn finish(
        digest: Option<&str>,
        name: &str,
        email: &str,
        password: &Password,
        team_name: &str,
    ) -> laravel::Result<Option<User>> {
        db::transaction(async |_| {
            let Some(setup) = Self::query().lock_for_update().first().await? else {
                return Ok(None);
            };
            let open = match digest {
                Some(digest) => Self::open(digest).await?.is_some(),
                None => !User::query().exists().await?,
            };
            if !open {
                return Ok(None);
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
            Ok(Some(user))
        })
        .await
    }
}
