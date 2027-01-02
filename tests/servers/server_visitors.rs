//! What visitors get who come to a server and to none of its sites: who may change it, what the server
//! is sent, and what happens when a site that answers is removed.

use crate::support;

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;

use app::actions::server_visitors;
use app::jobs::{ProvisionServer, RemoveSite, ServerUpkeep};
use app::models::{
    AccessToken, AuditLog, Membership, Server, ServerRole, SetupStatus, Site, Team, TeamRole, TokenScope, User,
    VisitorAnswer, VisitorChoice, VisitorQuestion,
};
use app::services::dns::Resolver;
use app::services::remote::Remote;
use app::services::ssh_keys;
use base64ct::{Base64, Encoding};
use laravel::http::client::Attachment;
use laravel::model::{create, joined, update};
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;
use sokmo_engine::visitors::{Answer, Visitors};
use sokmo_engine::{FakeResponse, FakeRunner, RemoteCommand, Runner, RunnerError, RunningCommand};

const HERE: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(203, 0, 113, 10));
const ELSEWHERE: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(198, 51, 100, 7));

/// The last removal, as a worker reads it from the queue.
fn from_queue(queue: &queue::QueueFake) -> laravel::Result<RemoveSite> {
    let pushed = queue.pushed::<RemoveSite>().pop().unwrap();
    Ok(RemoveSite {
        site_id: pushed.site_id,
        removal_id: pushed.removal_id,
        instead: serde_json::from_value(serde_json::to_value(&pushed.instead)?)?,
    })
}

/// Names that a test does not mention lead elsewhere.
struct FakeDns(HashMap<&'static str, Vec<IpAddr>>);

#[async_trait::async_trait]
impl Resolver for FakeDns {
    async fn addresses(&self, domain: &str) -> laravel::Result<Vec<IpAddr>> {
        Ok(self.0.get(domain).cloned().unwrap_or_else(|| vec![ELSEWHERE]))
    }
}

struct Shop {
    app: Application,
    owner: User,
    team: Team,
    server: Server,
    runner: FakeRunner,
}

impl Shop {
    async fn new(app: Application, agent: &str) -> laravel::Result<Self> {
        let runner = support::FakeRemote::new().install(&app);
        let names = HashMap::from([("here.example.com", vec![HERE]), ("nowhere.example.com", Vec::new())]);
        app.swap_as(Arc::new(FakeDns(names)) as Arc<dyn Resolver>);
        let (owner, team) = support::owner().await?;
        let mut server = Server::factory()
            .recycle(&team)
            .create()
            .name("sg-prod-1")
            .role(ServerRole::AppDatabase)
            .ip_address(HERE)
            .await?;
        update!(server {
            host_key: "ssh-ed25519 AAAAexample",
            host_key_fingerprint: "SHA256:example",
            ssh_user: "sokmo",
            agent_private_key: ssh_keys::generate("sokmo@test")?.private_key,
            agent_version: agent,
        })
        .await?;
        Ok(Self {
            app,
            owner,
            team,
            server,
            runner,
        })
    }

    async fn site(&self, domain: &str) -> laravel::Result<Site> {
        let mut site = Site::factory()
            .recycle(&self.team)
            .recycle(&self.server)
            .create()
            .await?;
        update!(site {
            domain,
            setup_status: SetupStatus::Ok
        })
        .await?;
        Ok(site)
    }

    async fn put(&self, user: &User, body: Value) -> TestResponse {
        self.app
            .put(format!("/servers/{}/visitors", self.server.public_id))
            .acting_as(user)
            .json(body)
            .await
    }

    /// The reason beside one field.
    async fn refusal(&self, body: Value, field: &str) -> String {
        let response = self.put(&self.owner, body).await;
        response.assert_status(422);
        let errors = response.json();
        errors["errors"][field][0].as_str().unwrap_or_default().to_owned()
    }

    fn sent(&self) -> Vec<Visitors> {
        let history = self.runner.history();
        let applied = history.iter().filter(|command| command.key == "visitors.apply");
        applied
            .map(|command| serde_json::from_slice(command.stdin.as_deref().unwrap_or_default()).unwrap())
            .collect()
    }

    async fn answers(&self) -> laravel::Result<Vec<VisitorAnswer>> {
        VisitorAnswer::on(self.server.id).await
    }

    async fn upkeep(&self) {
        self.runner.forget_answers().on_key(
            "agent.version",
            FakeResponse::ok().stdout("sokmo-agent 0.15.0 protocol 1 configured"),
        );
        self.app
            .job(ServerUpkeep {
                server_id: self.server.id,
            })
            .await
            .assert_succeeded();
    }

    async fn card(&self) -> TestResponse {
        self.app
            .get(format!("/servers/{}/settings", self.server.public_id))
            .acting_as(&self.owner)
            .await
    }
}

#[laravel::test]
async fn a_server_of_today_keeps_its_answers_until_somebody_changes_them(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(app, "0.15.0").await?;
    let page = shop.card().await;
    page.assert_inertia()
        .equals("visitors.address", Value::Null)
        .equals("visitors.domain", Value::Null)
        .missing("visitors.agent_needed");
    shop.app
        .job(ServerUpkeep {
            server_id: shop.server.id,
        })
        .await
        .assert_succeeded();
    assert!(shop.sent().is_empty());

    // One question changes, and the other one stays as it is on the server too.
    shop.put(&shop.owner, json!({ "domain": { "answer": "page" } }))
        .await
        .assert_redirect_to(format!("/servers/{}/settings", shop.server.public_id));
    let sent = shop.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        (&sent[0].address, &sent[0].domain),
        (&None, &Some(Answer::Page { own: None }))
    );
    let page = shop.card().await;
    page.assert_inertia()
        .equals("visitors.address", Value::Null)
        .equals("visitors.domain.answer", "page");
    Ok(())
}

