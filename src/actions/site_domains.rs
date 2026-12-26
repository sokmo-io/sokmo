//! A site's domains: which names it has, what each one does, what Sokmo sees of them, and the change
//! of the main one.

use std::net::IpAddr;
use std::time::Duration;

use laravel::db;
use laravel::http::client::{self, reqwest};
use laravel::model::{create, update};
use laravel::task;
use laravel::validation::invalid;
use serde::Serialize;
use serde_json::json;
use sokmo_engine::arrival::Arrival;
use sokmo_engine::target::MAX_ALIASES;
use sokmo_engine::{CloudflareNetworks, Finding, HealthChecker, agent, www_counterpart};
use tokio::time::{Instant, timeout_at};
use url::Url;

use crate::actions::certificates::{self, CertificateReason};
use crate::actions::site_arrival::{self, Behind};
use crate::actions::{environments, sites};
use crate::jobs::{ChangeMainDomain, SetUpSite};
use crate::models::{
    AuditLog, CloudflareList, DomainChangeState, DomainRole, Runtime, Server, SetupStatus, Site, SiteDomainChange,
    SiteStatus, Team, User,
};
use crate::services::remote::Remote;
use crate::services::{dns, public_http};
use crate::support::writes::boxed_transaction;

const HTTPS: Duration = Duration::from_secs(5);
const AT_ONCE: usize = 8;

/// The names of a site and what each one does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Domains {
    pub main: String,
    pub aliases: Vec<String>,
    pub redirects: Vec<String>,
    pub www_redirect: bool,
}

impl Domains {
    pub fn of(site: &Site) -> Self {
        Self {
            main: site.domain.clone(),
            aliases: site.aliases.0.clone(),
            redirects: site.redirects.0.clone(),
            www_redirect: site.www_redirect,
        }
    }

    fn www(&self) -> Option<String> {
        self.www_redirect.then(|| www_counterpart(&self.main))
    }

    /// Every name but the main one.
    pub fn others(&self) -> Vec<(String, DomainRole)> {
        let served = self.aliases.iter().map(|name| (name.clone(), DomainRole::Serve));
        let sent = self.redirects.iter().cloned().chain(self.www());
        served.chain(sent.map(|name| (name, DomainRole::Redirect))).collect()
    }

    pub fn role(&self, name: &str) -> Option<DomainRole> {
        self.others()
            .into_iter()
            .find_map(|(other, role)| (other == name).then_some(role))
    }

    pub fn remove(&mut self, name: &str) {
        if self.www().as_deref() == Some(name) {
            self.www_redirect = false;
        }
        self.aliases.retain(|alias| alias != name);
        self.redirects.retain(|from| from != name);
    }

    pub fn set(&mut self, name: &str, role: DomainRole) {
        self.remove(name);
        match role {
            DomainRole::Serve => self.aliases.push(name.to_owned()),
            DomainRole::Redirect => self.redirects.push(name.to_owned()),
        }
    }

    /// The `www` twin of the main domain has its own setting, which every version of the agent knows.
    fn fold_www(&mut self) {
        let www = www_counterpart(&self.main);
        if self.redirects.contains(&www) {
            self.redirects.retain(|name| *name != www);
            self.www_redirect = true;
        }
    }

    /// `www` follows the main domain by itself, so its old name is written down before it would vanish.
    pub fn make_main(&mut self, name: &str, old_role: DomainRole) {
        if let Some(www) = self.www() {
            self.set(&www, DomainRole::Redirect);
        }
        self.remove(name);
        let old = std::mem::replace(&mut self.main, name.to_owned());
        self.fold_www();
        // Never through `www_redirect`: browsers keep that answer, and would go in circles after Undo.
        self.set(&old, old_role);
    }

    pub fn apply(&self, site: &mut Site) {
        site.domain.clone_from(&self.main);
        site.aliases.0.clone_from(&self.aliases);
        site.redirects.0.clone_from(&self.redirects);
        site.www_redirect = self.www_redirect;
    }

    pub async fn save(&self, site: &mut Site) -> laravel::Result<()> {
        update!(site {
            domain: self.main.as_str(),
            aliases: self.aliases.clone(),
            redirects: self.redirects.clone(),
            www_redirect: self.www_redirect,
        })
        .await?;
        Ok(())
    }
}

