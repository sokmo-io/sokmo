use laravel::auth::{Authenticatable, RememberToken};
use laravel::crypt::Encrypted;
use laravel::db::Builder;
use laravel::hash::PasswordHash;
use laravel::model::{BelongsTo, BelongsToMany, Faker, IntoCreate, create, factory, joined, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::{Deployment, Membership, Server, Site, Team, TeamRole};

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
    pub current_project_id: Option<u64>,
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
    pub fn visible_servers(&self) -> Builder<Server> {
        let servers = Server::query().filter(Server::team_id.eq(self.current_team_id));
        match self.current_project_id {
            Some(id) => servers.filter(Server::project_id.eq(id)),
            None => servers,
        }
    }

    pub fn visible_sites(&self) -> Builder<Site> {
        let sites = Site::query().filter(Site::team_id.eq(self.current_team_id));
        if self.current_project_id.is_some() {
            sites.filter(Site::server_id.is_in(self.visible_servers().select_column(Server::id)))
        } else {
            sites
        }
    }

    pub fn visible_deployments(&self) -> Builder<Deployment> {
        let deployments = Deployment::query().filter(Deployment::team_id.eq(self.current_team_id));
        if self.current_project_id.is_some() {
            deployments.filter(Deployment::site_id.is_in(self.visible_sites().select_column(Site::id)))
        } else {
            deployments
        }
    }

    pub fn has_two_factor(&self) -> bool {
        self.has_totp() || self.passkey_handle.is_some()
    }

    pub fn has_totp(&self) -> bool {
        self.two_factor_confirmed_at.is_some() && self.two_factor_secret.is_some()
    }

    // Serialize factor changes so concurrent removals cannot both see a spare factor.
    pub async fn lock_for_security(&self) -> laravel::Result<Self> {
        Self::query()
            .filter(Self::id.eq(self.id))
            .lock_for_update()
            .first_or_fail()
            .await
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
