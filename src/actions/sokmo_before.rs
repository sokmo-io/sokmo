//! A server that was in Sokmo before, in this one or in another. The key of its agent is still on it. Setup replaces
//! that key only after a person has read what it means, and never while a server of this Sokmo has it.

use laravel::crypt::Encrypted;
use laravel::db::{self, col};
use laravel::model::update;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::validation::invalid;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::found_programs::Found;
use crate::models::{AuditLog, Server, ServerRole, User, WebServer};
use crate::services::ssh_keys;

/// As `find_old_agent` in `ops/provision/01-connect.sh` reports it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OldAgent {
    /// The fingerprint of the public key that is on the server.
    pub key: String,
    /// The server that this key was made for. Only a hint: the key proves it.
    pub id: Option<Uuid>,
    /// `None` when the server did not say.
    pub role: Option<ServerRole>,
    pub web_server: Option<WebServer>,
    /// How many sites are registered there.
    pub sites: Option<u32>,
}

/// The kind of server or its web server has a name that this version does not know.
const NEWER: &str = "A newer version of Sokmo set up this server. Update this Sokmo first, then try again.";

/// For the page of the server, until somebody agreed.
#[derive(Debug, Serialize)]
pub struct BeforeDetail {
    key: String,
    sites: Option<u32>,
    /// `null` when the diary of the team does not have it: then another Sokmo can still manage the server.
    removed: Option<Removed>,
    /// Why this server cannot be connected.
    refusal: Option<String>,
}

/// The team removed a server with this very key.
#[derive(Debug, Serialize)]
struct Removed {
    name: String,
    at: Timestamp,
}

fn is_fingerprint(key: &str) -> bool {
    key.len() == 50
        && key.strip_prefix("SHA256:").is_some_and(|hash| {
            hash.bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"+/".contains(&byte))
        })
}

impl OldAgent {
    pub fn is_valid(&self) -> bool {
        is_fingerprint(&self.key)
    }

    /// Why this machine cannot be another server: one of this Sokmo has the key now, in any team.
    pub async fn still_here(&self, server: &Server) -> laravel::Result<Option<String>> {
        if let Some(id) = self.id.filter(|id| *id != server.public_id)
            && let Some(other) = Server::first_where(Server::public_id.eq(id)).await?
            && other.agent_key().as_ref() == Some(&self.key)
        {
            return Ok(Some(refusal_of(
                &other.name,
                other.team_id == server.team_id,
                other.runs_panel,
            )));
        }
        self.held_by_any(server).await
    }

    /// Somebody can have changed or removed the ID beside the key, so without a match every key is compared.
    async fn held_by_any(&self, server: &Server) -> laravel::Result<Option<String>> {
        let own = i64::try_from(server.id).unwrap_or(i64::MAX);
        let team = i64::try_from(server.team_id).unwrap_or(i64::MAX);
        let others: Vec<(i64, String, bool, Encrypted<String>)> = db::table("servers")
            .select(["team_id", "name", "runs_panel", "agent_private_key"])
            .filter(col("id").ne(own) & col("agent_private_key").is_not_null())
            .get()
            .await?;
        let holder = others
            .iter()
            .find(|(_, _, _, private)| fingerprint_of(private).as_ref() == Some(&self.key));
        Ok(holder.map(|(other, name, runs_panel, _)| refusal_of(name, *other == team, *runs_panel)))
    }

    /// Steps 7 and 8 refuse another choice than the one that is there.
    fn other_choice(&self, server: &Server) -> Option<String> {
        // Also on a database server: the last step would put this file away.
        if self.web_server == Some(WebServer::Unknown) {
            return Some(NEWER.to_owned());
        }
        let role = self.role?;
        let web = self.web_server.filter(|_| role.can_create_site());
        if role == server.role && web.is_none_or(|web| web == server.web_server) {
            return None;
        }
        let kind = match role {
            ServerRole::AppDatabase => "an app and database server",
            ServerRole::App => "an app server",
            ServerRole::Database => "a database server",
            ServerRole::Unknown => return Some(NEWER.to_owned()),
        };
        let web = match web {
            Some(WebServer::Caddy) => " with Caddy",
            Some(WebServer::Nginx) => " with Nginx",
            Some(WebServer::Unknown) => return Some(NEWER.to_owned()),
            None => "",
        };
        Some(format!(
            "This server was in Sokmo before, as {kind}{web}. Add it to Sokmo again with the same choices."
        ))
    }