/// The site under the locks every change of a name takes, in the same order as creating a site.
pub(super) async fn lock(site: &Site) -> laravel::Result<(Server, Site)> {
    let server = Server::query().lock_for_update().find_or_fail(site.server_id).await?;
    let site = Site::query().lock_for_update().find_or_fail(site.id).await?;
    Team::lock(site.team_id).await?;
    Ok((server, site))
}

/// Setup skips a site that something else works on, so a change saved now would never reach the server.
pub(crate) async fn refuse_busy(server: &Server, site: &Site) -> laravel::Result<()> {
    if let Some(reason) = busy_with(server, site).await? {
        invalid!(domain => reason);
    }
    Ok(())
}

/// What works on the site now, as a sentence for the person who has to wait.
pub(super) async fn busy_with(server: &Server, site: &Site) -> laravel::Result<Option<&'static str>> {
    if server.switching_agent {
        return Ok(Some("Wait for the server to finish switching to the agent."));
    }
    if sites::busy(std::slice::from_ref(site)).await? {
        return Ok(Some(
            "Wait for the deploy, setup or environment update of this site to finish.",
        ));
    }
    let changing = SiteDomainChange::latest(site.id)
        .await?
        .is_some_and(|change| change.unfinished());
    Ok(changing.then_some("Wait for the change of the main domain to finish."))
}

/// Adds a name, or gives one of the site's names another role.
pub async fn set(user: &User, site: &Site, name: &str, role: DomainRole) -> laravel::Result<Site> {
    boxed_transaction(async || {
        let (server, mut site) = lock(site).await?;
        let mut domains = Domains::of(&site);
        let before = domains.role(name);
        if name == domains.main {
            invalid!(domain => "This is the main domain of the site.");
        }
        if before == Some(role) {
            return Ok(site);
        }
        refuse_busy(&server, &site).await?;
        domains.set(name, role);
        domains.fold_www();
        if domains.aliases.len() + domains.redirects.len() > MAX_ALIASES {
            invalid!(domain => format!("A site can have {MAX_ALIASES} domains besides the main one."));
        }
        if before.is_none()
            && !sites::taken_names(Some(site.id), site.server_id, site.team_id, &[name.to_owned()])
                .await?
                .is_empty()
        {
            invalid!(domain => "This domain is already in use. Choose another one.");
        }
        domains.save(&mut site).await?;
        let action = if before.is_some() {
            "site.domain.update"
        } else {
            "site.domain.add"
        };
        record(user, &site, action, json!({ "domain": name, "role": role })).await?;
        apply_soon(&mut site).await?;
        Ok(site)
    })
    .await
}

pub async fn remove(user: &User, site: &Site, name: &str) -> laravel::Result<Site> {
    boxed_transaction(async || {
        let (server, mut site) = lock(site).await?;
        let mut domains = Domains::of(&site);
        if name == domains.main {
            invalid!(domain => "Make another domain the main one first.");
        }
        if domains.role(name).is_none() {
            return Err(laravel::abort(404));
        }
        refuse_busy(&server, &site).await?;
        domains.remove(name);
        domains.save(&mut site).await?;
        record(user, &site, "site.domain.remove", json!({ "domain": name })).await?;
        apply_soon(&mut site).await?;
        Ok(site)
    })
    .await
}

async fn record(user: &User, site: &Site, action: &str, meta: serde_json::Value) -> laravel::Result<()> {
    AuditLog::for_team(user, site.team_id, action, &site.domain, "succeeded", Some(meta)).await?;
    Ok(())
}

pub(super) async fn apply_soon(site: &mut Site) -> laravel::Result<()> {
    sites::changes_wait(site).await?;
    if site.setup_status != SetupStatus::Pending {
        SetUpSite { site: site.clone() }.dispatch().await?;
    }
    Ok(())
}

pub struct MainDomain<'a> {
    pub domain: &'a str,
    /// What the old main domain does afterwards.
    pub old_role: DomainRole,
    pub app_url: bool,
    pub undo: bool,
}