#[laravel::test]
async fn both_answers_reach_the_server_and_the_audit_log(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(app, "0.15.0").await?;
    let site = shop.site("shop.example.com").await?;
    let answers = json!({
        "address": { "answer": "site", "site": site.public_id },
        "domain": { "answer": "send", "to": "www.example.com/{host}" },
    });
    shop.put(&shop.owner, answers).await.assert_redirect();
    let sent = shop.sent().remove(0);
    assert_eq!(sent.address, Some(Answer::Site { id: site.id }));
    assert!(matches!(&sent.domain, Some(Answer::Send { to }) if to == "https://www.example.com/%7Bhost%7D"));

    let page = shop.card().await;
    page.assert_inertia()
        .equals("visitors.address.answer", "site")
        .equals("visitors.address.site", site.public_id.to_string())
        .equals("visitors.domain.to", "https://www.example.com/%7Bhost%7D")
        .has_count("visitors.sites", 1);
    let log = AuditLog::first_where(AuditLog::action.eq("server.visitors"))
        .await?
        .or_abort(404)?;
    assert_eq!((log.target.as_str(), log.result.as_str()), ("sg-prod-1", "succeeded"));
    assert_eq!(log.meta.unwrap()["address"]["to"], "shop.example.com");

    // The site's own page and the lists carry the mark.
    let page = shop
        .app
        .get(format!("/sites/{}", site.public_id))
        .acting_as(&shop.owner)
        .await;
    page.assert_inertia().equals("site.default_for", json!(["address"]));
    let list = shop.app.get("/sites").acting_as(&shop.owner).await;
    list.assert_inertia().equals("sites.0.default_site", true);
    Ok(())
}

#[laravel::test]
async fn an_answer_that_cannot_work_is_refused_beside_its_field(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(app, "0.15.0").await?;
    let site = shop.site("shop.example.com").await?;
    let elsewhere = Site::factory().recycle(&shop.team).create().await?;
    let mut unready = shop.site("new.example.com").await?;
    update!(unready {
        setup_status: SetupStatus::Pending
    })
    .await?;

    let send = |to: &str| json!({ "domain": { "answer": "send", "to": to } });
    for (to, part) in [
        ("javascript:alert(1)", "Type a web address"),
        ("ftp://example.com", "Type a web address"),
        ("https://203.0.113.10", "not an IP address"),
        ("https://me:secret@example.com", "user name and password"),
        ("here.example.com", "round in circles"),
        ("nowhere.example.com", "leads nowhere"),
        ("", "Type a web address"),
    ] {
        let why = shop.refusal(send(to), "domain.to").await;
        assert!(why.contains(part), "{to}: {why}");
    }
    for id in [Some(elsewhere.public_id), Some(unready.public_id), None] {
        let why = shop
            .refusal(json!({ "address": { "answer": "site", "site": id } }), "address.site")
            .await;
        assert!(why.starts_with("Choose a site"), "{why}");
    }
    let page = |title: String, text: &str| json!({ "domain": { "answer": "page", "title": title, "text": text } });
    assert!(!shop.refusal(page("a".repeat(81), ""), "domain.title").await.is_empty());
    assert!(
        !shop
            .refusal(page(String::new(), "Only a text"), "domain.title")
            .await
            .is_empty()
    );
    assert!(
        !shop
            .refusal(page("Acme".into(), &"a".repeat(401)), "domain.text")
            .await
            .is_empty()
    );
    let nothing = shop.refusal(json!({}), "visitors").await;
    assert_eq!(nothing, "Choose an answer first.");
    assert!(shop.sent().is_empty());
    assert!(shop.answers().await?.is_empty());

    // A name of a site on this server is no circle.
    let to = format!("https://{}", site.domain);
    shop.put(&shop.owner, send(&to)).await.assert_redirect();
    Ok(())
}