    /// Why it cannot be connected as this server.
    pub async fn refusal(&self, server: &Server) -> laravel::Result<Option<String>> {
        Ok(self.still_here(server).await?.or_else(|| self.other_choice(server)))
    }

    async fn removed(&self, team_id: u64) -> laravel::Result<Option<Removed>> {
        let line = AuditLog::query()
            .filter(AuditLog::team_id.eq(team_id) & AuditLog::action.eq("server.delete"))
            .filter(AuditLog::result.eq("succeeded") & db::col("meta->agent_key").eq(self.key.as_str()))
            .order_by(AuditLog::id.desc())
            .first()
            .await?;
        Ok(line.map(|line| Removed {
            name: line.target,
            at: line.created_at,
        }))
    }
}

fn fingerprint_of(private: &str) -> Option<String> {
    ssh_keys::fingerprint(&ssh_keys::public_key(private).ok()?)
}

/// Why this machine cannot be another server of the team: it is one already. Another team is not looked at,
/// because anybody can read the host key of a server and report it. Only the panel's own machine is refused to all.
pub(super) async fn the_same_machine(
    host_key: &str,
    before: Option<&OldAgent>,
    server: &Server,
) -> laravel::Result<Option<String>> {
    let Some(fingerprint) = ssh_keys::fingerprint(host_key) else {
        return Ok(None);
    };
    if runs_the_panel(server, &fingerprint).await? {
        return Ok(Some(format!("{PANEL_MACHINE} Run the command on another server.")));
    }
    let name = known_as(server, &fingerprint).await?;
    if name.is_none()
        && let Some(old) = before
    {
        return old.still_here(server).await;
    }
    Ok(name.map(|name| format!("This machine is in Sokmo already, as {name}. Run the command on another server.")))
}

/// The name of another server of the team with this host key.
pub(crate) async fn known_as(server: &Server, fingerprint: &str) -> laravel::Result<Option<String>> {
    // Two commands can run on one machine at the same time.
    laravel::db::query!("SELECT pg_advisory_xact_lock(hashtextextended({fingerprint}, 472))")
        .statement()
        .await?;
    Server::query()
        .filter(Server::team_id.eq(server.team_id) & Server::id.ne(server.id))
        .filter(Server::host_key_fingerprint.eq(fingerprint))
        .order_by(Server::id)
        .value(Server::name)
        .await
}

pub(crate) const PANEL_MACHINE: &str = "This machine runs the Sokmo panel.";

/// Whether another server with this host key, of any team, is the machine that the panel runs on.
pub(crate) async fn runs_the_panel(server: &Server, fingerprint: &str) -> laravel::Result<bool> {
    Server::query()
        .filter(Server::runs_panel.eq(true) & Server::id.ne(server.id))
        .filter(Server::host_key_fingerprint.eq(fingerprint))
        .exists()
        .await
}

/// Another team is not named.
fn refusal_of(name: &str, same_team: bool, runs_panel: bool) -> String {
    if runs_panel {
        format!("{PANEL_MACHINE} Run the command on another server.")
    } else if same_team {
        format!("This machine is in Sokmo already, as {name}. Run the command on another server.")
    } else {
        "This machine is in Sokmo already, in another team. Remove it there first, or use another server.".to_owned()
    }
}

impl Server {
    /// The fingerprint of the key that Sokmo made for the agent of this server.
    pub fn agent_key(&self) -> Option<String> {
        fingerprint_of(self.agent_private_key.as_ref()?)
    }

    /// The old key that nobody agreed to replace yet. Another role or web server afterwards takes the agreement back.
    pub fn unanswered_agent(&self) -> Option<&OldAgent> {
        let found = self.found.as_ref()?;
        found
            .before
            .as_ref()
            .filter(|before| found.replace.as_ref() != Some(&before.key) || before.other_choice(self).is_some())
    }

