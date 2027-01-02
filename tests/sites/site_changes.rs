//! Changing a site that exists: its domains and the main one, its branch and its health path.

use crate::support;

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};

use app::actions::{health, recovery};
use app::jobs::{ChangeMainDomain, DeployWorkflowRun, SetUpSite};
use app::models::{
    AuditLog, Deployment, DeploymentStatus, DomainChangeState, DomainRole, Release, Server, ServerTuning,
    ServerTuningSite, SetupStatus, Site, SiteDomainChange, SiteStatus, StatusPage, Team, TeamRole, TunedState,
    TuningDirection, User,
};
use app::services::dns::Resolver;
use app::services::github::GitHub;
use app::services::public_http;
use laravel::http::client;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use sokmo_engine::{FakeHealth, FakeHealthChecker, FakeResponse, FakeRunner};

pub const OLD: &str = "shop.example.com";
pub const NEW: &str = "shop.example.org";
pub const ELSEWHERE: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(198, 51, 100, 7));

/// Names lead to the server unless a test says otherwise. `None` is a DNS server that does not answer.
#[derive(Clone, Default)]
pub struct FakeDns {
    server: Arc<Mutex<Vec<IpAddr>>>,
    others: Arc<Mutex<HashMap<String, Option<Vec<IpAddr>>>>>,
}

impl FakeDns {
    pub fn says(&self, name: &str, answer: Option<Vec<IpAddr>>) {
        self.others.lock().unwrap().insert(name.to_owned(), answer);
    }
}

#[async_trait::async_trait]
impl Resolver for FakeDns {
    async fn addresses(&self, domain: &str) -> laravel::Result<Vec<IpAddr>> {
        match self.others.lock().unwrap().get(domain) {
            Some(answer) => answer
                .clone()
                .ok_or_else(|| laravel::Error::msg("the DNS server failed")),
            None => Ok(self.server.lock().unwrap().clone()),
        }
    }
}

pub struct Shop {
    pub owner: User,
    pub team: Team,
    pub site: Site,
    pub server: Server,
    pub dns: FakeDns,
    pub runner: FakeRunner,
    pub health: FakeHealthChecker,
}

/// A live site on a server with the agent. `answers` are what its addresses say, in order.
async fn shop(app: &Application, answers: Vec<FakeHealth>) -> laravel::Result<Shop> {
    Box::pin(shop_with_agent(app, answers, "0.13.0")).await
}

pub async fn shop_with_agent(app: &Application, answers: Vec<FakeHealth>, agent: &str) -> laravel::Result<Shop> {
    let (owner, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site {
        domain: OLD,
        name: "shop",
        setup_status: SetupStatus::Ok,
        database: "none",
        environment: format!("APP_KEY=kept\nAPP_URL=https://{OLD}\nCOLOR=green\n"),
    })
    .await?;
    let mut server = Server::find_or_fail(site.server_id).await?;
    let keys = app::services::ssh_keys::generate("sokmo@test")?;
    update!(server {
        ssh_user: "sokmo",
        agent_private_key: &keys.private_key
    })
    .await?;
    let health = FakeHealthChecker::new(answers);
    let runner = support::FakeRemote::new().with_health(health.clone()).install(app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout(format!("sokmo-agent {agent} protocol 1 configured")),
    );
    let dns = FakeDns::default();
    dns.server.lock().unwrap().push(server.ip_address);
    app.swap_as(Arc::new(dns.clone()) as Arc<dyn Resolver>);
    app.swap(public_http::Resolver::fake(vec![ELSEWHERE]));
    Ok(Shop {
        owner,
        team,
        site,
        server,
        dns,
        runner,
        health,
    })
}

fn up() -> Vec<FakeHealth> {
    vec![FakeHealth::Status(200)]
}

impl Shop {
    pub fn path(&self, rest: &str) -> String {
        format!("/sites/{}{rest}", self.site.public_id)
    }

    async fn add(&self, app: &Application, domain: &str, role: &str) -> TestResponse {
        app.post(self.path("/domains"))
            .acting_as(&self.owner)
            .json(json!({ "domain": domain, "role": role }))
            .await
    }

    pub async fn make_main(&self, app: &Application, domain: &str, old_role: &str, app_url: bool) -> TestResponse {
        app.put(self.path("/main-domain"))
            .acting_as(&self.owner)
            .json(json!({ "domain": domain, "old_role": old_role, "app_url": app_url }))
            .await
    }