#[laravel::test]
async fn an_own_page_keeps_its_logo_and_no_other_file(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(app, "0.15.0").await?;
    let logos = format!("/servers/{}/visitors/logos", shop.server.public_id);
    let upload = |file: Attachment| {
        shop.app
            .post(&logos)
            .acting_as(&shop.owner)
            .header("accept", "application/json")
            .attach("file", file)
    };
    let svg = b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>".to_vec();
    upload(Attachment::from_data(svg, "acme.png")).await.assert_status(422);
    let answer = upload(Attachment::fake_image("acme.png", 120, 40)).await;
    answer.assert_ok();
    let logo = answer.json()["logo"].as_str().unwrap_or_default().to_owned();

    let own = |logo: &str| json!({ "answer": "page", "title": "Acme <b>", "text": "Nothing here.\r\nSee you.", "logo": logo });
    shop.put(&shop.owner, json!({ "domain": own(&logo) }))
        .await
        .assert_redirect();
    let Some(Answer::Page { own: Some(page) }) = shop.sent().remove(0).domain else {
        panic!("an own page");
    };
    assert_eq!(
        (page.title.as_str(), page.text.as_str()),
        ("Acme <b>", "Nothing here.\nSee you.")
    );
    assert!(Base64::decode_vec(&page.logo.unwrap()).unwrap().starts_with(b"\x89PNG"));

    // The other question can take the logo that is there, by its version.
    let version = shop.answers().await?[0].logo_version.clone().unwrap();
    shop.put(&shop.owner, json!({ "address": own(&version) }))
        .await
        .assert_redirect();
    let sent = shop.sent().remove(1);
    assert_eq!(sent.address, sent.domain);
    let file = format!("{logos}/{version}.png");
    let shown = shop.app.get(&file).acting_as(&shop.owner).await;
    shown.assert_ok().assert_header("content-type", "image/png");
    let (stranger, _) = support::owner().await?;
    shop.app.get(&file).acting_as(&stranger).await.assert_not_found();

    // What is not a picture never becomes a logo.
    for bad in ["not base64", &Base64::encode_string(b"<svg/>"), "0123456789abcdef"] {
        let why = shop.refusal(json!({ "domain": own(bad) }), "domain.logo").await;
        assert!(!why.is_empty(), "{bad}");
    }
    Ok(())
}

#[laravel::test]
async fn only_who_manages_servers_may_change_it(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(app, "0.15.0").await?;
    let wish = || json!({ "domain": { "answer": "nothing" } });
    let (stranger, _) = support::owner().await?;
    shop.put(&stranger, wish()).await.assert_not_found();
    let mut deployer = User::factory().create().await?;
    let role = joined!(Membership {
        role: TeamRole::Deployer
    });
    deployer.teams().attach((shop.team.id, role)).await?;
    update!(deployer {
        current_team_id: shop.team.id
    })
    .await?;
    shop.put(&deployer, wish()).await.assert_forbidden();
    assert!(shop.sent().is_empty());
    Ok(())
}