/// Queues the change-over. The site keeps its old main domain until the new one answered.
pub async fn make_main(
    user: &User,
    site: &Site,
    choice: &MainDomain<'_>,
    seen: &DomainCheck,
) -> laravel::Result<SiteDomainChange> {
    let to = choice.domain;
    if let Some(reason) = seen.not_ready() {
        invalid!(domain => reason);
    }
    let mut queued = None;
    let result = boxed_transaction(async || {
        let (server, site) = lock(site).await?;
        let mut domains = Domains::of(&site);
        let Some(new_role) = domains.role(to) else {
            invalid!(domain => "Add this domain to the site first.");
        };
        refuse_busy(&server, &site).await?;
        if server.ssh_user != agent::USER {
            invalid!(domain => "Switch the server to the Sokmo agent before changing the main domain.");
        }
        if site.setup_status != SetupStatus::Ok {
            invalid!(domain => "Finish the setup of this site first.");
        }
        if choice.app_url
            && let Some(reason) = Box::pin(super::tuning::address_waits(site.id)).await?
        {
            invalid!(domain => reason);
        }
        domains.make_main(to, choice.old_role);
        if domains.aliases.len() + domains.redirects.len() > MAX_ALIASES {
            invalid!(domain => format!("A site can have {MAX_ALIASES} domains besides the main one. Remove one first."));
        }
        let change = create!(SiteDomainChange {
            site_id: site.id,
            from_domain: &site.domain,
            to_domain: to,
            old_role: choice.old_role,
            new_role,
            app_url: choice.app_url,
            undo: choice.undo,
            state: DomainChangeState::Queued,
        })
        .await?;
        AuditLog::for_team(
            user,
            site.team_id,
            "site.main_domain",
            &site.domain,
            "queued",
            Some(json!({ "from": site.domain, "to": to, "app_url": choice.app_url })),
        )
        .await?;
        ChangeMainDomain { change_id: change.id }.dispatch().await?;
        queued = Some(change.id);
        Ok(change)
    })
    .await;
    if let Err(error) = &result
        && error.is::<db::AfterCommitError>()
        && let Some(change_id) = queued
    {
        let reason = "Could not queue the change. Check the queue and try again.";
        ChangeMainDomain { change_id }.give_up(reason).await?;
        invalid!(domain => reason);
    }
    result
}

/// The choice that takes the last change back.
pub fn undo(change: &SiteDomainChange) -> MainDomain<'_> {
    MainDomain {
        domain: &change.from_domain,
        old_role: change.new_role,
        app_url: change.app_url,
        undo: true,
    }
}

/// How `APP_URL` relates to the main domain. The page shows this and never the value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AppUrl {
    Main,
    Other,
    Missing,
}

