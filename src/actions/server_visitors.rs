//! What visitors get who come to a server and to none of its sites. An answer is saved as waiting, sent, and
//! counts once the server has it. See `docs/decisions/0031-visitors-without-a-site.md`.

use std::time::Duration;

use base64ct::{Base64, Encoding};
use laravel::cache;
use laravel::db;
use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::time::{Timestamp, ToSpan};
use laravel::validation::{InvalidInput, invalid};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sokmo_engine::agent;
use sokmo_engine::visitors::{self, Answer, LOGO_LIMIT, OwnPage, VISITORS_AGENT};

use super::log_sources::has_agent;
use super::status_domains;
use super::status_images;
use crate::models::visitor_answer::visitors as all;
use crate::models::{
    ActorType, AuditLog, ImageKind, Server, ServerStatus, SetupStatus, Site, User, VisitorAnswer, VisitorChoice,
    VisitorQuestion,
};
use crate::services::commands;
use crate::services::dns::Resolver;
use crate::services::remote::{Connection, Remote};

const LOOKUP: Duration = Duration::from_secs(3);

/// An answer as a person or an agent asks for it.
#[laravel::input]
#[derive(Clone, Debug)]
pub struct Wish {
    #[validate(required)]
    pub answer: Choice,
    /// For `site`.
    pub site: Option<Uuid>,
    /// For `send`.
    pub to: Option<String>,
    /// For `page`. Without all three it is the standard page.
    pub title: Option<String>,
    pub text: Option<String>,
    /// The version of a logo that this server has already, or a new picture in base64.
    pub logo: Option<String>,
}

/// Input stays strict even when the database holds a newer choice.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, laravel::prelude::Enum)]
#[serde(rename_all = "snake_case")]
pub enum Choice {
    Page,
    Site,
    Send,
    Nothing,
}

/// An answer that was checked, ready for its row.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Checked {
    answer: VisitorChoice,
    site_id: Option<u64>,
    address: Option<String>,
    title: Option<String>,
    text: Option<String>,
    /// In base64, with its version.
    logo: Option<(String, String)>,
}

/// The server has a web server, and an agent new enough to change what it answers.
pub fn supported(server: &Server) -> bool {
    server.role.can_create_site() && has_agent(server, VISITORS_AGENT)
}

/// Why nothing can be changed on this server now, for the person who tries.
pub fn refusal(server: &Server) -> Option<String> {
    if !server.role.can_create_site() {
        return Some("This server has no sites, and so no visitors.".into());
    }
    agent_refusal(server, VISITORS_AGENT)
}

/// Why this server cannot do what the agent `needed` can, for the person who tries.
pub(super) fn agent_refusal(server: &Server, needed: (u64, u64, u64)) -> Option<String> {
    if server.known_status() != ServerStatus::Ready
        || server.ssh_user != agent::USER
        || server.switching_agent
        || server.agent_phase.is_some()
    {
        return Some("Switch this server to the Sokmo agent first.".into());
    }
    if server.agent_version.is_none() {
        return Some("Sokmo is still getting to know this server. Try again in a few minutes.".into());
    }
    if let Some(newer) = server.newer_agent() {
        return Some(newer);
    }
    (!has_agent(server, needed)).then(|| {
        let (major, minor, patch) = needed;
        format!(
            "This needs sokmo-agent {major}.{minor}.{patch} or newer. The server installs it by itself within a day."
        )
    })
}

/// The agent version that this needs, such as `0.15.0`.
pub fn needed() -> String {
    let (major, minor, patch) = VISITORS_AGENT;
    format!("{major}.{minor}.{patch}")
}

/// The sites of a server that can answer for it.
pub async fn sites(server_id: u64) -> laravel::Result<Vec<Site>> {
    Site::for_work()
        .filter(Site::server_id.eq(server_id) & Site::setup_status.eq(SetupStatus::Ok))
        .filter(Site::removing_at.is_null())
        .with(Site::favicon_version)
        .order_by(Site::domain)
        .get()
        .await
}

