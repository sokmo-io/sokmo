use laravel::console::{Console, command};
use laravel::db::raw;

use crate::actions::account_rescues::{self, Asked, MINUTES, still_works};
use crate::models::{TeamRole, User};
use crate::support::mail::mail_is_set_up;

/// Open an account again after a lost password or second factor. Only for root on the panel's server.
#[command("sokmo:rescue")]
pub async fn rescue(
    /// The email address of the account. Without it, the command lists the owners.
    email: Option<String>,
    /// Remove the passkeys and the authenticator app too.
    #[arg(long)]
    second_factor: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let Some(email) = email else {
        return owners(console).await;
    };
    let made = match account_rescues::make(&email, second_factor).await? {
        Asked::Made(made) => made,
        Asked::NoAccount => {
            console.error(format!(
                "No account has the email {}. Nothing changed. Run sokmo-rescue without an email to see the owners.",
                email.trim()
            ));
            return Ok(1);
        }
        Asked::Several(emails) => {
            console.error(format!(
                "More than one account has this email, only in other capital letters: {}. Sokmo cannot tell which one \
                 you mean, so nothing changed. Ask an owner to invite the person with another email.",
                emails.join(", ")
            ));
            return Ok(1);
        }
    };

    let removes = second_factor && made.user.has_two_factor();
    if second_factor && !removes {
        console.line("This account has no second factor, so only the password changes.");
    } else if !second_factor && made.user.has_two_factor() {
        console.line("The second factor stays. If it is lost too, run the command again with --second-factor.");
    }
    if mail_is_set_up() {
        console.line("When the link is used, the person and the owners of their teams get an email.");
    } else {
        console.line("This panel sends no email, so nobody gets a message when the link is used.");
    }
    if let Some(works) = still_works(made.tokens, made.apps) {
        console.line(format!("Still working afterwards: {works}. See the Agents page."));
    }
    console.line("");
    console.line(format!(
        "The link for {}. It works once, for {MINUTES} minutes, until {}:",
        made.user.email,
        made.expires_at.strftime("%H:%M UTC")
    ));
    console.line("");
    console.line(made.link());
    console.line("");
    console.line(if removes {
        "Open it and choose a new password. Saving it also removes the passkeys and the authenticator app, and signs \
         this account out everywhere. Until then nothing changes."
    } else {
        "Open it and choose a new password. Saving it also signs this account out everywhere. Until then nothing changes."
    });
    Ok(0)
}

async fn owners(console: &mut Console) -> laravel::Result<u8> {
    let owner = TeamRole::Owner.as_str();
    let emails = User::query()
        .filter(raw!("id IN (SELECT user_id FROM team_user WHERE role = {owner})"))
        .order_by(User::email)
        .pluck(User::email)
        .await?;
    if emails.is_empty() {
        console.error("This panel has no owner yet. Run sokmo:setup-token for the link that creates one.");
        return Ok(1);
    }
    console.line("The owners of this panel:");
    for email in emails {
        console.line(format!("  {email}"));
    }
    console.line("");
    console.line("Run the command again with an email. Add --second-factor when that is lost too.");
    Ok(0)
}