pub fn app_url(site: &Site) -> AppUrl {
    match environments::app_url_host(site) {
        None => AppUrl::Missing,
        Some(host) if host == site.domain => AppUrl::Main,
        Some(_) => AppUrl::Other,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Seen {
    /// No DNS record yet.
    Waiting,
    /// The record leads to another address.
    Elsewhere,
    /// The record leads to a proxy, and the proxy leads here.
    Proxied,
    /// Through Cloudflare the domain redirects to itself, and the server does so only over HTTP. Most likely the
    /// mode at Cloudflare is "Flexible". A redirect rule there can look the same.
    Circles,
    /// DNS is right, but HTTPS does not answer yet, or no longer: the server has no certificate that counts.
    Certificate,
    /// It leads here, but the app refuses the name.
    Refused,
    Live,
    /// The DNS did not answer.
    Unknown,
}

/// What a visitor of one domain would meet, and the record it needs.
#[derive(Clone, Debug, Serialize)]
pub struct DomainCheck {
    pub name: String,
    pub state: Seen,
    /// What the addresses belong to, when they are not the server's own.
    pub behind: Option<Behind>,
    /// Something answers through Cloudflare, and nothing says that it is this server: an old one can be as
    /// healthy, and Cloudflare can redirect by itself.
    pub hidden: bool,
    pub addresses: Vec<IpAddr>,
    /// The first of `records`.
    pub record_type: &'static str,
    pub value: IpAddr,
    pub records: Vec<dns::Record>,
    pub wrong: Vec<dns::WrongRecord>,
    /// Which records to change, while they lead somewhere else.
    pub advice: Option<String>,
    /// Why there is no certificate yet, as far as the server knows it.
    pub certificate: Option<CertificateReason>,
}

impl DomainCheck {
    /// Why this domain cannot be the main one yet.
    pub(crate) fn not_ready(&self) -> Option<String> {
        let (name, value) = (&self.name, self.value);
        Some(match self.state {
            _ if self.hidden => format!(
                "Cloudflare hides which server {name} leads to. Set its record there to \"DNS only\" until it is the \
                 main domain, and turn the proxy on again after that."
            ),
            Seen::Live | Seen::Proxied | Seen::Refused => return None,
            Seen::Waiting => format!("{name} has no DNS record yet. Add the record to {value} first."),
            Seen::Elsewhere => {
                let advice = self.advice.as_deref().unwrap_or_default();
                format!("{name} does not lead to this server yet. {advice}")
            }
            Seen::Circles => format!(
                "Visitors of {name} go in circles. The likely cause is the SSL/TLS mode at Cloudflare: set it to \
                 \"Full (strict)\". If it is set already, look for a redirect rule there."
            ),
            Seen::Certificate => match &self.certificate {
                Some(reason) if reason.expired => reason.sentence(),
                Some(reason) if !reason.waits => format!("{name} has no certificate yet. {}", reason.sentence()),
                _ => format!("{name} does not answer over HTTPS yet. Wait for its certificate."),
            },
            Seen::Unknown => format!("Sokmo could not look up {name}. Try again."),
        })
    }
}

/// All that leads away leads to Cloudflare, which hides the server behind it.
fn behind_cloudflare(found: &dns::DnsStatus, cloudflare: &CloudflareNetworks) -> bool {
    let mut wrong = found.wrong.iter().map(|record| record.address).peekable();
    wrong.peek().is_some() && wrong.all(|address| cloudflare.contains(address))
}

/// The same answer when it surely keeps visitors away from the server: there is no record, or one leads somewhere
/// else. Behind Cloudflare and behind the team's own proxies nobody can say, and a name below sslip.io has its address
/// in it and needs no record.
pub async fn leads_away(site: &Site, found: dns::DnsStatus) -> laravel::Result<Option<dns::DnsStatus>> {
    let by_own_proxy = match &site.arrival.0 {
        Arrival::Proxies(proxies) => {
            let mut wrong = found.wrong.iter();
            wrong.any(|record| proxies.iter().any(|proxy| proxy.contains(record.address)))
        }
        Arrival::Direct | Arrival::Cloudflare => false,
    };
    if found.status == "matches"
        || by_own_proxy
        || found.name.ends_with(".sslip.io")
        || behind_cloudflare(&found, &CloudflareList::current().await?.list())
    {
        return Ok(None);
    }
    Ok(Some(found))
}

/// The reason of a deploy whose app answered on its server, but not at this domain.
pub fn domain_finding(found: &dns::DnsStatus) -> Finding {
    let name = &found.name;
    let (message, action) = match &found.advice {
        Some(advice) if found.partly() => (format!("Some visitors of {name} reach another server"), advice.clone()),
        Some(advice) => (format!("{name} does not lead to this server"), advice.clone()),
        None => (
            format!("{name} has no DNS record yet"),
            format!("Add an {} record for it to {}.", found.record_type, found.value),
        ),
    };
    Finding {
        message,
        action: format!("{action} The app itself answered on its server."),
    }
}

/// Looks at these names of the site, a few at a time.
pub async fn check_all(
    site: &Site,
    names: Vec<String>,
    server: &dns::Addresses,
    dns: &dyn dns::Resolver,
    http: &public_http::Resolver,
    remote: &dyn Remote,
) -> laravel::Result<Vec<DomainCheck>> {
    let health = remote.polling_health();
    let cloudflare = CloudflareList::current().await?.list();
    let mut seen = task::map(names, AT_ONCE, async |name| {
        Ok::<_, laravel::Error>(check(site, name, server, &cloudflare, dns, http, &*health).await)
    })
    .await?;
    Box::pin(site_arrival::remember(site, &mut seen)).await?;
    Box::pin(certificates::explain(site, &mut seen, server, &cloudflare, remote)).await?;
    Ok(seen)
}

async fn check(
    site: &Site,
    name: String,
    server: &dns::Addresses,
    cloudflare: &CloudflareNetworks,
    dns: &dyn dns::Resolver,
    http: &public_http::Resolver,
    health: &dyn HealthChecker,
) -> DomainCheck {
    let found = dns::status(dns, &name, server).await.ok();
    let by_cloudflare = found.as_ref().is_some_and(|found| behind_cloudflare(found, cloudflare));
    let role = Domains::of(site).role(&name);
    // Laravel for Rust and Go answer 400 to a host they do not trust. PHP takes every host.
    let refuses = |status| status == 400 && site.runtime != Runtime::Php;
    let ask = async || health.check(&format!("https://{name}{}", site.health_path)).await;
    let state = match found.as_ref().map(|found| found.status) {
        None => Seen::Unknown,
        Some("missing") => Seen::Waiting,
        Some("matches") => match ask().await {
            Ok(answer) if refuses(answer.status) => Seen::Refused,
            Ok(_) => Seen::Live,
            Err(_) => Seen::Certificate,
        },
        // Another server can answer too. Only the redirect to the main domain, or its health, shows ours.
        Some(_) if name == site.domain && site.status == SiteStatus::Up => Seen::Proxied,
        Some(_) if role == Some(DomainRole::Redirect) && redirects_to(http, &name, &site.domain).await => Seen::Proxied,
        // Cloudflare hides where it sends visitors. A healthy answer is enough to show, see `hidden`.
        Some(_) if by_cloudflare && role == Some(DomainRole::Serve) => match ask().await {
            Ok(answer) if refuses(answer.status) => Seen::Refused,
            Ok(answer) if answer.is_up() => Seen::Proxied,
            _ => Seen::Elsewhere,
        },
        Some(_) => Seen::Elsewhere,
    };
    let path = match role {
        Some(DomainRole::Redirect) => "/",
        _ => site.health_path.as_str(),
    };
    let state = match &found {
        Some(found) if by_cloudflare && state == Seen::Elsewhere => {
            // All of them are Cloudflare's. Another lookup could say something else by now.
            let cloudflare: Vec<_> = found.wrong.iter().map(|record| record.address).collect();
            match goes_in_circles(&name, path, &cloudflare, found.value, first_answer).await {
                Some(true) => Seen::Circles,
                _ => state,
            }
        }
        _ => state,
    };
    let mut found = found.unwrap_or_else(|| dns::DnsStatus::new(&name, Vec::new(), server));
    if by_cloudflare && matches!(state, Seen::Elsewhere | Seen::Circles) {
        // These records are Cloudflare's own, and right. The one to look at is inside Cloudflare.
        found.wrong.clear();
        found.advice = Some(format!(
            "It goes through Cloudflare. Let its record there lead to {}.",
            found.value
        ));
    }
    DomainCheck {
        behind: match state {
            _ if by_cloudflare => Some(Behind::Cloudflare),
            Seen::Proxied => Some(Behind::Other),
            _ => None,
        },
        hidden: by_cloudflare && role.is_some() && matches!(state, Seen::Proxied | Seen::Refused),
        addresses: found.addresses,
        record_type: found.record_type,
        value: found.value,
        records: found.records,
        wrong: found.wrong,
        // A proxy's own addresses are right.
        advice: found.advice.filter(|_| state == Seen::Elsewhere),
        certificate: None,
        state,
        name,
    }
}

async fn redirects_to(http: &public_http::Resolver, name: &str, main: &str) -> bool {
    let until = Instant::now() + HTTPS;
    let answer = async {
        let url = Url::parse(&format!("https://{name}/")).ok()?;
        let host = http.resolve(&url).await.ok()?;
        let to = first_answer(host, url, until).await?.to?;
        Some(to.host_str()? == main)
    };
    timeout_at(until, answer).await.ok().flatten().unwrap_or(false)
}

/// Whether visitors come back to the same address again and again, and not because of the app. Three answers show
/// it. Through Cloudflare, the address redirects to itself. Port 80 of this server gives the same answer. And over
/// HTTPS this server does not. `ask` gets one answer from a host.
async fn goes_in_circles(
    name: &str,
    path: &str,
    cloudflare: &[IpAddr],
    server: IpAddr,
    ask: impl AsyncFn(public_http::PublicHost, Url, Instant) -> Option<Answer>,
) -> Option<bool> {
    let until = Instant::now() + HTTPS;
    let look = async {
        let secure = Url::parse(&format!("https://{name}{path}")).ok()?;
        let plain = Url::parse(&format!("http://{name}{path}")).ok()?;
        let through_cloudflare = public_http::PublicHost::at(name, cloudflare)?;
        let here = || public_http::PublicHost::at(name, &[server]);
        let around = ask(through_cloudflare, secure.clone(), until).await?;
        if around.to.as_ref() != Some(&secure) {
            return Some(false);
        }
        let (over_http, over_https) = tokio::join!(ask(here()?, plain, until), ask(here()?, secure.clone(), until));
        Some(over_http? == around && over_https?.to != Some(secure))
    };
    timeout_at(until, look).await.ok().flatten()
}

/// What a server says to one request.
#[derive(Debug, PartialEq, Eq)]
struct Answer {
    status: u16,
    /// Where it sends the visitor.
    to: Option<Url>,
}

impl Answer {
    /// With any other status a browser stays where it is, whatever `location` says.
    fn new(status: u16, location: Option<&str>, asked: &Url) -> Self {
        let to = location.filter(|_| matches!(status, 301 | 302 | 303 | 307 | 308));
        Self {
            status,
            to: to.and_then(|to| asked.join(to).ok()),
        }
    }
}

/// The answer of this host itself. Nobody follows a redirect.
async fn first_answer(host: public_http::PublicHost, url: Url, until: Instant) -> Option<Answer> {
    let response = host
        .pin(client::get(url.as_str()), until)
        .timeout(HTTPS)
        .configure_transport(|transport| transport.no_proxy().redirect(reqwest::redirect::Policy::none()))
        .stream()
        .await
        .ok()?;
    Some(Answer::new(
        response.status().as_u16(),
        response.header("location"),
        &url,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shop() -> Domains {
        Domains {
            main: "shop.example.com".into(),
            aliases: vec!["store.example.org".into()],
            redirects: vec!["old.example.com".into()],
            www_redirect: true,
        }
    }

    /// The HTTP client of the tests looks only at the URL, so here each address has its own answers.
    #[tokio::test]
    async fn circles_show_in_the_answers_of_cloudflare_and_of_the_server_itself() {
        let cloudflare: IpAddr = "104.16.0.9".parse().unwrap();
        let server: IpAddr = "203.0.113.7".parse().unwrap();
        let asked = std::sync::Mutex::new(Vec::new());
        let ask = async |host: public_http::PublicHost, url: Url, _: Instant| {
            let address = host.addresses().next().unwrap();
            asked.lock().unwrap().push((address, url.to_string()));
            let secure = "https://shop.example.com/up";
            // With "Flexible", Cloudflare hands on what port 80 says. Only the server's own HTTPS gives the page.
            let page = address == server && url.scheme() == "https";
            let (status, to) = if page { (200, None) } else { (301, Some(secure)) };
            Some(Answer::new(status, to, &url))
        };
        let seen = goes_in_circles("shop.example.com", "/up", &[cloudflare], server, ask).await;
        assert_eq!(seen, Some(true));
        let expected = [
            (cloudflare, "https://shop.example.com/up".to_owned()),
            (server, "http://shop.example.com/up".to_owned()),
            (server, "https://shop.example.com/up".to_owned()),
        ];
        assert_eq!(*asked.lock().unwrap(), expected);
    }

    #[test]
    fn the_old_main_domain_and_its_www_keep_working() {
        let mut domains = shop();
        domains.make_main("store.example.org", DomainRole::Redirect);
        assert_eq!(domains.main, "store.example.org");
        assert_eq!(domains.aliases, Vec::<String>::new());
        assert_eq!(
            domains.redirects,
            ["old.example.com", "www.shop.example.com", "shop.example.com"]
        );
        assert!(!domains.www_redirect);
    }

    #[test]
    fn www_and_the_bare_domain_change_places() {
        let mut domains = shop();
        domains.make_main("www.shop.example.com", DomainRole::Redirect);
        assert_eq!(domains.main, "www.shop.example.com");
        assert_eq!(domains.redirects, ["old.example.com", "shop.example.com"]);
        assert!(!domains.www_redirect);
    }

    #[test]
    fn going_back_leaves_every_name_with_its_role() {
        let before = shop();
        for role in [DomainRole::Redirect, DomainRole::Serve] {
            let mut domains = before.clone();
            domains.make_main("store.example.org", role);
            domains.make_main("shop.example.com", DomainRole::Serve);
            assert_eq!(domains.main, before.main);
            let sorted = |domains: &Domains| {
                let mut others = domains.others();
                others.sort_by(|a, b| a.0.cmp(&b.0));
                others
            };
            assert_eq!(sorted(&domains), sorted(&before));
            assert!(domains.www_redirect);
        }
    }

    #[test]
    fn a_name_has_one_role() {
        let mut domains = shop();
        domains.set("www.shop.example.com", DomainRole::Serve);
        assert!(!domains.www_redirect);
        assert_eq!(domains.role("www.shop.example.com"), Some(DomainRole::Serve));
        domains.set("store.example.org", DomainRole::Redirect);
        assert_eq!(domains.role("store.example.org"), Some(DomainRole::Redirect));
        assert_eq!(domains.aliases, ["www.shop.example.com"]);
        domains.remove("www.shop.example.com");
        assert_eq!(domains.role("www.shop.example.com"), None);
    }
}
