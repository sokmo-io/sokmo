use laravel::console::{Console, command};
use laravel::hash::Password;
use laravel::validation::Validate;

use crate::models::{OwnerSetup, User};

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
        password: Password::from(password.clone()),
    };
    owner.validate().await?;
    let again = console.password("Type the password again").required(true).await?;
    if again != password {
        console.error("The two passwords are not the same. Run the command again.");

        return Ok(1);
    }

    if OwnerSetup::finish(None, &owner.name, &owner.email, &owner.password, &team_name)
        .await?
        .is_none()
    {
        console.error("Sokmo already has an owner. Sign in at /login.");

        return Ok(1);
    }

    console.success(format!(
        "Welcome, {}. {team_name} is ready. Sign in at /login.",
        owner.name
    ));

    Ok(0)
}

/// Issue a fresh setup token only while the first owner is missing.
#[command("sokmo:setup-token")]
pub async fn setup_token(console: &mut Console) -> laravel::Result<()> {
    if let Some(token) = OwnerSetup::issue().await? {
        console.line(token);
    }
    Ok(())
}
