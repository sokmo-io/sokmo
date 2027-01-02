//! What the Diary shows under a row to explain it.

use serde::Serialize;
use serde_json::Value;
use sokmo_mcp::ToolName;

use super::words::describe;
use crate::models::{ActorType, AuditLog};

/// Actions whose row shows the whole sentence.
const TOLD_IN_FULL: [&str; 22] = [
    "two_factor.recovery_codes",
    "github.webhook",
    "deploy",
    "rollback",
    "deploy_site",
    "rollback_site",
    "site.arrival",
    "set_arrival",
    "site.database_way",
    "site.database_login.add",
    "site.database_login.remove",
    "site.database_login.gone",
    "site.database_login.check",
    "site.build",
    "server.composer",
    "site.protection",
    "site.protection.allow",
    "site.protection.undo",
    "get_protection",
    "set_protection",
    "get_build",
    "set_build",
];

/// What the audit page shows under a row to explain it. Never a secret: names, scopes, the IP, and
/// the reason a step or call failed (already redacted when it was written).
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct AuditDetail {
    /// Whom an invitation is for. Only for owners and admins.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// The role given to a member or in an invitation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_name: Option<String>,
    /// The main domain, branch, health path or PHP version of a site before and after a change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// PHP extensions that a site already had: tried again, on for longer, or ended by themselves.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub again: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub longer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended: Option<String>,
    /// The PHP settings that somebody changed, in words.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub changed: Vec<String>,
    /// The domain a site got, lost or uses in another way.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restart: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restarted: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub database: Option<String>,
    /// Only the panel's records went, because the server did not answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panel_only: Option<bool>,
    /// The server had another site under the number of this one, and kept it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number_taken: Option<bool>,
    /// Whether somebody looked at a database login or copied it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub how: Option<String>,
    /// Who or what a database login is for, and whether it can `read` or `write`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub login: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access: Option<String>,
    /// How many sites went with a server.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sites: Option<u64>,
    /// The PHP version that was removed from a server, or the version of `program`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The database program that was installed on a server, such as `MySQL`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    /// How often a backup plan runs, and how many days it keeps backups.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub every: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_days: Option<u64>,
    /// What one change was about, when it was more than one: moved servers or sites, or sites with
    /// a new backup plan.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub redirect_host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grant_scope: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// The site a storage connection was attached to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token_name: Option<String>,
    /// The scope the MCP tool needs: `read`, `deploy` or `admin`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub required_scope: Option<String>,
    /// The scope the token had.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held_scope: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ip: Option<String>,
    /// What a server installed by itself, in words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installed: Option<String>,
    /// How its sites took that, in words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answered: Option<String>,
    /// The deploy step that failed, such as `health`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The whole sentence after the name, where the overview and the Diary say the same.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub words: Option<String>,
}

impl AuditDetail {
    /// The details an entry has, or `None` when it has none. Only people who `may_manage` the team
    /// see email addresses and the addresses of visitors.
    pub fn of(entry: &AuditLog, may_manage: bool) -> Option<Self> {
        let meta = Meta(entry);
        let found = entry
            .meta
            .as_ref()
            .is_some_and(|meta| super::found_database(&entry.action, meta));
        let new_sites = entry.action == "server.update" && meta.flag("new_sites").is_some();
        let words =
            (found || new_sites || TOLD_IN_FULL.contains(&entry.action.as_str())).then(|| describe(entry, may_manage));

        let mut detail = Self {
            panel_only: meta.flag("panel_only"),
            number_taken: meta.flag("number_taken"),
            // The sentence names them already.
            changed: if words.is_some() {
                Vec::new()
            } else {
                meta.list("changed")
            },
            names: meta.list("names"),
            method: meta.text("method"),
            redirect_host: meta.text("redirect_host"),
            key: meta.text("key"),
            installed: meta.text("installed"),
            answered: meta.text("answered"),
            step: meta.text("step"),
            // Why a setup stopped can hold what the server printed.
            reason: meta
                .text("reason")
                .filter(|_| !found)
                .filter(|_| may_manage || entry.action != "server.provision"),
            words,
            ..Self::default()
        };
        detail.add_people(meta, may_manage);
        detail.add_site(meta);
        detail.add_server(meta);
        detail.add_call(meta);

        (detail != Self::default()).then_some(detail)
    }