#[laravel::test]
async fn a_choice_is_sent_again_after_a_lost_reply(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(app, "0.15.0").await?;
    let before = json!({ "address": { "answer": "nothing" }, "domain": { "answer": "page" } });
    shop.put(&shop.owner, before).await.assert_redirect();

    shop.runner
        .on_key("visitors.apply", FakeResponse::exit(255).stderr("Connection lost"));
    let redirect = json!({ "domain": { "answer": "send", "to": "www.example.com" } });
    // Saved, so the page takes it as its own and forgets the draft.
    let back = shop.put(&shop.owner, redirect).await;
    back.assert_redirect();
    let page = shop
        .app
        .get(format!("/servers/{}/settings", shop.server.public_id))
        .acting_as(&shop.owner)
        .with_cookies_from(&back)
        .await;
    page.assert_inertia().flash(
        "info",
        "Saved, but the server did not answer. Sokmo sends it again by itself.",
    );
    // The other question is there, and the page says so.
    page.assert_inertia()
        .equals("visitors.address.waiting", false)
        .equals("visitors.domain.waiting", true);
    let answers = shop.answers().await?;
    assert_eq!(answers[1].answer, VisitorChoice::Send);
    assert!(answers[1].applied_at.is_none());
    let log = AuditLog::query()
        .filter(AuditLog::action.eq("server.visitors"))
        .order_by(AuditLog::id.desc())
        .first()
        .await?
        .or_abort(404)?;
    assert_eq!(log.result, "started");
    let overview = shop.app.get("/").acting_as(&shop.owner).await;
    overview.assert_inertia().equals(
        "diary.0.text",
        "chose what visitors without a site get on sg-prod-1. Sokmo sends it again by itself.",
    );

    shop.upkeep().await;
    let sent = shop.sent();
    assert_eq!(sent.len(), 3);
    assert!(matches!(sent[2].domain, Some(Answer::Send { .. })));
    assert_eq!(sent[2], sent[1]);
    assert!(shop.answers().await?.iter().all(|answer| answer.applied_at.is_some()));
    shop.upkeep().await;
    assert_eq!(shop.sent().len(), 3);
    Ok(())
}

#[laravel::test]
async fn a_first_choice_with_a_lost_reply_leaves_the_other_question_alone(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(app, "0.15.0").await?;
    shop.site("shop.example.com").await?;
    shop.runner
        .on_key("visitors.apply", FakeResponse::exit(255).stderr("Connection lost"));
    let nothing = json!({ "domain": { "answer": "nothing" } });
    shop.put(&shop.owner, nothing).await.assert_redirect();

    shop.upkeep().await;
    let wanted = Visitors {
        address: None,
        domain: Some(Answer::Nothing),
    };
    assert_eq!(shop.sent(), [wanted.clone(), wanted]);
    assert_eq!(shop.answers().await?.len(), 1);
    Ok(())
}

#[laravel::test]
async fn a_refusal_brings_the_saved_answers_back_and_sends_them_once(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(app, "0.15.0").await?;
    let before = json!({
        "address": { "answer": "nothing" },
        "domain": { "answer": "page", "title": "Nothing here", "text": "Ask us." },
    });
    shop.put(&shop.owner, before).await.assert_redirect();
    let old = shop.sent().remove(0);

    shop.runner.on_key(
        "visitors.apply",
        FakeResponse::exit(1).stderr("The disk of the server is full."),
    );
    let redirect = json!({ "domain": { "answer": "send", "to": "www.example.com" } });
    let why = shop.refusal(redirect, "visitors").await;
    assert!(why.starts_with("The server did not take this."), "{why}");
    let answers = shop.answers().await?;
    assert_eq!(answers[1].title.as_deref(), Some("Nothing here"));
    assert_eq!(answers[1].address, None);
    assert!(answers.iter().all(|answer| answer.applied_at.is_none()));

    shop.upkeep().await;
    assert_eq!(shop.sent().get(2), Some(&old));
    shop.upkeep().await;
    assert_eq!(shop.sent().len(), 3);
    Ok(())
}

#[laravel::test]
async fn nothing_is_remembered_when_the_server_refuses(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(app, "0.15.0").await?;
    shop.runner.on_key(
        "visitors.apply",
        FakeResponse::exit(1).stderr("The web server did not take it. Everything is as it was."),
    );
    let why = shop
        .refusal(json!({ "domain": { "answer": "nothing" } }), "visitors")
        .await;
    assert!(why.starts_with("The server did not take this."), "{why}");
    assert!(why.contains("Everything is as it was."), "{why}");
    assert!(shop.answers().await?.is_empty());
    shop.upkeep().await;
    assert_eq!(shop.sent().len(), 1);
    let log = AuditLog::first_where(AuditLog::action.eq("server.visitors"))
        .await?
        .or_abort(404)?;
    assert_eq!(log.result, "failed");
    Ok(())
}