impl Wish {
    /// Checks everything that the web server's file will hold. Each problem comes with its field.
    pub async fn check(self, server: &Server, dns: &dyn Resolver) -> laravel::Result<Result<Checked, Problem>> {
        let mut checked = Checked {
            answer: match self.answer {
                Choice::Page => VisitorChoice::Page,
                Choice::Site => VisitorChoice::Site,
                Choice::Send => VisitorChoice::Send,
                Choice::Nothing => VisitorChoice::Nothing,
            },
            site_id: None,
            address: None,
            title: None,
            text: None,
            logo: None,
        };
        let problem = match self.answer {
            Choice::Nothing => None,
            Choice::Site => match self.site {
                None => Some(("site", "Choose a site.".to_owned())),
                Some(id) => {
                    let found = Site::for_work()
                        .filter(Site::public_id.eq(id) & Site::server_id.eq(server.id))
                        .filter(Site::setup_status.eq(SetupStatus::Ok) & Site::removing_at.is_null())
                        .value(Site::id)
                        .await?;
                    checked.site_id = found;
                    found
                        .is_none()
                        .then(|| ("site", "Choose a site that is set up on this server.".to_owned()))
                }
            },
            Choice::Send => match visitors::parse_address(self.to.as_deref().unwrap_or_default()) {
                Err(error) => Some(("to", format!("{error}."))),
                Ok(to) => {
                    let circle = leads_back(server, &to, dns).await?;
                    checked.address = Some(to);
                    circle.map(|why| ("to", why))
                }
            },
            Choice::Page => {
                let (title, text) = (words(self.title), words(self.text));
                if title.is_some() || text.is_some() || self.logo.is_some() {
                    match page(server, title, text, self.logo).await? {
                        Err(problem) => Some(problem),
                        Ok((own, logo)) => {
                            checked.title = Some(own.title);
                            checked.text = Some(own.text).filter(|text| !text.is_empty());
                            checked.logo = logo.map(|(bytes, version)| (Base64::encode_string(&bytes), version));
                            None
                        }
                    }
                } else {
                    None
                }
            }
        };
        Ok(match problem {
            Some(problem) => Err(problem),
            None => Ok(checked),
        })
    }
}

