//! Servers: how they are connected, set up, updated and removed.

use super::Told;

pub(super) fn words(told: &Told) -> Option<String> {
    let target = told.target;
    Some(match (told.action, told.result) {
        ("server.connect.expire", _) => format!("removed the unused draft {target}."),
        ("server.connect.create", _) => format!("created an install command for {target}."),
        ("server.connect.use", "pending") => format!("reported a different source address for {target}."),
        ("server.found.agree", _) => format!("agreed to the setup of {target}, with what runs there."),
        ("server.reconnect", _) => format!("agreed to connect {target} again, which was in Sokmo before."),
        ("server.connect.confirm", _) => format!("confirmed the address of {target}."),
        ("ssh_key.delete", "failed") => format!("couldn’t remove an SSH key from {target}."),
        ("ssh_key.delete", _) if told.has("key") => {
            format!("asked to take an SSH key off {target}.")
        }
        ("server.connect.use", "failed") => format!("reported failed setup checks for {target}."),
        ("server.connect.use", _) => format!("connected {target}."),
        ("create_connect_command", "succeeded") => "created a server install command over MCP.".to_owned(),
        ("create_connect_command", _) => "couldn’t create a server install command over MCP.".to_owned(),
        ("server.droplet.create", "queued") => format!("asked for a new droplet for {target}."),
        ("server.droplet.create", "succeeded") => format!("created the droplet for {target}."),
        ("server.droplet.create", _) => format!("couldn’t create the droplet for {target}."),
        ("server.pair.create", _) => format!("put an app server and {target} together."),
        ("server.pair.connect", "succeeded") => format!("connected an app server to {target}."),
        ("server.pair.connect", _) => format!("couldn’t connect an app server to {target}."),
        ("digitalocean.connect", _) => "connected a DigitalOcean account.".to_owned(),
        ("digitalocean.replace", _) => "replaced the DigitalOcean token.".to_owned(),
        ("digitalocean.remove", _) => "removed the DigitalOcean account.".to_owned(),
        ("server.update", "succeeded") if told.is("new_sites", false) => format!("turned off new sites on {target}."),
        ("server.update", "succeeded") if told.is("new_sites", true) => format!("allowed new sites on {target} again."),
        ("server.create", _) => format!("added the server {target}."),
        ("server.packages" | "server.restarted", _) => {
            let said = |key: &str| told.text(key).map(|text| format!(" {text}.")).unwrap_or_default();
            let answered = said("answered");
            if told.action == "server.restarted" {
                format!("saw that {target} was started again.{answered}")
            } else {
                format!("saw an update on {target}:{}{answered}", said("installed"))
            }
        }
        ("server.address", _) => {
            let address = |key: &str| told.text(key).map(str::to_owned);
            let from = address("from").unwrap_or_default();
            match address("to") {
                Some(to) => format!("saw the second address of {target} change from {from} to {to}."),
                None => format!("saw that {target} no longer has the address {from}."),
            }
        }
        ("server.visitors", "started") => {
            format!("chose what visitors without a site get on {target}. Sokmo sends it again by itself.")
        }
        ("server.agent", "succeeded") => format!("switched {target} to the Sokmo agent."),
        ("server.agent", "failed") => format!("couldn’t switch {target} to the Sokmo agent."),
        ("server.agent", _) => format!("requested the Sokmo agent on {target}."),
        ("server.php_remove", result) => {
            let version = told.text("version");
            let what = format!("PHP {} from {target}", version.unwrap_or("version"));
            match result {
                "started" => format!("asked to remove {what}."),
                "failed" => format!("couldn’t remove {what}."),
                _ => format!("removed {what}."),
            }
        }
        ("server.provision", "succeeded") => format!("finished setting up {target}."),
        ("server.provision", "failed") => format!("couldn't finish setting up {target}."),
        ("server.provision", _) => format!("is setting up {target}."),
        ("server.delete", "succeeded") if told.is("panel_only", true) => match told.number("sites") {
            Some(1) | None => format!("removed the server {target} and its site from the panel only."),
            Some(sites) => format!("removed the server {target} and {sites} sites from the panel only."),
        },
        _ => return None,
    })
}

#[test]
fn the_diary_says_whether_new_sites_are_allowed() {
    use crate::models::{ActorType, AuditLog};
    use laravel::time::Timestamp;

    for (allowed, expected) in [
        (false, "turned off new sites on web."),
        (true, "allowed new sites on web again."),
    ] {
        let entry = AuditLog {
            id: 1,
            team_id: 1,
            actor_type: ActorType::User,
            actor_name: "Ada".into(),
            action: "server.update".into(),
            target: "web".into(),
            result: "succeeded".into(),
            meta: Some(serde_json::json!({"new_sites": allowed})),
            created_at: Timestamp::UNIX_EPOCH,
            updated_at: Timestamp::UNIX_EPOCH,
            team: Default::default(),
            __connection: Default::default(),
        };
        assert_eq!(super::describe(&entry, true), expected);
        let detail = crate::http::resources::AuditDetail::of(&entry, true).unwrap();
        assert_eq!(detail.words.as_deref(), Some(expected));
    }
}