#[laravel::test]
async fn a_change_that_never_left_the_panel_leaves_the_answers_alone(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(app, "0.15.0").await?;
    shop.put(&shop.owner, json!({ "domain": { "answer": "page" } }))
        .await
        .assert_redirect();
    support::FakeRemote::new()
        .refusing("The host key of the server is missing.")
        .install(&shop.app);
    let why = shop
        .refusal(json!({ "domain": { "answer": "nothing" } }), "visitors")
        .await;
    assert_eq!(
        why,
        "Nothing changed for visitors. The host key of the server is missing."
    );
    let answers = shop.answers().await?;
    assert_eq!(answers.len(), 1);
    assert!(answers[0].applied_at.is_some());
    Ok(())
}

/// A program that the panel itself could not start.
struct NeverStarts;

#[async_trait::async_trait]
impl Runner for NeverStarts {
    async fn run(&self, _: &RemoteCommand) -> Result<RunningCommand, RunnerError> {
        Err(RunnerError::Refused("ssh is not installed.".into()))
    }
}

#[laravel::test]
async fn a_command_that_never_ran_puts_the_rows_back_as_they_were(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(app, "0.15.0").await?;
    shop.put(&shop.owner, json!({ "domain": { "answer": "page" } }))
        .await
        .assert_redirect();
    update!(VisitorAnswer::query() { applied_at: laravel::now().minus(3.hours()) }).await?;
    let before = shop.answers().await?;
    let mut remote = support::FakeRemote::new();
    remote.custom_runner = Some(Arc::new(NeverStarts));
    remote.install(&shop.app);

    let both = json!({ "address": { "answer": "nothing" }, "domain": { "answer": "nothing" } });
    let why = shop.refusal(both, "visitors").await;
    assert!(why.starts_with("Nothing changed for visitors."), "{why}");
    let answers = shop.answers().await?;
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0].answer, VisitorChoice::Page);
    assert_eq!(answers[0].applied_at, before[0].applied_at);
    Ok(())
}

#[laravel::test]
async fn an_older_agent_is_named_and_nothing_is_sent(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(app, "0.14.2").await?;
    let page = shop.card().await;
    page.assert_inertia().equals("visitors.agent_needed", "0.15.0");
    let why = shop
        .refusal(json!({ "domain": { "answer": "nothing" } }), "visitors")
        .await;
    assert!(why.contains("0.15.0"), "{why}");
    assert!(shop.runner.history().is_empty());

    let mut server = shop.server.clone();
    update!(server {
        role: ServerRole::Database
    })
    .await?;
    let page = shop.card().await;
    page.assert_inertia().equals("visitors", Value::Null);
    Ok(())
}

#[laravel::test]
async fn a_new_server_starts_with_the_short_page(app: Application) -> laravel::Result<()> {
    let _queue = laravel::queue::fake().only::<app::jobs::CollectServerMetrics>();
    for agent in ["0.15.0", "0.14.2"] {
        let runner = support::FakeRemote::new().install(&app);
        let says = |version: &str| FakeResponse::ok().stdout(format!("sokmo-agent {version} protocol 1 configured"));
        runner.on_key("agent.version", says(agent));
        let mut server = Server::factory().provisioning(0).create().await?;
        update!(server {
            console_access: true,
            ssh_public_key: Some("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFakeKeyForTests sokmo@test"),
        })
        .await?;
        app.job(ProvisionServer::new(server.clone())).await.assert_succeeded();
        let answers = VisitorAnswer::on(server.id).await?;
        assert_eq!(answers.len(), 2, "{agent}");
        assert!(answers.iter().all(|answer| answer.answer == VisitorChoice::Page));
        assert!(answers.iter().all(|answer| answer.applied_at.is_none()));
        app.job(ServerUpkeep { server_id: server.id }).await.assert_succeeded();
        let applied = || runner.keys().iter().filter(|key| *key == "visitors.apply").count();
        assert_eq!(applied(), usize::from(agent == "0.15.0"));
        // The upkeep brings the page once the agent is new enough.
        let runner = support::FakeRemote::new().install(&app);
        runner.on_key("agent.version", says("0.15.0"));
        let applied = || runner.keys().iter().filter(|key| *key == "visitors.apply").count();
        for _ in 0..2 {
            app.job(ServerUpkeep { server_id: server.id }).await.assert_succeeded();
        }
        assert_eq!(applied(), usize::from(agent == "0.14.2"), "once is enough");
        let answers = VisitorAnswer::on(server.id).await?;
        assert!(answers.iter().all(|answer| answer.applied_at.is_some()));
    }
    Ok(())
}