/// A field of [`Wish`], and what is wrong with it.
pub type Problem = (&'static str, String);

/// Browsers send a new line as two characters.
fn words(text: Option<String>) -> Option<String> {
    text.map(|text| text.replace("\r\n", "\n").replace('\r', "\n").trim().to_owned())
        .filter(|text| !text.is_empty())
}

type Page = (OwnPage, Option<(Vec<u8>, String)>);

async fn page(
    server: &Server,
    title: Option<String>,
    text: Option<String>,
    logo: Option<String>,
) -> laravel::Result<Result<Page, Problem>> {
    let own = OwnPage {
        title: title.unwrap_or_default(),
        text: text.unwrap_or_default(),
        logo: None,
    };
    if let Err(error) = own.validate() {
        let field = if error == visitors::VisitorsError::Title {
            "title"
        } else {
            "text"
        };
        return Ok(Err((field, format!("{error}."))));
    }
    let Some(logo) = logo else { return Ok(Ok((own, None))) };
    if logo.len() == 16 {
        let kept = VisitorAnswer::query()
            .filter(VisitorAnswer::server_id.eq(server.id) & VisitorAnswer::logo_version.eq(&logo))
            .value(VisitorAnswer::logo)
            .await?
            .flatten();
        return Ok(kept
            .map(|bytes| (own, Some((bytes, logo))))
            .ok_or_else(|| ("logo", "This logo is not here any more. Choose it again.".into())));
    }
    let Ok(bytes) = Base64::decode_vec(&logo) else {
        return Ok(Err(("logo", "Choose the picture again.".into())));
    };
    Ok(self::logo(bytes)
        .await?
        .map(|logo| (own, Some(logo)))
        .map_err(|why| ("logo", why)))
}

/// A picture that somebody chose, drawn again as a PNG, with its version.
pub async fn logo(bytes: Vec<u8>) -> laravel::Result<Result<(Vec<u8>, String), String>> {
    Ok(match status_images::clean(ImageKind::Logo, bytes).await? {
        Err(refused) => Err(refused.to_string()),
        Ok(clean) if clean.bytes.len() > LOGO_LIMIT => {
            Err("This picture is too detailed. Choose one with fewer colours, or a smaller one.".into())
        }
        Ok(clean) => Ok((clean.bytes, clean.version)),
    })
}

/// Why visitors would come back to this same server and still find no site.
async fn leads_back(server: &Server, to: &str, dns: &dyn Resolver) -> laravel::Result<Option<String>> {
    let Some(host) = visitors::address_host(to) else {
        return Ok(None);
    };
    let used = Site::query()
        .filter(Site::server_id.eq(server.id) & Site::removing_at.is_null())
        .get()
        .await?;
    if used.iter().any(|site| site.hostnames().contains(&host))
        || status_domains::panel_host().is_some_and(|panel| panel == host)
        || status_domains::may_have_certificate(&host).await?
    {
        return Ok(None);
    }
    // Without an answer the DNS says nothing about the name, and the server closes a circle itself.
    let Ok(Ok(found)) = tokio::time::timeout(LOOKUP, dns.addresses(&host)).await else {
        return Ok(None);
    };
    Ok(if found.is_empty() {
        Some(format!(
            "{host} leads nowhere yet. Check the spelling, or add its DNS record first."
        ))
    } else if found.contains(&server.ip_address)
        || server.second_ip_address.is_some_and(|address| found.contains(&address))
    {
        Some(format!(
            "{host} leads to this same server, and no site here has it. Visitors would go round in circles."
        ))
    } else {
        None
    })
}

/// Gives the server these answers and remembers them. A question that is not named keeps its own.
pub async fn change(
    user: &User,
    server: &Server,
    wishes: Vec<(VisitorQuestion, Wish)>,
    remote: &dyn Remote,
    dns: &dyn Resolver,
) -> laravel::Result<Arrival> {
    crate::actions::site_move::check_server(server.id, "visitors").await?;
    if let Some(why) = refusal(server) {
        invalid!(visitors => why);
    }
    if wishes.is_empty() {
        invalid!(visitors => "Choose an answer first.");
    }
    let mut checked = Vec::new();
    let mut errors = InvalidInput::new();
    for (question, wish) in wishes {
        match wish.check(server, dns).await? {
            Ok(answer) => checked.push((question, answer)),
            Err((field, why)) => {
                errors.add(format!("{}.{field}", question.engine()?.as_str()), why);
            }
        }
    }
    if !errors.is_empty() {
        return Err(errors.into());
    }

    let done = turn(server.id)?
        .block(10.seconds())
        .get(async || {
            super::site_move::check_server(server.id, "visitors").await?;
            let given = hand_over(remote, server, &checked).await?;
            let outcome = match given {
                Given::Done => "succeeded",
                Given::Unsure => "started",
                Given::NotSent(_) | Given::Refused(_) => "failed",
            };
            let meta = Some(described(&checked).await?);
            AuditLog::on_server(user, server, "server.visitors", outcome, meta).await?;
            Ok::<_, laravel::Error>(given)
        })
        .await;
    let why = match done {
        Ok(Given::Done) => return Ok(Arrival::Now),
        Ok(Given::Unsure) => return Ok(Arrival::Later),
        Ok(Given::NotSent(error)) => format!("Nothing changed for visitors. {error}"),
        Ok(Given::Refused(error)) => format!("The server did not take this. {error}"),
        Err(error) if error.is::<cache::LockTimeout>() => {
            invalid!(visitors => "Somebody else is changing this right now. Try again in a moment.")
        }
        Err(error) => return Err(error),
    };
    tracing::warn!(server_id = server.id, %why, "could not change what visitors without a site get");
    invalid!(visitors => why)
}

/// When a server has the answers that somebody saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrival {
    Now,
    /// The answers are still waiting. Upkeep tries again.
    Later,
}

