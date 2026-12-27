//! The environment of a site and its app key.

use super::Told;

pub(super) fn words(told: &Told) -> Option<String> {
    let target = told.target;
    let over_mcp = told.over_mcp;
    Some(match (told.action, told.result) {
        ("environment.reveal" | "get_env", "succeeded") => {
            let key = told.text("key").unwrap_or("a Config value");
            format!("revealed {key} on {target}{over_mcp}.")
        }
        ("environment.show", _) => {
            let key = told.text("key");
            format!("made {} readable on {target}.", key.unwrap_or("a setting"))
        }
        ("set_env", "succeeded") => format!("changed the environment of {target}{over_mcp}."),
        ("list_env", "succeeded") => format!("listed the environment keys on {target}{over_mcp}."),
        ("site.app_key", _) => format!("saved the app key of {target} in Sokmo."),
        ("site.app_key.keep", _) => format!("kept the app key that the server of {target} has."),
        ("env.update", "queued") => format!("queued an environment update for {target}."),
        ("env.update", "failed") => format!("couldn’t apply the environment for {target}."),
        ("env.update", _) if told.is("restarted", true) => {
            format!("restarted {target} and verified its health.")
        }
        ("env.update", _) => format!("saved the environment of {target} without restarting."),
        ("environment.update", _) => format!("changed the environment of {target}."),
        ("environment.push", "succeeded") => format!("wrote the new .env of {target} to its server."),
        ("environment.push", _) => format!("couldn't write the .env of {target} to its server."),
        _ => return None,
    })
}