#[laravel::test]
async fn a_site_that_answers_leaves_another_answer_behind(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let shop = Shop::new(app, "0.17.0").await?;
    shop.runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.17.0 protocol 1 configured"),
    );
    let site = shop.site("shop.example.com").await?;
    let other = shop.site("blog.example.com").await?;
    let show = json!({ "answer": "site", "site": site.public_id });
    shop.put(&shop.owner, json!({ "address": show, "domain": show }))
        .await
        .assert_redirect();
    let page = shop
        .app
        .get(format!("/sites/{}/settings", site.public_id))
        .acting_as(&shop.owner)
        .await;
    page.assert_inertia()
        .equals("instead_sites.0.id", other.public_id.to_string())
        .has_count("instead_sites", 1);

    let remove = |instead: Value| {
        shop.app
            .delete(format!("/sites/{}", site.public_id))
            .acting_as(&shop.owner)
            .with_session(support::backups::confirmed())
            .json(json!({ "confirmation": site.name, "instead": instead, "forget": false }))
    };
    for (instead, field) in [
        (Value::Null, "instead.answer"),
        (show.clone(), "instead.site"),
        (json!({ "answer": "send", "to": "nonsense" }), "instead.to"),
    ] {
        let response = remove(instead).await;
        response.assert_status(422);
        assert!(response.json()["errors"][field][0].is_string(), "{field}");
    }
    queue.assert_not_pushed::<RemoveSite>();
    assert!(Site::find_or_fail(site.id).await?.removing_at.is_none());

    remove(json!({ "answer": "site", "site": other.public_id }))
        .await
        .assert_redirect();
    // The upkeep would send what waits, and nobody has asked the server yet whether it is this site.
    let answers = shop.answers().await?;
    assert!(
        answers
            .iter()
            .all(|answer| answer.site_id == Some(site.id) && answer.applied_at.is_some())
    );
    // While somebody changes an answer, the removal waits before it saves its own.
    let turn = laravel::cache::lock(&format!("server:visitors:{}", shop.server.id), 1.minutes())?;
    assert!(turn.acquire().await?);
    let job = from_queue(&queue)?;
    let (removed, held) = tokio::join!(shop.app.job(job), async {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let held = shop.answers().await;
        turn.release().await.unwrap();
        held
    });
    removed.assert_succeeded();
    assert!(held?.iter().all(|answer| answer.site_id == Some(site.id)));
    let answers = shop.answers().await?;
    assert!(
        answers
            .iter()
            .all(|answer| answer.site_id == Some(other.id) && answer.applied_at.is_some())
    );
    let keys = shop.runner.keys();
    let place = |key: &str| keys.iter().rposition(|ran| ran == key);
    assert!(place("visitors.apply") < place("site.remove"), "{keys:?}");
    assert_eq!(shop.sent().pop().unwrap().domain, Some(Answer::Site { id: other.id }));
    assert!(Site::find(site.id).await?.is_none());

    // A site that answers nothing asks nothing.
    let quiet = shop.site("quiet.example.com").await?;
    shop.app
        .delete(format!("/sites/{}", quiet.public_id))
        .acting_as(&shop.owner)
        .with_session(support::backups::confirmed())
        .json(json!({ "confirmation": quiet.name, "forget": false }))
        .await
        .assert_redirect();
    Ok(())
}

/// After the panel went back to an older database, the number can belong to another site there.
#[laravel::test]
async fn a_removal_in_the_panel_only_leaves_what_visitors_see(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let shop = Shop::new(app, "0.17.0").await?;
    shop.runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.17.0 protocol 1 configured"),
    );
    shop.runner.on_key(
        "site.owner",
        FakeResponse::exit(1).stderr("Error: The server has another site under this number"),
    );
    let site = shop.site("shop.example.com").await?;
    let show = json!({ "answer": "site", "site": site.public_id });
    shop.put(&shop.owner, json!({ "domain": show })).await.assert_redirect();
    let sent = shop.sent().len();
    shop.app
        .delete(format!("/sites/{}", site.public_id))
        .acting_as(&shop.owner)
        .with_session(support::backups::confirmed())
        .json(json!({ "confirmation": site.name, "instead": { "answer": "page" }, "forget": false }))
        .await
        .assert_redirect();
    let job = from_queue(&queue)?;
    shop.app.job(job).await.assert_succeeded();
    assert!(Site::find(site.id).await?.is_none());
    // Without a row, the server keeps the answer that it has, whatever is changed next.
    assert!(shop.answers().await?.is_empty());
    let connection = shop.app.resolve::<dyn Remote>().await.connect(&shop.server).await?;
    server_visitors::apply_waiting(&connection, &shop.server).await?;
    assert_eq!(shop.sent().len(), sent);
    Ok(())
}