/// What the panel knows about answers that it sent.
enum Given {
    Done,
    /// The command never ran there.
    NotSent(laravel::Error),
    /// The server said no.
    Refused(laravel::Error),
    /// The connection broke or the time was over. The server may have finished.
    Unsure,
}

async fn lock_for_handover(server_id: u64) -> laravel::Result<()> {
    Server::query().lock_for_update().find_or_fail(server_id).await?;
    super::site_move::check_server(server_id, "visitors").await
}

/// Saves these answers as waiting and then sends them. When the reply is lost, or the panel stops before it
/// comes, the upkeep sends them again: see [`apply_waiting`].
async fn hand_over(
    remote: &dyn Remote,
    server: &Server,
    checked: &[(VisitorQuestion, Checked)],
) -> laravel::Result<Given> {
    let before = VisitorAnswer::on(server.id).await?;
    let Some(mut wanted) = all(&before) else {
        invalid!(visitors => VisitorAnswer::UPDATE);
    };
    for (question, answer) in checked {
        let slot = match question {
            VisitorQuestion::Address => &mut wanted.address,
            VisitorQuestion::Domain => &mut wanted.domain,
            VisitorQuestion::Unknown => invalid!(visitors => VisitorAnswer::UPDATE),
        };
        *slot = Some(answer.engine()?);
    }
    let command = agent::visitors(&wanted)?;
    let connection = match remote.connect(server).await {
        Ok(connection) => connection,
        Err(error) => return Ok(Given::NotSent(error)),
    };
    db::transaction(async |_| {
        lock_for_handover(server.id).await?;
        for (question, answer) in checked {
            answer.keep(server.id, *question, None).await?;
        }
        Ok::<_, laravel::Error>(())
    })
    .await?;
    let given = match commands::capture(&*connection.runner, &command).await {
        Ok(ran) if ran.disconnected || ran.timed_out => Given::Unsure,
        Ok(ran) => match ran.require(&command) {
            Ok(_) => Given::Done,
            Err(error) => Given::Refused(error),
        },
        Err(error) if commands::never_ran(&error) => Given::NotSent(error),
        Err(_) => Given::Unsure,
    };
    match given {
        Given::Done => arrived(server.id).await?,
        Given::NotSent(_) => put_back(server.id, &before, checked, true).await?,
        Given::Refused(_) => put_back(server.id, &before, checked, false).await?,
        Given::Unsure => {}
    }
    Ok(given)
}

/// The server has every answer that waited.
async fn arrived(server_id: u64) -> laravel::Result<()> {
    VisitorAnswer::query()
        .filter(VisitorAnswer::known_names())
        .filter(VisitorAnswer::server_id.eq(server_id) & VisitorAnswer::applied_at.is_null())
        .update()
        .applied_at(laravel::now())
        .await?;
    Ok(())
}

/// The answers of before take the place of the ones that the server did not get. `untouched`: the server
/// surely has what it had. An agent before 0.21.0 can refuse and still keep a part, so all are sent again.
async fn put_back(
    server_id: u64,
    before: &[VisitorAnswer],
    checked: &[(VisitorQuestion, Checked)],
    untouched: bool,
) -> laravel::Result<()> {
    db::transaction(async |_| {
        for (question, _) in checked {
            match before.iter().find(|row| row.question == *question) {
                Some(row) => {
                    let applied_at = row.applied_at.filter(|_| untouched);
                    Checked::from(row).keep(server_id, *question, applied_at).await?;
                }
                None => {
                    VisitorAnswer::query()
                        .filter(VisitorAnswer::server_id.eq(server_id) & VisitorAnswer::question.eq(*question))
                        .delete()
                        .await?;
                }
            }
        }
        if !untouched {
            VisitorAnswer::query()
                .filter(VisitorAnswer::server_id.eq(server_id) & VisitorAnswer::known_names())
                .update()
                .applied_at(None::<Timestamp>)
                .await?;
        }
        Ok::<_, laravel::Error>(())
    })
    .await
}