    pub async fn with_names(&mut self, aliases: &[&str], redirects: &[&str]) -> laravel::Result<()> {
        let owned = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>();
        let (aliases, redirects) = (owned(aliases), owned(redirects));
        let site = &mut self.site;
        update!(site { aliases, redirects }).await?;
        Ok(())
    }

    pub async fn fresh(&self) -> laravel::Result<Site> {
        Site::find_or_fail(self.site.id).await
    }

    async fn change(&self) -> laravel::Result<SiteDomainChange> {
        SiteDomainChange::latest(self.site.id).await?.or_abort(404)
    }

    /// Runs the queued change.
    pub async fn run(&self, app: &Application) -> laravel::Result<SiteDomainChange> {
        let change = self.change().await?;
        app.job(ChangeMainDomain { change_id: change.id })
            .await
            .assert_succeeded();
        self.change().await
    }

    /// What `site apply` and the `.env` got, in order.
    pub fn sent(&self, key: &str) -> Vec<String> {
        self.runner
            .history()
            .iter()
            .filter(|command| command.key == key)
            .map(|command| String::from_utf8(command.stdin.clone().unwrap_or_default()).unwrap())
            .collect()
    }
}

#[laravel::test]
async fn a_domain_is_added_changed_and_removed(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let shop = shop(&app, up()).await?;

    shop.add(&app, "Shop.Example.org", "redirect").await.assert_redirect();
    let site = shop.fresh().await?;
    assert_eq!(site.redirects.0, [NEW]);
    assert_eq!(site.hostnames(), [OLD, NEW]);
    queue.assert_pushed_times::<SetUpSite>(1);
    app.job(SetUpSite { site_id: site.id }).await.assert_succeeded();
    assert!(shop.sent("site.apply")[0].contains(&format!(r#""redirects":["{NEW}"]"#)));

    shop.add(&app, NEW, "serve").await.assert_invalid(&["domain"]);
    app.put(shop.path(&format!("/domains/{NEW}")))
        .acting_as(&shop.owner)
        .json(json!({ "role": "serve" }))
        .await
        .assert_redirect();
    let site = shop.fresh().await?;
    assert_eq!(
        (site.aliases.0.as_slice(), site.redirects.len()),
        (&[NEW.to_owned()][..], 0)
    );

    app.delete(shop.path(&format!("/domains/{NEW}")))
        .acting_as(&shop.owner)
        .await
        .assert_redirect();
    assert_eq!(shop.fresh().await?.hostnames(), [OLD]);
    for (name, status) in [(NEW, 404), ("nothing.example.org", 404)] {
        app.delete(shop.path(&format!("/domains/{name}")))
            .acting_as(&shop.owner)
            .await
            .assert_status(status);
    }
    app.delete(shop.path(&format!("/domains/{OLD}")))
        .acting_as(&shop.owner)
        .json(json!({}))
        .await
        .assert_invalid(&["domain"]);
    for action in ["site.domain.add", "site.domain.update", "site.domain.remove"] {
        assert_eq!(AuditLog::query().filter(AuditLog::action.eq(action)).count().await?, 1);
    }
    Ok(())
}

#[laravel::test]
async fn the_www_redirect_is_one_of_the_domains(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = shop(&app, up()).await?;
    let site = &mut shop.site;
    update!(site { www_redirect: true }).await?;
    let www = format!("www.{OLD}");

    app.get(shop.path("/settings"))
        .acting_as(&shop.owner)
        .await
        .assert_inertia()
        .equals("domains.others.0.name", www.clone())
        .equals("domains.others.0.role", "redirect")
        .equals("domains.app_url", "main");
    app.delete(shop.path(&format!("/domains/{www}")))
        .acting_as(&shop.owner)
        .await
        .assert_redirect();
    assert!(!shop.fresh().await?.www_redirect);

    // Added again, it is the same setting, so an older agent knows it too.
    shop.add(&app, &www, "redirect").await.assert_redirect();
    let site = shop.fresh().await?;
    assert!(site.www_redirect && site.redirects.is_empty());
    Ok(())
}

/// After a change of `DATABASE_URL` that was cut off, the app may use the new database.
#[laravel::test]
async fn a_new_main_domain_keeps_the_database_that_the_app_may_use(app: Application) -> laravel::Result<()> {
    const NEW_URL: &str = "postgres://shop:other@db.example.com/shop";
    let _queue = queue::fake();
    let mut shop = shop(&app, up()).await?;
    shop.with_names(&[NEW], &[]).await?;
    let site = &mut shop.site;
    update!(site {
        pending_database_url: Some(NEW_URL),
        database_switch_open: true
    })
    .await?;
    shop.make_main(&app, NEW, "serve", true).await.assert_redirect();
    shop.run(&app).await?;
    let sent = shop.sent("site.env");
    assert!(
        !sent.is_empty() && sent.iter().all(|text| text.contains(NEW_URL)),
        "{sent:?}"
    );
    Ok(())
}

#[laravel::test]
async fn a_name_of_somebody_else_is_refused(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let shop = shop(&app, up()).await?;
    let mut neighbour = Site::factory()
        .recycle(&shop.team)
        .state(|site, _| site.domain("other.example.com"))
        .create()
        .await?;
    update!(neighbour {
        redirects: vec!["old.example.net".to_owned()]
    })
    .await?;
    let (_, strangers) = support::owner().await?;
    Site::factory()
        .recycle(&strangers)
        .for_(Site::server, &shop.server)
        .state(|site, _| site.domain("stranger.example.com"))
        .create()
        .await?;
    create!(StatusPage {
        team_id: strangers.id,
        name: "Acme",
        slug: "acme",
        published: true,
        domain: Some("status.example.com"),
        domain_set_at: laravel::now().timestamp(),
    })
    .await?;

    for name in [
        "other.example.com",
        "old.example.net",
        "stranger.example.com",
        "status.example.com",
    ] {
        shop.add(&app, name, "redirect")
            .await
            .assert_invalid_messages(&[("domain", "This domain is already in use.")]);
    }
    for name in [OLD, "*.example.org", "example.org/path", ""] {
        shop.add(&app, name, "serve").await.assert_invalid(&["domain"]);
    }
    assert_eq!(shop.fresh().await?.hostnames(), [OLD]);
    queue.assert_nothing_pushed();
    Ok(())
}

#[laravel::test]
async fn two_people_cannot_both_get_a_name(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app, up()).await?;
    let neighbour = Site::factory().recycle(&shop.team).create().await?;
    let add = async |site: &Site| {
        app.post(format!("/sites/{}/domains", site.public_id))
            .acting_as(&shop.owner)
            .json(json!({ "domain": NEW, "role": "serve" }))
            .await
            .status()
    };
    let (one, two) = tokio::join!(Box::pin(add(&shop.site)), Box::pin(add(&neighbour)));
    assert_ne!(one, two);
    let holders = Site::query().get().await?;
    let holders = holders.iter().filter(|site| site.hostnames().contains(&NEW.to_owned()));
    assert_eq!(holders.count(), 1);
    Ok(())
}

#[laravel::test]
async fn only_managers_of_the_team_change_a_site(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let shop = shop(&app, up()).await?;
    let (stranger, _) = support::owner().await?;
    let deployer = User::factory()
        .with_role(TeamRole::Deployer)
        .recycle(&shop.team)
        .create()
        .await?;
    let everything = || {
        [
            app.get(shop.path("/domains")),
            app.post(shop.path("/domains"))
                .json(json!({ "domain": NEW, "role": "serve" })),
            app.put(shop.path(&format!("/domains/{NEW}")))
                .json(json!({ "role": "serve" })),
            app.delete(shop.path(&format!("/domains/{NEW}"))),
            app.put(shop.path("/main-domain"))
                .json(json!({ "domain": NEW, "old_role": "serve" })),
            app.delete(shop.path("/main-domain")),
            app.get(shop.path("/branch")),
            app.put(shop.path("/branch")).json(json!({ "branch": "next" })),
            app.put(shop.path("/health-path")).json(json!({ "health_path": "/ok" })),
            app.put(shop.path("/arrival")).json(json!({ "how": "cloudflare" })),
        ]
    };
    // Somebody outside the team does not even learn that the site exists.
    for (user, status) in [(&stranger, 404), (&deployer, 403)] {
        for request in everything() {
            request.acting_as(user).await.assert_status(status);
        }
    }
    assert_eq!(shop.fresh().await?.updated_at, shop.site.updated_at);
    queue.assert_nothing_pushed();
    Ok(())
}

#[laravel::test]
async fn a_busy_site_keeps_its_domains(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let mut shop = shop(&app, up()).await?;
    shop.with_names(&[NEW], &[]).await?;
    let release = Release::query().first_or_fail().await?;
    let mut deployment = Deployment::factory()
        .recycle(&shop.team)
        .recycle(&shop.site)
        .recycle(&release)
        .create()
        .await?;
    update!(deployment {
        status: DeploymentStatus::Running
    })
    .await?;
    shop.add(&app, "more.example.org", "serve")
        .await
        .assert_invalid(&["domain"]);
    shop.make_main(&app, NEW, "redirect", true)
        .await
        .assert_invalid(&["domain"]);
    queue.assert_nothing_pushed();
    Ok(())
}

#[laravel::test]
async fn a_site_has_at_most_twenty_other_domains(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = shop(&app, up()).await?;
    let names: Vec<String> = (0..20).map(|n| format!("n{n}.example.org")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    shop.with_names(&names[..12], &names[12..]).await?;
    shop.add(&app, NEW, "redirect").await.assert_invalid(&["domain"]);
    Ok(())
}

#[laravel::test]
async fn each_domain_says_what_a_visitor_meets(app: Application) -> laravel::Result<()> {
    let mut shop = shop(&app, up()).await?;
    let names = ["none.example.org", "far.example.org", "silent.example.org"];
    shop.with_names(&names, &["proxy.example.org", "stray.example.org"])
        .await?;
    shop.dns.says(names[0], Some(vec![]));
    shop.dns.says(names[1], Some(vec![ELSEWHERE]));
    shop.dns.says(names[2], None);
    for name in ["proxy.example.org", "stray.example.org"] {
        shop.dns.says(name, Some(vec![ELSEWHERE]));
    }
    let _http = client::fake()
        .with(
            "proxy.example.org/*",
            client::response()
                .status(301)
                .header("location", "https://shop.example.com/"),
        )
        .with(
            "stray.example.org/*",
            client::response()
                .status(301)
                .header("location", "https://parked.example.net/"),
        );

    let answer = app.get(shop.path("/domains")).acting_as(&shop.owner).await;
    let seen = answer.assert_ok().json();
    let seen = seen.as_array().unwrap();
    let states: Vec<_> = seen
        .iter()
        .map(|check| (check["name"].as_str().unwrap(), check["state"].as_str().unwrap()))
        .collect();
    assert_eq!(
        states,
        [
            (OLD, "live"),
            (names[0], "waiting"),
            (names[1], "elsewhere"),
            (names[2], "unknown"),
            ("proxy.example.org", "proxied"),
            ("stray.example.org", "elsewhere"),
        ]
    );
    assert_eq!(seen[1]["record_type"], "A");
    assert_eq!(seen[1]["value"], json!(shop.server.ip_address));
    assert_eq!(seen[2]["addresses"], json!([ELSEWHERE]));
    assert_eq!(seen[2]["wrong"], json!([{ "record_type": "A", "address": ELSEWHERE }]));
    assert_eq!(
        seen[2]["advice"],
        format!(
            "The A record points to {ELSEWHERE}. Change it to {}.",
            shop.server.ip_address
        )
    );
    // The addresses of a proxy are right.
    assert_eq!(seen[4]["advice"], json!(null));

    // One name, as Check again asks for it. A name the site does not have is not looked up.
    for (name, count) in [(names[0], 1), ("other.example.net", 0)] {
        app.get(shop.path(&format!("/domains?name={name}")))
            .acting_as(&shop.owner)
            .await
            .assert_json_count(count);
    }
    Ok(())
}

#[laravel::test]
async fn both_addresses_of_a_server_are_right_and_an_old_record_is_named(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let mut shop = shop(&app, vec![FakeHealth::Status(200); 8]).await?;
    shop.with_names(&[NEW], &[]).await?;
    let v4 = shop.server.ip_address;
    let v6: IpAddr = "2001:db8::5".parse()?;
    let old: IpAddr = "2001:db8::9".parse()?;
    let server = &mut shop.server;
    update!(server {
        second_ip_address: Some(v6),
        second_ip_answers: Some(true)
    })
    .await?;
    let look = async || {
        let answer = app
            .get(shop.path(&format!("/domains?name={NEW}")))
            .acting_as(&shop.owner)
            .await;
        answer.assert_ok().json()[0].clone()
    };

    for found in [vec![v4], vec![v6], vec![v4, v6]] {
        shop.dns.says(NEW, Some(found.clone()));
        let seen = look().await;
        assert_eq!(seen["state"], "live", "{found:?}");
        assert_eq!(seen["wrong"], json!([]));
        assert_eq!(
            seen["records"],
            json!([
                { "record_type": "A", "value": v4, "optional": false, "found": found.contains(&v4) },
                { "record_type": "AAAA", "value": v6, "optional": true, "found": found.contains(&v6) },
            ])
        );
    }

    shop.dns.says(NEW, Some(vec![v4, old]));
    let advice = "The AAAA record points to 2001:db8::9. Change it to 2001:db8::5 or remove it.";
    let seen = look().await;
    assert_eq!((&seen["state"], &seen["advice"]), (&json!("elsewhere"), &json!(advice)));
    // The main domain is refused with the same words.
    shop.make_main(&app, NEW, "redirect", true)
        .await
        .assert_invalid_messages(&[("domain", advice)]);
    queue.assert_nothing_pushed();

    // An IPv6 address that does not answer is right in a record, but nobody is told to add it.
    for answers in [Some(false), None] {
        let mut server = Server::find_or_fail(shop.server.id).await?;
        update!(server {
            second_ip_answers: answers
        })
        .await?;
        shop.dns.says(NEW, Some(vec![v4, v6]));
        let seen = look().await;
        assert_eq!(seen["state"], "live");
        assert_eq!(seen["records"].as_array().unwrap().len(), 1);
        shop.dns.says(NEW, Some(vec![v4, old]));
        assert_eq!(
            look().await["advice"],
            "The AAAA record points to 2001:db8::9. Remove it."
        );
    }
    Ok(())
}

#[laravel::test]
async fn https_that_does_not_answer_and_an_app_that_refuses_are_told_apart(app: Application) -> laravel::Result<()> {
    let mut shop = shop(
        &app,
        vec![
            FakeHealth::Error("no certificate".into()),
            FakeHealth::Status(400),
            FakeHealth::Status(503),
        ],
    )
    .await?;
    shop.with_names(&[NEW], &[]).await?;
    for state in ["certificate", "refused", "live"] {
        app.get(shop.path(&format!("/domains?name={NEW}")))
            .acting_as(&shop.owner)
            .await
            .assert_json_path("0.state", state);
    }
    Ok(())
}

#[laravel::test]
async fn changing_the_host_keeps_the_rest_of_app_url(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = shop(&app, up()).await?;
    shop.with_names(&["new.example.com"], &[]).await?;
    update!(shop.site {
        domain: "old.example.com",
        environment: "APP_KEY=kept\nBASE=shop\nAPP_URL=https://old.example.com/$BASE\n",
    })
    .await?;
    shop.make_main(&app, "new.example.com", "serve", true)
        .await
        .assert_redirect();
    assert_eq!(shop.run(&app).await?.state, DomainChangeState::Done);
    assert_eq!(
        shop.fresh().await?.environment.as_deref().map(String::as_str),
        Some("APP_KEY=kept\nBASE=shop\nAPP_URL=https://new.example.com/$BASE\n")
    );
    Ok(())
}

/// The new `APP_URL` restarts the app, and its database may have an address that did not work.
#[laravel::test]
async fn app_url_waits_until_the_old_database_address_is_back(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = shop(&app, up()).await?;
    shop.with_names(&[NEW], &[]).await?;
    let run = create!(ServerTuning {
        server_id: shop.server.id,
        direction: TuningDirection::Use,
        actor: "Dana",
    })
    .await?;
    create!(ServerTuningSite {
        tuning_id: run.id,
        site_id: Some(shop.site.id),
        name: &shop.site.name,
        state: TunedState::Undoing,
    })
    .await?;
    shop.make_main(&app, NEW, "serve", true)
        .await
        .assert_invalid(&["domain"]);
    // Without it, no line of the environment changes.
    shop.make_main(&app, NEW, "serve", false).await.assert_redirect();
    Ok(())
}

#[laravel::test]
async fn the_main_domain_changes_only_after_the_new_one_answered(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let mut shop = shop(&app, up()).await?;
    shop.with_names(&[], &[NEW]).await?;
    let site = &mut shop.site;
    update!(site { www_redirect: true }).await?;

    shop.make_main(&app, NEW, "redirect", true).await.assert_redirect();
    queue.assert_pushed_times::<ChangeMainDomain>(1);
    assert_eq!(shop.fresh().await?.domain, OLD);
    shop.add(&app, "more.example.org", "serve")
        .await
        .assert_invalid(&["domain"]);

    let change = shop.run(&app).await?;
    assert_eq!(change.state, DomainChangeState::Done);
    let site = shop.fresh().await?;
    assert_eq!(site.domain, NEW);
    assert_eq!(site.redirects.0, [format!("www.{OLD}"), OLD.to_owned()]);
    assert!(!site.www_redirect);
    assert_eq!(site.slug, shop.site.slug);
    assert_eq!(site.setup_status, SetupStatus::Ok);
    let environment = format!("APP_KEY=kept\nAPP_URL=https://{NEW}\nCOLOR=green\n");
    assert_eq!(site.environment.as_deref(), Some(&environment));

    // The restart in `apply` has to find the new file.
    assert_eq!(
        shop.runner.keys(),
        [
            "site.app_key",
            "agent.version",
            "site.app_key",
            "site.env",
            "site.apply"
        ]
    );
    assert_eq!(shop.sent("site.env"), [environment]);
    assert!(shop.sent("site.apply")[0].contains(&format!(r#""domain":"{NEW}""#)));
    assert_eq!(shop.health.requests().last().unwrap(), &format!("https://{NEW}/up"));
    Ok(())
}

#[laravel::test]
async fn undo_gives_every_name_its_old_role(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = shop(&app, up()).await?;
    shop.with_names(&[NEW], &[]).await?;
    shop.make_main(&app, NEW, "redirect", true).await.assert_redirect();
    shop.run(&app).await?;
    let page = app.get(shop.path("/settings")).acting_as(&shop.owner).await;
    page.assert_inertia()
        .equals("domains.change.can_undo", true)
        .equals("domains.change.from", OLD);

    app.delete(shop.path("/main-domain"))
        .acting_as(&shop.owner)
        .json(json!({}))
        .await
        .assert_redirect();
    assert_eq!(shop.run(&app).await?.state, DomainChangeState::Done);
    let site = shop.fresh().await?;
    assert_eq!(
        (site.domain.as_str(), site.aliases.0.as_slice()),
        (OLD, &[NEW.to_owned()][..])
    );
    assert!(site.redirects.is_empty());
    assert!(
        site.environment
            .as_deref()
            .unwrap()
            .contains(&format!("APP_URL=https://{OLD}\n"))
    );

    app.delete(shop.path("/main-domain"))
        .acting_as(&shop.owner)
        .json(json!({}))
        .await
        .assert_invalid(&["domain"]);
    Ok(())
}

#[laravel::test]
async fn a_new_domain_that_fails_puts_the_server_back(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    // The look before the change, then the app that refuses the new name.
    let mut shop = shop(&app, vec![FakeHealth::Status(400)]).await?;
    shop.with_names(&[NEW], &[]).await?;
    shop.make_main(&app, NEW, "redirect", false).await.assert_redirect();
    let change = shop.run(&app).await?;
    assert_eq!(change.state, DomainChangeState::Failed);
    let reason = change.error.unwrap();
    assert!(reason.contains("HTTP 400") && reason.contains("APP_URL"), "{reason}");

    let site = shop.fresh().await?;
    assert_eq!(
        (site.domain.as_str(), site.aliases.0.as_slice()),
        (OLD, &[NEW.to_owned()][..])
    );
    assert_eq!(site.setup_status, SetupStatus::Ok);
    let applied = shop.sent("site.apply");
    assert_eq!(applied.len(), 2);
    assert!(applied[0].contains(&format!(r#""domain":"{NEW}""#)));
    assert!(applied[1].contains(&format!(r#""domain":"{OLD}""#)));
    Ok(())
}

#[laravel::test]
async fn a_server_that_cannot_go_back_asks_for_a_new_setup(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = shop(&app, up()).await?;
    shop.with_names(&[NEW], &[]).await?;
    shop.make_main(&app, NEW, "serve", true).await.assert_redirect();
    shop.runner
        .on_key("site.apply", FakeResponse::exit(1).stderr("Caddy refused the file"));
    assert_eq!(shop.run(&app).await?.state, DomainChangeState::Failed);
    let site = shop.fresh().await?;
    assert_eq!((site.domain.as_str(), site.setup_status), (OLD, SetupStatus::Failed));
    let error = site.setup_error.unwrap();
    let both = "Caddy refused the file. Sokmo could not put the old configuration back: ";
    assert!(error.contains(both), "{error}");
    assert!(site.environment.as_deref().unwrap().contains(OLD));
    Ok(())
}

#[laravel::test]
async fn a_domain_that_does_not_lead_here_cannot_be_the_main_one(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let mut shop = shop(&app, vec![FakeHealth::Error("no certificate".into())]).await?;
    shop.with_names(&["none.example.org", "far.example.org", NEW], &[])
        .await?;
    shop.dns.says("none.example.org", Some(vec![]));
    shop.dns.says("far.example.org", Some(vec![ELSEWHERE]));
    for (name, reason) in [
        ("none.example.org", "no DNS record"),
        ("far.example.org", "does not lead to this server"),
        (NEW, "over HTTPS"),
        ("unknown.example.org", "Add this domain"),
        (OLD, "already"),
    ] {
        shop.make_main(&app, name, "redirect", true)
            .await
            .assert_invalid_messages(&[("domain", reason)]);
    }
    queue.assert_nothing_pushed();
    assert_eq!(SiteDomainChange::query().count().await?, 0);
    Ok(())
}

#[laravel::test]
async fn a_deploy_that_started_first_wins(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = shop(&app, up()).await?;
    shop.with_names(&[NEW], &[]).await?;
    shop.make_main(&app, NEW, "redirect", true).await.assert_redirect();
    let release = Release::query().first_or_fail().await?;
    let mut deployment = Deployment::factory()
        .recycle(&shop.team)
        .recycle(&shop.site)
        .recycle(&release)
        .create()
        .await?;
    update!(deployment {
        status: DeploymentStatus::Queued
    })
    .await?;
    assert_eq!(shop.run(&app).await?.state, DomainChangeState::Failed);
    assert!(shop.runner.keys().is_empty());
    assert_eq!(shop.fresh().await?.setup_status, SetupStatus::Ok);
    Ok(())
}

#[laravel::test]
async fn a_server_without_the_agent_or_with_an_old_one_keeps_the_domain(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = shop_with_agent(&app, up(), "0.12.0").await?;
    shop.with_names(&[NEW], &[]).await?;
    shop.make_main(&app, NEW, "redirect", true).await.assert_redirect();
    let change = shop.run(&app).await?;
    assert!(change.error.unwrap().contains("sokmo-agent 0.13.0 or later"));
    assert!(!shop.runner.keys().contains(&"site.apply".into()));
    assert_eq!(shop.fresh().await?.domain, OLD);

    let server = &mut shop.server;
    update!(server { ssh_user: "root" }).await?;
    shop.make_main(&app, NEW, "redirect", true)
        .await
        .assert_invalid_messages(&[("domain", "Switch the server to the Sokmo agent")]);
    Ok(())
}

#[laravel::test]
async fn nobody_judges_a_site_between_two_domains(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = shop(&app, vec![FakeHealth::Status(200), FakeHealth::Status(400)]).await?;
    shop.with_names(&[NEW], &[]).await?;
    shop.make_main(&app, NEW, "redirect", true).await.assert_redirect();
    let mut change = shop.change().await?;
    update!(change {
        state: DomainChangeState::Running
    })
    .await?;
    health::check_all(&shop.health).await?;
    assert_eq!(shop.fresh().await?.status, SiteStatus::Up);
    update!(change {
        state: DomainChangeState::Done
    })
    .await?;
    health::check_all(&shop.health).await?;
    assert_eq!(shop.fresh().await?.status, SiteStatus::Down);
    Ok(())
}

#[laravel::test]
async fn a_lost_change_does_not_block_the_site(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app, up()).await?;
    let change = create!(SiteDomainChange {
        site_id: shop.site.id,
        from_domain: OLD,
        to_domain: NEW,
        old_role: DomainRole::Serve,
        new_role: DomainRole::Serve,
        state: DomainChangeState::Queued,
    })
    .await?;
    assert!(change.unfinished());
    app.travel(1.hour());
    shop.add(&app, NEW, "serve").await.assert_redirect();
    Ok(())
}

#[laravel::test]
async fn a_change_that_the_page_calls_failed_does_not_happen_later(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = shop(&app, up()).await?;
    shop.with_names(&[NEW], &[]).await?;
    for by_the_worker in [true, false] {
        shop.make_main(&app, NEW, "redirect", true).await.assert_redirect();
        app.travel(46.minutes());
        let page = app.get(shop.path("/settings")).acting_as(&shop.owner).await;
        let shown = page.assert_inertia().prop("domains.change").cloned().unwrap();
        assert_eq!(shown["state"], "failed");
        let reason = shown["error"].as_str().unwrap_or_default().to_owned();
        assert!(reason.contains("waited too long"), "{shown}");

        // The queue comes to it at last, or never.
        if by_the_worker {
            shop.run(&app).await?;
        } else {
            Box::pin(recovery::recover_lost_runs()).await?;
        }
        let change = shop.change().await?;
        assert_eq!((change.state, change.error), (DomainChangeState::Failed, Some(reason)));
        assert!(shop.runner.keys().is_empty(), "{:?}", shop.runner.keys());
        let site = shop.fresh().await?;
        assert_eq!((site.domain.as_str(), site.setup_status), (OLD, SetupStatus::Ok));
    }
    let told = AuditLog::query().filter(AuditLog::action.eq("site.main_domain") & AuditLog::result.eq("failed"));
    assert_eq!(told.count().await?, 2);
    Ok(())
}

#[laravel::test]
async fn the_diary_finds_a_site_by_the_domain_it_had(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let mut shop = shop(&app, up()).await?;
    AuditLog::user(&shop.owner, "site.setup", OLD, "succeeded", None).await?;
    shop.with_names(&[NEW], &[]).await?;
    shop.make_main(&app, NEW, "redirect", true).await.assert_redirect();
    shop.run(&app).await?;
    let page = app.get("/audit?q=shop").acting_as(&shop.owner).await;
    let entries = page.assert_inertia().prop("entries").cloned().unwrap();
    let entries = entries.as_array().unwrap();
    assert_eq!(entries.len(), 3);
    for entry in entries {
        assert_eq!(entry["target_id"], json!(shop.site.public_id), "{entry}");
    }
    assert_eq!(
        (&entries[0]["meta"]["from"], &entries[0]["meta"]["to"]),
        (&json!(OLD), &json!(NEW))
    );
    Ok(())
}

#[laravel::test]
async fn a_new_branch_counts_from_the_next_build(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let shop = shop(&app, up()).await?;
    support::github_app(&shop.team).await?;
    let live = shop.site.current_release_id;
    let release = |branch: &'static str| {
        Release::factory()
            .for_(Release::site, &shop.site)
            .state(move |release, _| release.branch(Some(branch)))
            .create()
    };
    let old = release("main").await?;

    app.put(shop.path("/branch"))
        .acting_as(&shop.owner)
        .json(json!({ "branch": "next" }))
        .await
        .assert_redirect();
    let site = shop.fresh().await?;
    assert_eq!((site.branch.as_str(), site.current_release_id), ("next", live));

    // A build of the old branch that waited for its turn is not deployed any more.
    let http = Arc::new(sokmo_github::FakeHttpClient::new());
    app.swap(GitHub::fake(Arc::clone(&http)));
    app.job(DeployWorkflowRun {
        site_id: site.id,
        sha: old.sha.clone(),
        run_id: 555,
        run_attempt: Some(1),
        started_at: None,
        received_at: None,
        installation_id: 77,
        message: "Build on main".to_owned(),
        branch: Some("main".to_owned()),
        found: None,
    })
    .await
    .assert_succeeded();
    assert_eq!(Deployment::query().count().await?, 0);
    assert_eq!(
        AuditLog::query().filter(AuditLog::result.eq("skipped")).count().await?,
        1
    );

    let new = release("next").await?;
    let target = app::actions::deployments::deploy_target(&site).await?.or_abort(404)?;
    assert_eq!(target.id, new.id);
    for bad in ["", "two words", "a;b"] {
        app.put(shop.path("/branch"))
            .acting_as(&shop.owner)
            .json(json!({ "branch": bad }))
            .await
            .assert_invalid(&["branch"]);
    }
    Ok(())
}

#[laravel::test]
async fn a_health_path_is_tried_before_it_is_saved(app: Application) -> laravel::Result<()> {
    let shop = shop(
        &app,
        vec![
            FakeHealth::Status(404),
            FakeHealth::Error("timeout".into()),
            FakeHealth::Status(200),
        ],
    )
    .await?;
    let save = async |path: &str, anyway: bool| {
        app.put(shop.path("/health-path"))
            .acting_as(&shop.owner)
            .json(json!({ "health_path": path, "anyway": anyway }))
            .await
    };
    save("/healthz", false)
        .await
        .assert_invalid_messages(&[("unanswered", "/healthz answered HTTP 404, not 200.")]);
    save("/healthz", false)
        .await
        .assert_invalid_messages(&[("unanswered", "/healthz did not answer.")]);
    assert_eq!(shop.fresh().await?.health_path, "/up");
    save("/healthz", false).await.assert_redirect();
    assert_eq!(shop.fresh().await?.health_path, "/healthz");
    assert_eq!(
        shop.health.requests().last().unwrap(),
        &format!("https://{OLD}/healthz")
    );

    let asked = shop.health.requests().len();
    save("/later", true).await.assert_redirect();
    assert_eq!(shop.fresh().await?.health_path, "/later");
    for bad in ["up", "/a b", "/../up", ""] {
        save(bad, true).await.assert_invalid(&["health_path"]);
    }
    save("/../up", true)
        .await
        .assert_invalid_messages(&[("health_path", "Leave out the “..” and enter the whole path, like /up.")]);
    assert_eq!(shop.health.requests().len(), asked);
    Ok(())
}