#[laravel::test]
async fn a_removed_site_becomes_the_standard_page(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(app, "0.15.0").await?;
    let site = shop.site("shop.example.com").await?;
    create!(VisitorAnswer {
        server_id: shop.server.id,
        question: VisitorQuestion::Domain,
        answer: VisitorChoice::Site,
        site_id: Some(site.id),
        applied_at: Some(laravel::now()),
    })
    .await?;
    site.delete().await?;
    let page = shop.card().await;
    page.assert_inertia()
        .equals("visitors.domain.answer", "page")
        .equals("visitors.domain.site", Value::Null);
    assert_eq!(shop.answers().await?[0].engine(), Some(Answer::Page { own: None }));
    assert!(server_visitors::supported(&shop.server));
    Ok(())
}

#[laravel::test]
async fn an_agent_reads_and_changes_it(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(app, "0.15.0").await?;
    let site = shop.site("shop.example.com").await?;
    let read = AccessToken::issue(&shop.owner, "read", TokenScope::Read).await?;
    let admin = AccessToken::issue(&shop.owner, "admin", TokenScope::Admin).await?;
    let call = async |token: &str, tool: &str, arguments: Value| {
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": tool, "arguments": arguments } });
        shop.app
            .post("/mcp")
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", "2025-06-18")
            .token(token)
            .body(body.to_string())
            .await
            .json()
    };
    let list = call(&read.plain_text, "list_servers", json!({})).await;
    let server = &list["result"]["structuredContent"]["servers"][0];
    assert_eq!(server["visitors"], json!({ "address": null, "domain": null }));

    let id = shop.server.id;
    let wish = json!({ "server_id": id, "question": "domain", "answer": "page", "title": "Acme", "text": "Hello" });
    let denied = call(&read.plain_text, "set_visitors", wish.clone()).await;
    assert!(denied["error"].is_object(), "{denied}");
    let set = call(&admin.plain_text, "set_visitors", wish).await;
    assert_eq!(set["result"]["structuredContent"]["domain"]["title"], "Acme", "{set}");
    let wish = json!({ "server_id": id, "question": "address", "answer": "site", "site_id": site.id });
    call(&admin.plain_text, "set_visitors", wish).await;
    let list = call(&read.plain_text, "list_servers", json!({})).await;
    let visitors = &list["result"]["structuredContent"]["servers"][0]["visitors"];
    assert_eq!(visitors["address"]["site_id"], site.id);
    assert_eq!(visitors["domain"]["applied"], true);

    let circle = json!({ "server_id": id, "question": "domain", "answer": "send", "to": "here.example.com" });
    let refused = call(&admin.plain_text, "set_visitors", circle).await;
    let text = refused["result"]["content"][0]["text"].as_str().unwrap_or_default();
    assert!(text.contains("round in circles"), "{refused}");
    assert_eq!(shop.sent().len(), 2);
    Ok(())
}

#[laravel::test]
async fn a_site_of_a_newer_version_loses_its_mark_in_an_open_list(app: Application) -> laravel::Result<()> {
    let shop = Shop::new(app, "0.15.0").await?;
    let site = shop.site("shop.example.com").await?;
    let choose = async |answer: Value| {
        let answer = shop.put(&shop.owner, json!({ "address": answer })).await;
        answer.assert_redirect();
    };
    choose(json!({ "answer": "site", "site": site.public_id })).await;
    let id = site.id.cast_signed();
    laravel::db::query!("UPDATE sites SET runtime = 'future' WHERE id = {id}")
        .update()
        .await?;
    let before = Site::find_or_fail(site.id).await?.updated_at;
    shop.app.travel(1.hour());
    choose(json!({ "answer": "page" })).await;
    assert!(Site::find_or_fail(site.id).await?.updated_at > before);
    Ok(())
}