/// Gives a server all its answers when any one of them is waiting.
pub async fn apply_waiting(connection: &Connection, server: &Server) -> laravel::Result<()> {
    turn(server.id)?
        .block(3.minutes())
        .get(async || send_waiting(connection, server).await.map(|_| ()))
        .await
}

/// Only for who has the [`turn`] of this server.
async fn send_waiting(connection: &Connection, server: &Server) -> laravel::Result<Arrival> {
    let answers = VisitorAnswer::on(server.id).await?;
    if answers.iter().all(|answer| answer.applied_at.is_some()) {
        return Ok(Arrival::Now);
    }
    if !supported(server) || super::site_move::server_reason(server.id).await?.is_some() {
        return Ok(Arrival::Later);
    }
    let Some(wanted) = all(&answers) else {
        return Ok(Arrival::Later);
    };
    commands::require(connection, &agent::visitors(&wanted)?).await?;
    arrived(server.id).await?;
    Ok(Arrival::Now)
}

/// A new server starts with the short page for both questions. The upkeep a few minutes later brings it
/// there, see [`apply_waiting`].
pub async fn start(server: &Server) -> laravel::Result<()> {
    if !server.role.can_create_site() || !VisitorAnswer::on(server.id).await?.is_empty() {
        return Ok(());
    }
    // One that was in Sokmo before keeps what its visitors get now.
    if server.agreed_key().is_some() {
        return Ok(());
    }
    // One that was set up before and has sites is not new.
    if Site::query().filter(Site::server_id.eq(server.id)).exists().await? {
        return Ok(());
    }
    for question in VisitorQuestion::ALL {
        create!(VisitorAnswer {
            server_id: server.id,
            question,
            answer: VisitorChoice::Page,
        })
        .await?;
    }
    Ok(())
}

/// Puts this answer in the place of a site that goes, and gives it to the server before the site leaves.
pub async fn replace(
    connection: &Connection,
    server: &Server,
    site: &Site,
    answer: Option<&Checked>,
) -> laravel::Result<()> {
    turn(server.id)?
        .block(3.minutes())
        .get(async || {
            if VisitorAnswer::blocks_removal(site).await? {
                return Err(laravel::Error::msg(VisitorAnswer::UPDATE));
            }
            if let Some(answer) = answer {
                db::transaction(async |_| {
                    let questions = VisitorAnswer::by_site(site.id).await?;
                    if questions.is_empty() {
                        return Ok(());
                    }
                    lock_for_handover(server.id).await?;
                    for question in &questions {
                        answer.keep(server.id, *question, None).await?;
                    }
                    let answers: Vec<_> = questions.iter().map(|question| (*question, answer.clone())).collect();
                    let mut meta = described(&answers).await?;
                    meta["server_id"] = json!(server.id);
                    meta["instead_of"] = json!(site.domain);
                    create!(AuditLog {
                        team_id: server.team_id,
                        actor_type: ActorType::Sokmo,
                        actor_name: "Sokmo",
                        action: "server.visitors",
                        target: &server.name,
                        result: "started",
                        meta,
                    })
                    .await?;
                    Ok::<_, laravel::Error>(())
                })
                .await?;
            }
            match send_waiting(connection, server).await? {
                Arrival::Now => Ok(()),
                Arrival::Later => Err(laravel::Error::msg(
                    "The visitor change is still waiting. Retry removal after the server applies it.",
                )),
            }
        })
        .await
}

