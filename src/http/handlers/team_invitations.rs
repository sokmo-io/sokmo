use laravel::inertia;
use laravel::prelude::*;

use crate::actions::team_invitations::{self, Emailed, Issued};
use crate::http::handlers::teams;
use crate::models::{Team, TeamInvitation, TeamRole, User};

#[laravel::input]
#[validate(authenticated)]
pub struct NewInvitation {
    #[transform(lowercase)]
    #[validate(required, email, max_length(255))]
    pub email: String,
    #[validate(one_of([TeamRole::Owner, TeamRole::Admin, TeamRole::Deployer, TeamRole::Viewer]))]
    pub role: TeamRole,
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<NewInvitation>,
) -> laravel::Result<Redirect> {
    let issued = Box::pin(team_invitations::invite(
        &user,
        user.current_team_id,
        input.email.trim(),
        input.role,
    ))
    .await?;
    hand_over(&user, &issued).await
}

pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    team_invitation: TeamInvitation,
) -> laravel::Result<Redirect> {
    Box::pin(team_invitations::cancel(&user, &team_invitation)).await?;
    inertia::flash("success", "Invitation cancelled. Its link no longer works.")?;
    Ok(redirect!(teams::show))
}

pub mod links {
    use super::*;

    /// Makes a new link for a pending invitation, which ends the old one.
    pub async fn store(
        Authenticated(user): Authenticated<User>,
        team_invitation: TeamInvitation,
    ) -> laravel::Result<Redirect> {
        let issued = Box::pin(team_invitations::new_link(&user, &team_invitation)).await?;
        hand_over(&user, &issued).await
    }
}

/// Emails the link when the panel can, and shows it once on the next page either way.
async fn hand_over(user: &User, issued: &Issued) -> laravel::Result<Redirect> {
    let team = Team::find_or_fail(issued.invitation.team_id).await?;
    let emailed = Box::pin(team_invitations::send(issued, &team, user)).await;
    inertia::flash(
        "invitation",
        serde_json::json!({
            "email": issued.invitation.email,
            "link": issued.link(),
            "emailed": match emailed {
                Emailed::Sent => "sent",
                Emailed::Failed => "failed",
                Emailed::NotSetUp => "not_set_up",
            },
        }),
    )?;
    Ok(redirect!(teams::show))
}
