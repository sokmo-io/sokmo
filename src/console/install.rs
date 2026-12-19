use laravel::console::{Console, command};
use laravel::db;
use laravel::hash::Password;
use laravel::model::{create, joined};
use laravel::validation::Validate;

use crate::models::{Membership, Team, TeamRole, User};

#[derive(Validate)]
struct Owner {
    #[validate(required, max_length(255))]
    name: String,
    #[validate(required, email, max_length(255))]
    email: String,
    #[validate(required, min_length(12))]
    password: Password,
}

/// Create the first team and its owner. Runs once, on a fresh panel.
#[command("sokmo:install")]
pub async fn install(
    /// The owner's name.
    #[arg(long)]
    name: Option<String>,
    /// The owner's email address.
    #[arg(long)]
    email: Option<String>,
    /// The team's name.
    #[arg(long)]
    team: Option<String>,
    console: &mut Console,
) -> laravel::Result<u8> {
    if User::query().exists().await? {
        console.error("Sokmo already has an owner. Sign in at /login.");

        return Ok(1);
    }

    let name = match name {
        Some(name) => name,
        None => console.ask("Your name").required(true).await?,
    };
    let email = match email {
        Some(email) => email,
        None => console.ask("Your email address").required(true).await?,
    }
    .to_lowercase();
    let team_name = match team {
        Some(team) => team,
        None => console.ask("Your team's name").default("Personal").await?,
    };
    let password = console
        .password("Choose a password (12 characters or more)")
        .required(true)
        .await?;

    let owner = Owner {
        name,
        email,
        password: Password::from(password),
    };
    owner.validate().await?;

    db::transaction(async |_| {
        let team = create!(Team { name: &team_name }).await?;
        let user = create!(User {
            name: &owner.name,
            email: &owner.email,
            password: &owner.password,
            email_verified_at: laravel::now(),
            current_team: &team,
        })
        .await?;

        user.teams()
            .attach((&team, joined!(Membership { role: TeamRole::Owner })))
            .await?;

        Ok(())
    })
    .await?;

    console.success(format!(
        "Welcome, {}. Oyen is guarding {team_name} now. Sign in at /login.",
        owner.name
    ));

    Ok(0)
}