impl From<&VisitorAnswer> for Checked {
    fn from(row: &VisitorAnswer) -> Self {
        let logo = row.logo.as_deref().map(Base64::encode_string);
        Self {
            answer: row.answer,
            site_id: row.site_id,
            address: row.address.clone(),
            title: row.title.clone(),
            text: row.text.clone(),
            logo: logo.zip(row.logo_version.clone()),
        }
    }
}

impl Checked {
    fn engine(&self) -> laravel::Result<Answer> {
        Ok(match (self.answer, self.site_id, &self.address) {
            (VisitorChoice::Unknown, ..) => return Err(laravel::Error::msg(VisitorAnswer::UPDATE)),
            (VisitorChoice::Site, Some(id), _) => Answer::Site { id },
            (VisitorChoice::Send, _, Some(to)) => Answer::Send { to: to.clone() },
            (VisitorChoice::Nothing, ..) => Answer::Nothing,
            _ => Answer::Page {
                own: self.title.as_ref().map(|title| OwnPage {
                    title: title.clone(),
                    text: self.text.clone().unwrap_or_default(),
                    logo: self.logo.as_ref().map(|(text, _)| text.clone()),
                }),
            },
        })
    }

    pub fn is_site(&self, site: &Site) -> bool {
        self.site_id == Some(site.id)
    }

    pub(crate) fn unknown(&self) -> bool {
        self.answer == VisitorChoice::Unknown
    }

    async fn keep(
        &self,
        server_id: u64,
        question: VisitorQuestion,
        applied_at: Option<Timestamp>,
    ) -> laravel::Result<()> {
        if self.unknown() || question == VisitorQuestion::Unknown {
            return Err(laravel::Error::msg(VisitorAnswer::UPDATE));
        }
        let (logo, logo_version) = self.logo.clone().unzip();
        let logo = logo.map(|text| Base64::decode_vec(&text)).transpose()?;
        let row = VisitorAnswer::query()
            .filter(VisitorAnswer::server_id.eq(server_id) & VisitorAnswer::question.eq(question))
            .lock_for_update()
            .first()
            .await?;
        if row.as_ref().is_some_and(|row| !row.known()) {
            return Err(laravel::Error::msg(VisitorAnswer::UPDATE));
        }
        // The lists of sites show which one answers, and ask only for the sites that changed.
        let touched = [row.as_ref().and_then(|row| row.site_id), self.site_id];
        match row {
            Some(mut row) => {
                update!(row {
                    answer: self.answer,
                    site_id: self.site_id,
                    address: self.address.clone(),
                    title: self.title.clone(),
                    text: self.text.clone(),
                    logo,
                    logo_version,
                    applied_at,
                })
                .await?;
            }
            None => {
                create!(VisitorAnswer {
                    server_id,
                    question,
                    answer: self.answer,
                    site_id: self.site_id,
                    address: self.address.clone(),
                    title: self.title.clone(),
                    text: self.text.clone(),
                    logo,
                    logo_version,
                    applied_at,
                })
                .await?;
            }
        }
        let touched: Vec<u64> = touched.into_iter().flatten().collect();
        if !touched.is_empty() {
            Site::query()
                .filter(Site::id.is_in(touched))
                .update()
                .updated_at(laravel::now())
                .await?;
        }
        Ok(())
    }
}

fn turn(server_id: u64) -> laravel::Result<cache::Lock> {
    cache::lock(&format!("server:visitors:{server_id}"), 4.minutes())
}

/// For the audit log: what was chosen, without the words of the page.
async fn described(answers: &[(VisitorQuestion, Checked)]) -> laravel::Result<Value> {
    let mut meta = json!({});
    for (question, answer) in answers {
        let to = match answer.site_id {
            Some(id) => Site::query().filter(Site::id.eq(id)).value(Site::domain).await?,
            None => answer.address.clone(),
        };
        let own = answer.title.is_some();
        meta[question.engine()?.as_str()] = json!({ "answer": answer.answer, "to": to, "own_page": own });
    }
    Ok(meta)
}
