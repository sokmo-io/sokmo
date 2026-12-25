use laravel::auth::{Authenticatable, RememberToken};
use laravel::crypt::Encrypted;
use laravel::hash::PasswordHash;
use laravel::model::{BelongsTo, BelongsToMany, Faker, IntoCreate, create, factory, joined, model};
use laravel::prelude::OrAbort as _;
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::{Membership, Team, TeamRole};

#[model]
#[derive(Authenticatable)]
pub struct User {
    pub id: u64,
    pub name: String,
    pub email: String,
    pub email_verified_at: Option<Timestamp>,
    #[serde(skip)]
    pub password: PasswordHash,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
    pub current_team_id: u64,
    /// Goes up to end every session that started before, on all devices...
    #[default]
    #[serde(skip)]
    pub session_version: i32,
    /// Opaque WebAuthn user ID, set with the first passkey and cleared with the last.
    #[serde(skip)]
    pub passkey_handle: Option<Uuid>,
    /// The TOTP secret, base32. Set while two-factor sign-in is being set up or is on...
    #[serde(skip)]
    pub two_factor_secret: Option<Encrypted<String>>,
    /// SHA-256 hashes of the unused recovery codes...
    #[serde(skip)]
    pub two_factor_recovery_codes: Option<Encrypted<Vec<String>>>,
    /// When the owner proved the authenticator works; two-factor sign-in is on from then...
    pub two_factor_confirmed_at: Option<Timestamp>,
    /// The last TOTP time step accepted, so a code works only once...
    #[serde(skip)]
    pub two_factor_last_step: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub current_team: BelongsTo<Team>,
    #[belongs_to_many]
    pub teams: BelongsToMany<Team, Membership>,
}

impl User {
    pub fn has_two_factor(&self) -> bool {
        self.has_totp() || self.passkey_handle.is_some()
    }

    pub fn has_totp(&self) -> bool {
        self.two_factor_confirmed_at.is_some() && self.two_factor_secret.is_some()
    }

    // Serialize factor changes so concurrent removals cannot both see a spare factor. A request that began before
    // everything was signed out, perhaps because the account has another owner now, changes nothing more.
    pub async fn lock_for_security(&self) -> laravel::Result<Self> {
        Self::query()
            .filter(Self::id.eq(self.id))
            .lock_for_update()
            .first()
            .await?
            .filter(|now| now.session_version == self.session_version)
            .or_abort(409)
    }
}

#[factory(User)]
pub struct UserFactory;

impl UserFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<User> {
        create!(User {
            name: fake.name(),
            email: fake.unique().email(),
            email_verified_at: laravel::now(),
            password: "password",
            current_team: Team::factory(),
        })
    }

    pub fn unverified(self) -> Self {
        self.state(|user, _| user.email_verified_at(None::<Timestamp>))
    }

    /// Joins the user's current team with the given role...
    pub fn with_role(self, role: TeamRole) -> Self {
        self.after_creating(move |user| async move {
            user.teams()
                .attach((user.current_team_id, joined!(Membership { role })))
                .await?;

            Ok(())
        })
    }
}