    /// Members, invitations and the apps that a person allowed.
    fn add_people(&mut self, meta: Meta, may_manage: bool) {
        if meta.action().starts_with("team.") {
            self.email = meta.text("email").filter(|_| may_manage);
            self.role = meta.found("role").or_else(|| meta.found("to")).and_then(words_of);
            self.previous_role = meta.text("from");
        }
        if meta.action().starts_with("oauth.") {
            self.grant_scope = meta.text("scope");
        }
    }

    fn add_site(&mut self, meta: Meta) {
        match meta.action() {
            "env.update" => {
                self.restart = meta.flag("restart");
                self.restarted = meta.flag("restarted");
            }
            "site.main_domain" | "site.branch" | "site.health_path" | "site.php" | "server.address" => {
                self.from = meta.text("from");
                self.to = meta.text("to");
            }
            "site.php_extensions" => {
                self.from = meta.text("from");
                self.to = meta.text("to");
                self.again = meta.text("again");
                self.longer = meta.text("longer");
                self.ended = meta.text("ended");
            }
            "site.database_login" => self.how = meta.text("how"),
            "site.delete" => self.database = meta.text("database"),
            "backup.plan" => {
                self.every = meta.text("every");
                self.keep_days = meta.number("keep_days");
            }
            "storage.attach" => self.site = meta.text("site"),
            action if action.starts_with("site.database_login.") => {
                self.login = meta.text("login");
                self.access = meta.text("access");
            }
            action if action.starts_with("site.domain.") => self.domain = meta.text("domain"),
            _ => {}
        }
    }

    /// Servers and projects.
    fn add_server(&mut self, meta: Meta) {
        let sites = || meta.number("sites").filter(|sites| *sites > 0);
        match meta.action() {
            "server.moved" => {
                self.project = meta.text("project");
                self.sites = sites();
            }
            "site.moved" => self.project = meta.text("project"),
            "project.renamed" => self.previous_name = meta.text("from"),
            "server.delete" => self.sites = sites(),
            "server.php_remove" => self.version = meta.text("version"),
            "server.database_install" => {
                self.version = meta.text("version");
                self.program = meta.text("program");
            }
            "database.revoke" => self.server = meta.text("server"),
            _ => {}
        }
    }

    /// The call of a tool: which token it had, and which scope the tool needs.
    fn add_call(&mut self, meta: Meta) {
        let entry = meta.0;
        let call = |key: &str| meta.found("call")?.get(key).and_then(words_of);
        let over_mcp = entry.actor_type == ActorType::Agent;

        self.token_name = call("token_name").or_else(|| over_mcp.then(|| entry.actor_name.clone()));
        self.required_scope = call("required_scope").or_else(|| {
            let tool = entry.action.parse::<ToolName>().ok().filter(|_| over_mcp)?;
            Some(tool.required_scope().to_string())
        });
        self.held_scope = call("held_scope");
        self.ip = call("ip");
    }
}

/// The data of an entry, by key.
#[derive(Clone, Copy)]
struct Meta<'a>(&'a AuditLog);

impl<'a> Meta<'a> {
    fn action(self) -> &'a str {
        &self.0.action
    }

    fn found(self, key: &str) -> Option<&'a Value> {
        self.0.meta.as_ref()?.get(key)
    }

    fn text(self, key: &str) -> Option<String> {
        self.found(key).and_then(words_of)
    }

    fn flag(self, key: &str) -> Option<bool> {
        self.found(key)?.as_bool()
    }

    fn number(self, key: &str) -> Option<u64> {
        self.found(key)?.as_u64()
    }

    fn list(self, key: &str) -> Vec<String> {
        let items = self.found(key).and_then(Value::as_array).into_iter().flatten();
        items.filter_map(words_of).collect()
    }
}

fn words_of(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}
