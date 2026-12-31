use serde::Serialize;

use crate::models::Server;
use crate::notifications::{EventType, Fact, Message, Notice, Severity, panel_url};

#[derive(Serialize)]
pub(crate) struct AgentRepair {
    title: String,
    reason: &'static str,
    command: &'static str,
}

impl AgentRepair {
    pub(crate) fn on(server: &Server) -> Self {
        Self {
            title: format!("Sokmo's agent on {} has not answered for over an hour", server.name),
            reason: "Sokmo cannot deploy or change anything on this server. This does not stop your sites. \
                     To reinstall the agent, run this command as root on the server. Sokmo keeps checking and tells you when it answers.",
            command: "cd \"$(mktemp -d)\" && apt-get update && apt-get download sokmo-agent && dpkg -i sokmo-agent_*.deb",
        }
    }
}

/// What the alert about a server without SSH asks for, and the page where that is. `check` fits every other cause.
pub(super) fn next_step(server: &Server, check: &'static str) -> (&'static str, String) {
    let page = format!("/servers/{}", server.public_id);
    if server.refuses_key() {
        let repair = "Its Access tab shows an owner or admin the command that puts the key back. \
                      Sokmo then connects by itself.";
        return (repair, format!("{page}/access"));
    }
    (check, page)
}

pub(crate) fn agent_silent(server: &Server) -> Notice {
    let repair = AgentRepair::on(server);
    Notice {
        team_id: server.team_id,
        event: EventType::AgentSilent,
        also: Some(EventType::ServerDown),
        message: Message {
            title: repair.title,
            text: repair.reason.into(),
            severity: Severity::Warning,
            url: Some(panel_url(&format!("/servers/{}/access", server.public_id))),
            facts: vec![Fact::new("Command", repair.command)],
            picture: None,
        },
    }
}

pub(crate) fn agent_recovered(server: &Server) -> Notice {
    Notice {
        team_id: server.team_id,
        event: EventType::AgentRecovered,
        also: Some(EventType::ServerRecovered),
        message: Message {
            title: format!("Sokmo's agent on {} answers again", server.name),
            text: "Sokmo can deploy and change things on this server again. There is nothing to do.".into(),
            severity: Severity::Success,
            url: Some(panel_url(&format!("/servers/{}/access", server.public_id))),
            facts: Vec::new(),
            picture: None,
        },
    }
}
