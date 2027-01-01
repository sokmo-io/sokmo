//! The team, how people sign in, and the apps they allow.

use super::Told;
use crate::models::TeamRole;

pub(super) fn words(told: &Told) -> Option<String> {
    let target = told.target;
    let as_role = told
        .role("role")
        .map_or_else(String::new, |role| format!(" as {}", role.with_article()));
    Some(match (told.action, told.result) {
        ("team.invite", _) => format!("invited someone{as_role}."),
        ("team.invite.cancel", _) => "cancelled an invitation.".to_owned(),
        ("team.join", _) => format!("joined the team{as_role}."),
        ("team.role", _) => format!(
            "changed the role of {target} from {} to {}.",
            told.role("from").map_or("another role", TeamRole::as_str),
            told.role("to").map_or("another role", TeamRole::as_str),
        ),
        ("team.remove", _) => format!("removed {target} from the team."),
        ("team.leave", _) => "left the team.".to_owned(),
        ("team.create", _) => format!("created the team {target}."),
        ("oauth.grant", _) => match (told.text("scope"), told.text("redirect_host")) {
            (Some(scope), Some(host)) => format!("allowed {target} with {scope} access via {host}."),
            _ => format!("allowed {target}."),
        },
        ("oauth.revoke", _) => format!("disconnected {target}."),
        ("oauth.refresh_reuse", _) => format!("blocked a reused refresh token for {target}."),
        ("token.create", _) => format!("created the access token {target}."),
        ("token.revoke", _) => format!("revoked the access token {target}."),
        ("profile.update", _) => "changed their name.".to_owned(),
        ("password.update", _) => "changed their password.".to_owned(),
        ("account.rescue_link", _) => {
            format!("made a link to open the account of {target} again, from the panel’s server.")
        }
        ("account.rescue", _) if told.is("second_factor", true) => {
            "set a new password with a link from the panel’s server. Their passkeys and authenticator app were removed."
                .to_owned()
        }
        ("account.rescue", _) => "set a new password with a link from the panel’s server.".to_owned(),
        ("passkey.add", _) => format!("added the passkey {target}."),
        ("passkey.remove", _) => format!("removed the passkey {target}."),
        ("login", _) if told.is("method", "passkey") => "signed in with a passkey.".to_owned(),
        ("device.remember", _) => format!("chose to stay signed in on {target}."),
        ("device.forget", _) => format!("signed out {target}."),
        ("device.reuse", _) => format!("signed out {target}, because an old copy of its sign-in was used."),
        ("sessions.revoke", _) => "signed out everywhere.".to_owned(),
        ("two_factor.enable", _) => "turned on two-factor sign-in.".to_owned(),
        ("two_factor.recovery_codes", _) => "replaced their recovery codes.".to_owned(),
        ("two_factor.disable", _) => "turned off two-factor sign-in.".to_owned(),
        ("github.register", "succeeded") => format!("registered the GitHub App {target}."),
        ("github.register", _) => "couldn't register the GitHub App.".to_owned(),
        ("github.webhook", "succeeded") => format!("moved pushes from {target} to this panel."),
        ("github.webhook", _) => format!("tried to move pushes from {target} to this panel."),
        ("github.install", _) => format!("installed the GitHub App {target}."),
        _ => return None,
    })
}