    /// The old key that a person agreed to replace.
    pub fn agreed_key(&self) -> Option<&str> {
        self.found.as_ref()?.replace.as_deref()
    }

    pub async fn before(&self) -> laravel::Result<Option<BeforeDetail>> {
        let Some(old) = self.unanswered_agent() else {
            return Ok(None);
        };
        Ok(Some(BeforeDetail {
            key: old.key.clone(),
            sites: old.sites,
            removed: old.removed(self.team_id).await?,
            refusal: old.refusal(self).await?,
        }))
    }
}

/// Remembers the key that the server has. An answer for another key counts no more.
pub fn noted(server: &Server, old: Option<OldAgent>) -> Option<Found> {
    let old = old.filter(|old| server.agent_key().as_ref() != Some(&old.key));
    let mut found = server.found.as_ref().map(|found| found.0.clone()).unwrap_or_default();
    found.replace = found
        .replace
        .filter(|key| old.as_ref().is_some_and(|old| old.key == *key));
    found.before = old;
    (found.before.is_some() || !found.programs.is_empty()).then_some(found)
}

/// A person has read what happens to the server. `key` is the one that the page was about.
pub async fn agree(user: &User, server: &mut Server, key: &str) -> laravel::Result<()> {
    let Some(old) = server.unanswered_agent().filter(|old| old.key == key).cloned() else {
        invalid!(server => "This server changed in the meantime. Reload the page and look again.");
    };
    if let Some(reason) = old.refusal(server).await? {
        invalid!(server => reason);
    }
    let mut found = server.found.as_ref().map(|found| found.0.clone()).unwrap_or_default();
    found.replace = Some(old.key.clone());
    let meta = json!({"server": server.public_id, "old_key": old.key});
    AuditLog::user(user, "server.reconnect", &server.name, "succeeded", Some(meta)).await?;
    update!(server { found: Some(found) }).await
}

/// How the steps 1 and 8 name what they met: the fingerprint, the ID, the role, the web server and the number of sites,
/// with "-" for what the server did not say.
const MET: &str = "This server was in Sokmo before: ";

pub fn met_by_setup(reason: &str) -> Option<OldAgent> {
    let (_, facts) = reason.split_once(MET)?;
    let (facts, _) = facts.split_once(". ")?;
    let words: Vec<_> = facts.split(' ').map(|word| (word != "-").then_some(word)).collect();
    let [Some(key), id, role, web_server, sites] = words[..] else {
        return None;
    };
    let old = OldAgent {
        key: key.to_owned(),
        id: id.and_then(|id| id.parse().ok()),
        role: role.and_then(|role| serde_json::from_value(role.into()).ok()),
        web_server: web_server.and_then(|web| serde_json::from_value(web.into()).ok()),
        sites: sites.and_then(|sites| sites.parse().ok()),
    };
    old.is_valid().then_some(old)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_machine_is_never_suggested_for_removal() {
        for same_team in [true, false] {
            assert_eq!(
                refusal_of("web-1", same_team, true),
                "This machine runs the Sokmo panel. Run the command on another server."
            );
        }
    }

    #[test]
    fn a_step_names_what_it_met() {
        let key = format!("SHA256:{}", "a".repeat(43));
        let id = "0198f3a4-1111-7222-8333-444455556666";
        let said = |facts: &str| format!("failed with exit code 3: [err] {MET}{facts}. Nothing was changed.");
        let old = met_by_setup(&said(&format!("{key} {id} app nginx 2"))).unwrap();
        assert_eq!((old.id, old.sites), (id.parse().ok(), Some(2)));
        assert_eq!(
            (old.role, old.web_server),
            (Some(ServerRole::App), Some(WebServer::Nginx))
        );
        let old = met_by_setup(&said(&format!("{key} - - - -"))).unwrap();
        assert!(old.id.is_none() && old.role.is_none() && old.sites.is_none());
        for wrong in ["SHA256:short - - - -", "- - - - -", &key, ""] {
            assert!(met_by_setup(&said(wrong)).is_none(), "{wrong}");
        }
    }
}
