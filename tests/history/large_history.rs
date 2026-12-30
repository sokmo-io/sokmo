//! Pages stay fast when the history is long: a page may read what it shows, never a whole table.
//! PostgreSQL counts the rows that were really read, so the result does not depend on the machine.
//!
//! `cargo test --test history large_history -- --nocapture` lists each page with its questions, time and rows.

use crate::support;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use app::actions::backup_coverage::{Of, SiteCoverage};
use app::actions::deployments::{self, Build};
use app::actions::server_builds::{self, Push};
use app::models::{
    AccessToken, Backup, BackupStatus, BuildsOn, ChosenExtensions, Deployment, DeploymentStatus, DeploymentStep,
    Membership, NextPush, Project, Release, Runtime, Server, ServerComposer, Site, SiteStatus, StatusPage,
    StatusPageSite, StepStatus, Team, TeamRole, TokenScope, User,
};
use app::{console, notifications, seeders};
use laravel::db;
use laravel::model::{create, joined, update};
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use sokmo_engine::php::extensions::PhpExtensions;

/// Tables that grow with every deploy, backup and message.
const HISTORY: [&str; 11] = [
    "audit_logs",
    "backup_restores",
    "backups",
    "deployment_steps",
    "deployments",
    "github_deliveries",
    "notification_deliveries",
    "releases",
    "server_changes",
    "site_builds",
    "site_protection_days",
];
/// A few rows for each of the 400 sites.
const HISTORY_ROWS: i64 = 6_000;
/// These keep the same number of rows for each site and server, whatever the age of the account.
/// `health_checks` has 23,604 here: PostgreSQL may read all of it for each of the four questions of a page.
const BOUNDED_ROWS: [(&str, i64); 2] = [("health_checks", 100_000), ("server_metrics", 16_000)];
/// One of them is for the theme of the account, which a new document always brings along.
const QUESTIONS: usize = 64;
/// PostgreSQL plans a question for its values five times. After that it may use one plan for any values,
/// and that plan can be much worse.
pub(super) const VISITS: usize = 8;

type RowsRead = BTreeMap<String, i64>;

pub(super) struct Watch {
    asked: Arc<Mutex<Vec<String>>>,
    last: Vec<String>,
    pub(super) quiet: bool,
    pub(super) problems: Vec<String>,
}

impl Watch {
    pub(super) fn start() -> Self {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let heard = Arc::clone(&asked);
        db::listen(move |query| heard.lock().unwrap().push(query.sql.to_owned()));
        Self {
            asked,
            last: Vec::new(),
            quiet: false,
            problems: Vec::new(),
        }
    }

    /// `whole` names a table that this page adds up, so it may read each row once.
    pub(super) async fn check<T>(
        &mut self,
        name: &str,
        whole: Option<&str>,
        work: impl Future<Output = laravel::Result<T>>,
    ) -> laravel::Result<T> {
        let before = rows_read().await?;
        self.asked.lock().unwrap().clear();
        let started = Instant::now();
        let done = work.await?;
        let took = started.elapsed().as_millis();
        std::mem::swap(&mut self.last, &mut self.asked.lock().unwrap());
        let questions = self.last.len();
        let mut read = rows_read().await?;
        for (table, rows) in &mut read {
            *rows -= before.get(table).copied().unwrap_or_default();
        }
        read.retain(|_, rows| *rows > 1_000);
        if self.quiet {
            return Ok(done);
        }
        println!("{questions:>3} questions {took:>5} ms  {name} {read:?}");

        if questions > QUESTIONS {
            self.problems.push(format!("{name} asks {questions} questions"));
        }
        for (table, rows) in read {
            let bounded = BOUNDED_ROWS.iter().find(|(bounded, _)| *bounded == table);
            let limit = match bounded {
                Some((_, limit)) => *limit,
                None if !HISTORY.contains(&table.as_str()) => continue,
                None if whole == Some(table.as_str()) => HISTORY_ROWS + size_of(&table).await?,
                None => HISTORY_ROWS,
            };
            if rows > limit {
                self.problems
                    .push(format!("{name} reads {rows} rows of {table}, more than {limit}"));
            }
        }
        Ok(done)
    }
}

async fn rows_read() -> laravel::Result<RowsRead> {
    let rows = db::query!(
        "SELECT relname::text, (coalesce(seq_tup_read, 0) + coalesce(idx_tup_fetch, 0))::bigint
         FROM pg_stat_xact_user_tables"
    )
    .select_as::<(String, i64)>()
    .await?;
    Ok(rows.into_iter().collect())
}

async fn size_of(table: &str) -> laravel::Result<i64> {
    Ok(db::table(table.to_owned()).count().await?.cast_signed())
}

pub(super) async fn add_history(each: usize) -> laravel::Result<()> {
    seeders::fleet::add_history(each).await?;
    // A plan with several workers would count its rows elsewhere.
    db::query!("SET LOCAL max_parallel_workers_per_gather = 0")
        .statement()
        .await?;
    Ok(())
}

/// What an open page asks for again every few seconds, with its last look.
pub(super) struct Poll {
    pub(super) path: String,
    props: &'static str,
    component: String,
    version: String,
    since: String,
    /// Of the nights on the Backups page.
    zone: Option<String>,
}

impl Poll {
    pub(super) async fn open(app: &Application, user: &User, path: String, props: &'static str) -> Self {
        let answer = app.get(&path).acting_as(user).await;
        let page = answer.assert_inertia().page().clone();
        Self {
            path,
            props,
            component: page.component,
            version: page.version,
            since: laravel::now().timestamp().to_string(),
            zone: None,
        }
    }

    pub(super) async fn ask(&self, app: &Application, user: &User) -> TestResponse {
        app.get(&self.path)
            .acting_as(user)
            .header("x-inertia", "true")
            .header("x-inertia-version", self.version.as_str())
            .header("x-inertia-partial-component", self.component.as_str())
            .header("x-inertia-partial-data", self.props)
            .header("x-sokmo-since", self.since.as_str())
            .header("x-sokmo-zone", self.zone.as_deref().unwrap_or_default())
            .await
    }
}

const BACKUPS_POLL: &str = "sites,sites_total,read_at,nights,summary";
const DEPLOY_POLL: &str = "deployment,site,steps,log,cause,newest,rollback_sha,env_keys,changes,fleet";

/// A deploy that runs now.
async fn running(site: &Site) -> laravel::Result<Deployment> {
    let release = Release::factory().for_(Release::site, site).create().await?;
    let deploy = support::deployed(site, &release, DeploymentStatus::Running).await?;
    create!(DeploymentStep {
        deployment_id: deploy.id,
        position: 1_i16,
        key: "download",
        label: "Download",
        command: "x",
        status: StepStatus::Running,
    })
    .await?;
    Ok(deploy)
}

async fn call(app: &Application, token: &str, tool: &str, arguments: serde_json::Value) -> TestResponse {
    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": tool, "arguments": arguments },
    });
    app.post("/mcp")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18")
        .token(token)
        .body(body.to_string())
        .await
}

/// Every site is protected and has numbers of 90 days.
async fn protected_for_long(server: &mut Server) -> laravel::Result<()> {
    update!(server {
        ssh_user: "sokmo",
        agent_version: Some("0.16.0")
    })
    .await?;
    db::query!(
        "UPDATE sites SET protection_mode = 'on', protection_since = now() - interval '90 days',
             protection_needs = CASE WHEN hashtext(domain) % 40 = 0 THEN 'alert' END,
             protection_alert = CASE WHEN hashtext(domain) % 40 = 0 THEN jsonb_build_object(
                 'check', 'sign_in', 'since', now(), 'refused', 1265, 'addresses', 3, 'before', 46,
                 'before_days', 7, 'last', now()) END"
    )
    .update()
    .await?;
    db::query!(
        "INSERT INTO site_protection_days (site_id, day, created_at, updated_at, hours)
         SELECT id, current_date - ago, now(), now(), jsonb_build_object(
             (extract(epoch FROM current_date - ago)::bigint)::text, '{{\"refused\":{{\"sign_in\":7}}}}'::jsonb)
         FROM sites, generate_series(0, 89) AS ago"
    )
    .insert()
    .await?;
    Ok(())
}

/// Every PHP site builds on its server, and each of its deploys was built there.
pub(super) async fn built_for_long(server: &Server) -> laravel::Result<()> {
    db::query!("UPDATE sites SET builds_on = 'server' WHERE runtime = 'php'")
        .update()
        .await?;
    db::query!(
        "INSERT INTO site_builds (deployment_id, site_id, server_id, state, memory_mib, peak_mib, job_id, log_next,
             sent_at, finished_at, created_at, updated_at)
         SELECT deployments.id, sites.id, sites.server_id, 'built', 600, 88, gen_random_uuid(), 9000,
             deployments.created_at, deployments.finished_at, deployments.created_at, deployments.created_at
         FROM deployments JOIN sites ON sites.id = site_id
         WHERE sites.runtime = 'php' AND deployments.status IN ('succeeded', 'failed')
         ORDER BY deployments.id"
    )
    .insert()
    .await?;
    create!(ServerComposer {
        server_id: server.id,
        version: "2.9.4",
        chosen: false,
    })
    .await?;
    db::query!("ANALYZE site_builds").statement().await?;
    Ok(())
}

/// Each push and each build of GitHub asks what was live on the site, and so does Deploy now.
async fn what_was_live(watch: &mut Watch) -> laravel::Result<()> {
    let mut site = Site::query()
        .filter(Site::runtime.eq(Runtime::Php) & Site::current_release_id.is_not_null())
        .order_by(Site::id)
        .first_or_fail()
        .await?;
    // GitHub built all of it. Each deploy that failed is looked up by itself, with its steps, so this is the most work.
    let site_id = site.id;
    db::query!("UPDATE releases SET github_run_id = id, github_artifact_id = id, kept_position = NULL WHERE site_id = {site_id}")
        .update()
        .await?;
    update!(Deployment::query().filter(Deployment::site_id.eq(site.id)) {
        status: DeploymentStatus::Failed,
        cause: "server",
    })
    .await?;
    db::query!(
        "INSERT INTO deployment_steps(deployment_id, position, key, label, command, status, duration_ms, created_at, updated_at)
         SELECT d.id, s.position, s.key, s.key, 'x', s.status, 0, d.created_at, d.created_at
         FROM deployments AS d, (VALUES (2, 'link_shared', 'ok'), (3, 'migrate', 'ok'), (4, 'try_release', 'failed'),
           (5, 'switch', 'skipped'), (6, 'restart', 'skipped'), (7, 'schedule_interrupt', 'skipped'),
           (8, 'health_check', 'skipped'), (9, 'rollback', 'skipped')) AS s(position, key, status)
         WHERE d.site_id = {site_id}"
    )
    .insert()
    .await?;
    db::query!("ANALYZE releases, deployments, deployment_steps")
        .statement()
        .await?;
    let build = Build {
        run_id: 1,
        run_attempt: 2,
        started_at: Some(laravel::now().timestamp()),
        received_at: Some(laravel::now().timestamp()),
        found: None,
    };
    let artifact = serde_json::from_value(json!({
        "id": 9001, "name": "sokmo", "size_in_bytes": 1, "expired": false, "archive_download_url": "",
    }))?;
    for unknown in [false, true] {
        if unknown {
            update!(site {
                status: SiteStatus::Down,
                current_release_id: None::<u64>,
            })
            .await?;
        }
        for visit in 1..=VISITS {
            watch.quiet = visit != 1 && visit != VISITS;
            watch
                .check("what Deploy now offers", None, deployments::deploy_target(&site))
                .await?;
            watch
                .check(
                    "the release of a build",
                    None,
                    deployments::release_of(&site, &"a".repeat(40), "A change", 77, build, &artifact),
                )
                .await?;
        }
    }
    update!(site {
        builds_on: BuildsOn::Server
    })
    .await?;
    for visit in 1..=VISITS {
        watch.quiet = visit != 1 && visit != VISITS;
        let push = Push {
            team_id: site.team_id,
            repository_id: site.repository_id.unwrap_or(1),
            repository: site.repository.to_lowercase(),
            branch: site.branch.clone(),
            commit: NextPush {
                sha: "b".repeat(40),
                message: "A change".to_owned(),
                unsure_since: None,
            },
            pushed_at: laravel::now().timestamp().as_second(),
        };
        watch.check("a push", None, server_builds::take_push(&push)).await?;
        update!(Site::query().filter(Site::id.eq(site.id)) {
            next_push: None::<db::Json<NextPush>>
        })
        .await?;
    }
    Ok(())
}

/// Rows of a year take longer than a page may ask, and the pages of the same test keep their limit.
#[laravel::test]
async fn loading_history_has_a_limit_of_its_own(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    support::site_with_releases(&team, 1).await?;
    db::query!("SET LOCAL statement_timeout = '40ms'").statement().await?;
    add_history(3_000).await?;
    let limit = db::query!("SELECT current_setting('statement_timeout')")
        .scalar::<String>()
        .await?;
    assert_eq!(limit.as_deref(), Some("40ms"));
    Ok(())
}

#[laravel::test]
async fn a_site_checks_membership_again_after_a_role_change_or_team_switch(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 1).await?;
    let path = format!("/sites/{}/backups", site.public_id);
    let page = async |slug: &str, published: bool| -> laravel::Result<StatusPage> {
        let page = create!(StatusPage {
            team_id: team.id,
            name: slug,
            slug,
            published
        })
        .await?;
        create!(StatusPageSite {
            status_page_id: page.id,
            site_id: site.id,
            public_name: "Shop",
            position: 0,
        })
        .await?;
        Ok(page)
    };
    let draft = page("draft", false).await?;
    let public = page("public", true).await?;
    app.get(&path)
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("can_manage", true)
        .equals("status_page", draft.public_id)
        .equals("incident_page", public.public_id);
    user.teams()
        .update_join_row(team.id, joined!(Membership { role: TeamRole::Viewer }))
        .await?;
    app.get(&path)
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("can_manage", false)
        .equals("can_deploy", false)
        .equals("status_page", draft.public_id)
        .equals("incident_page", serde_json::Value::Null);
    let other = Team::factory().create().await?;
    user.teams()
        .attach((other.id, joined!(Membership { role: TeamRole::Owner })))
        .await?;
    app.post(format!("/teams/{}/switch", other.public_id))
        .acting_as(&user)
        .await
        .assert_redirect_to("/");
    let user = User::find_or_fail(user.id).await?;
    app.get(&path)
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("other_team.id", team.public_id);
    user.teams().detach(team.id).await?;
    app.get(&path).acting_as(&user).await.assert_not_found();
    Ok(())
}

fn check_site_backups(queries: &[String], answer: &TestResponse, site: &Site) {
    for (index, query) in queries.iter().enumerate() {
        println!("{}  {query}", index + 1);
    }
    for part in ["from status_pages p", "server_php_reports"] {
        let count = queries.iter().filter(|sql| sql.to_lowercase().contains(part)).count();
        assert_eq!(count, 1, "{part}");
    }
    answer
        .assert_inertia()
        .equals("backups.rows.0.site_id", site.public_id)
        .equals("backups.rows.0.storage", "Backups")
        .equals("backups.last_good.bucket", "acme-backups")
        .equals("backups.storage.0.name", "Backups");
}

#[laravel::test]
async fn a_large_old_account_reads_only_what_it_shows(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, _) = support::owner().await?;
    seeders::fleet::load().await?;
    add_history(250).await?;
    let owner = User::find_or_fail(owner.id).await?;
    let token = AccessToken::issue(&owner, "claude", TokenScope::Read).await?.plain_text;
    let mut server = Server::query()
        .filter(Server::name.eq("clients-web-1"))
        .first_or_fail()
        .await?;
    protected_for_long(&mut server).await?;
    built_for_long(&server).await?;
    let mut site = Site::query()
        .filter(Site::server_id.eq(server.id) & Site::runtime.eq(Runtime::Php))
        .order_by(Site::id)
        .first_or_fail()
        .await?;
    // Versions offered for a site with its own extensions need the server's PHP report.
    let chosen = ChosenExtensions {
        on: PhpExtensions::of(["imagick", "soap"]).unwrap(),
        until: None,
    };
    update!(site {
        php_extensions: db::Json(chosen)
    })
    .await?;
    let project = Project::query().order_by(Project::id.desc()).first_or_fail().await?;
    let public = StatusPage::query()
        .filter(StatusPage::published.eq(true))
        .first_or_fail()
        .await?;
    let mut polls = Vec::new();
    for path in [
        "/sites".to_owned(),
        format!("/projects/{}", project.public_id),
        format!("/servers/{}/sites", server.public_id),
    ] {
        polls.push(Poll::open(&app, &owner, path, "sites,read_at,fleet").await);
    }
    polls.push(Poll::open(&app, &owner, "/servers".to_owned(), "servers,read_at,fleet").await);
    let mut watch = Watch::start();

    let site_backups = format!("/sites/{}/backups", site.public_id);
    let mut pages: Vec<String> = [
        "/",
        "/agents",
        "/audit",
        "/audit?actor=agent",
        "/audit?q=nothing",
        "/audit?q=shop",
        "/audit?result=failed",
        "/backups",
        "/backups?view=history",
        "/connections",
        "/deployments",
        "/deployments?result=failed",
        "/deployments?result=rolled_back",
        "/deployments?result=running",
        "/deployments?result=succeeded",
        "/github",
        "/notifications",
        "/projects",
        "/search",
        "/search?q=shop",
        "/servers",
        "/servers/create",
        "/settings/about",
        "/settings/appearance",
        "/settings/profile",
        "/settings/security",
        "/settings/ssh-keys",
        "/settings/team",
        "/sites",
        "/sites?extension=imagick",
        "/sites?extension=xdebug&php=changed",
        "/sites?php=standard",
        "/sites/create",
        "/sites/protection",
        "/sites/protection?mode=on&page=2",
        "/sites/protection?needs=alerts",
        "/status-pages",
        "/status-pages/create",
        "/storage",
    ]
    .map(String::from)
    .to_vec();
    for tab in [
        "",
        "/sites",
        "/databases",
        "/backups",
        "/access",
        "/updates",
        "/tuning",
        "/settings",
    ] {
        pages.push(format!("/servers/{}{tab}", server.public_id));
    }
    for tab in [
        "",
        "/deployments",
        "/logs",
        "/environment",
        "/database",
        "/backups",
        "/queue",
        "/php",
        "/protection",
        "/settings",
        "/deploy",
        "/domains",
        "/build",
    ] {
        pages.push(format!("/sites/{}{tab}", site.public_id));
    }
    pages.push(format!("/sites/{}/rollback", site.public_id));
    // A release that is live, and one that another took the place of.
    let deploys = Deployment::query()
        .filter(Deployment::site_id.eq(site.id) & Deployment::status.eq(DeploymentStatus::Succeeded))
        .order_by(Deployment::id.desc())
        .limit(100)
        .pluck(Deployment::public_id)
        .await?;
    for deploy in [deploys.first(), deploys.last()].into_iter().flatten() {
        pages.push(format!("/deployments/{deploy}"));
    }
    pages.push(format!("/sites?project={}", project.public_id));
    pages.push(format!("/sites?project={}&extension=imagick", project.public_id));
    pages.push(format!("/projects/{}", project.public_id));
    pages.push(format!("/status-pages/{}", public.public_id));
    pages.push(format!("/deployments?site={}&result=failed", site.public_id));
    pages.push(format!("/deployments?project={}&result=failed", project.public_id));
    for visit in 1..=VISITS {
        watch.quiet = visit != 1 && visit != VISITS;
        for page in &pages {
            let whole = matches!(page.as_str(), "/backups" | "/storage").then_some("backups");
            let answer = watch
                .check(page, whole, async { Ok(app.get(page).acting_as(&owner).await) })
                .await?;
            assert_eq!(answer.status(), 200, "{page}");
            if visit == 1 && page == &site_backups {
                check_site_backups(&watch.last, &answer, &site);
            }
        }
        for poll in &polls {
            let name = format!("{} again", poll.path);
            let answer = watch
                .check(&name, None, async { Ok(poll.ask(&app, &owner).await) })
                .await?;
            assert_eq!(answer.status(), 200, "{name}");
        }
        for page in ["", "/history", "/badge.svg"].map(|rest| format!("/status/{}{rest}", public.slug)) {
            let answer = watch.check(&page, None, async { Ok(app.get(&page).await) }).await?;
            assert_eq!(answer.status(), 200, "{page}");
        }
        // What a page asks for later: another range of a chart.
        for (page, parts) in [
            (format!("/servers/{}", server.public_id), &["metrics_week"][..]),
            (format!("/sites/{}", site.public_id), &["answers_week", "answers_month"]),
            (format!("/sites/{}/backups", site.public_id), &["backups"]),
        ] {
            let first = app.get(&page).acting_as(&owner).await;
            watch
                .check(&format!("{page} {parts:?}"), None, async {
                    Ok(first.assert_inertia().reload_only(parts).await)
                })
                .await?;
        }
        for (tool, arguments) in [
            ("list_servers", json!({})),
            ("list_sites", json!({})),
            ("site_status", json!({ "site_id": site.id })),
            ("deploy_log", json!({ "site_id": site.id })),
        ] {
            let answer = watch
                .check(tool, None, async { Ok(call(&app, &token, tool, arguments).await) })
                .await?;
            assert_eq!(answer.json()["result"]["isError"], json!(false), "{}", answer.json());
        }
    }

    // What runs every minute, whether somebody looks or not.
    watch.check("check sites", None, console::check_sites()).await?;
    watch
        .check("measure servers", None, console::collect_server_metrics())
        .await?;
    watch
        .check("recover lost runs", None, console::recover_lost_runs())
        .await?;
    watch
        .check("finish builds", None, app::actions::builds::finish_pending())
        .await?;
    watch
        .check("move builds along", None, console::move_builds_along())
        .await?;
    watch
        .check("tell about backups", None, app::actions::backup_plans::tell())
        .await?;
    watch
        .check("tell about updates", None, app::actions::server_changes::tell())
        .await?;
    watch
        .check("start restore tests", None, app::actions::restore_tests::start_due())
        .await?;
    watch
        .check("tell about restore tests", None, app::actions::restore_tests::tell())
        .await?;
    watch
        .check("move restores along", None, app::actions::restores::move_along())
        .await?;
    watch.check("release held", None, notifications::release_held()).await?;
    watch
        .check("daily summaries", None, notifications::send_digests())
        .await?;
    watch.check("escalate", None, notifications::escalate_outages()).await?;
    watch
        .check("follow droplets", None, app::actions::droplets::follow_up())
        .await?;
    // Last, because it changes the deploys of a site.
    what_was_live(&mut watch).await?;

    assert!(watch.problems.is_empty(), "{:#?}", watch.problems);
    Ok(())
}

/// With few sites PostgreSQL is tempted to look for the last deploys of a site from the end of the table. That
/// reads every deploy since then when the site is new, or when only the others were deployed for a while.
#[laravel::test]
async fn a_new_site_beside_old_ones_does_not_read_their_history(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, team) = support::owner().await?;
    for _ in 0..3 {
        support::site_with_releases(&team, 1).await?;
    }
    add_history(10_000).await?;
    let old = Site::query().order_by(Site::id).first_or_fail().await?;
    let quiet_since = laravel::now().minus(200.days()).timestamp();
    Deployment::query()
        .filter(Deployment::site_id.eq(old.id) & Deployment::created_at.gt(quiet_since))
        .delete()
        .await?;
    db::query!("ANALYZE deployments").statement().await?;
    let deploy = running(&old).await?;
    let (new, _) = support::site_with_releases(&team, 0).await?;
    let polls = [
        Poll::open(&app, &owner, "/sites".to_owned(), "sites,read_at,fleet").await,
        Poll::open(&app, &owner, format!("/deployments/{}", deploy.public_id), DEPLOY_POLL).await,
        Poll::open(
            &app,
            &owner,
            format!("/sites/{}", old.public_id),
            "site,deployments,latest_steps",
        )
        .await,
    ];
    let mut watch = Watch::start();

    let pages = [
        "/".to_owned(),
        "/sites".to_owned(),
        "/servers".to_owned(),
        "/search".to_owned(),
        "/deployments".to_owned(),
        "/deployments?result=rolled_back".to_owned(),
        "/backups".to_owned(),
        "/audit?q=nothing".to_owned(),
        format!("/sites/{}", new.public_id),
        format!("/sites/{}", old.public_id),
        format!("/sites/{}/deployments", old.public_id),
        format!("/servers/{}", new.server().first_or_fail().await?.public_id),
    ];
    for visit in 1..=VISITS {
        watch.quiet = visit != 1 && visit != VISITS;
        for page in &pages {
            let answer = watch
                .check(page, None, async { Ok(app.get(page).acting_as(&owner).await) })
                .await?;
            assert_eq!(answer.status(), 200, "{page}");
        }
        for poll in &polls {
            let name = format!("{} again", poll.path);
            let answer = watch
                .check(&name, None, async { Ok(poll.ask(&app, &owner).await) })
                .await?;
            assert_eq!(answer.status(), 200, "{name}");
            if poll.props == DEPLOY_POLL {
                let step = &answer.json()["props"]["steps"][0];
                assert_eq!(step["typical_duration_ms"], json!(900));
            }
        }
    }

    assert!(watch.problems.is_empty(), "{:#?}", watch.problems);
    Ok(())
}

/// While one backup runs, the open Backups page asks every 10 seconds.
#[laravel::test]
async fn the_backups_page_reads_one_site_again_and_not_all(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (owner, _) = support::owner().await?;
    seeders::fleet::load().await?;
    add_history(60).await?;
    let owner = User::find_or_fail(owner.id).await?;
    let mut poll = Poll::open(&app, &owner, "/backups".to_owned(), BACKUPS_POLL).await;
    let first = app.get("/backups").acting_as(&owner).await;
    let first = first.assert_inertia().page().props.clone();
    poll.zone = first["nights"]["zone"].as_str().map(str::to_owned);

    // The rows of the fleet are all from this moment. A backup becomes late at a full minute, and a page asks
    // again for the last 10 seconds, so the clock stops in the middle of a minute.
    app.travel((90 - i64::from(laravel::now().second())).seconds());
    poll.since = laravel::now().timestamp().to_string();
    let site = first["sites"]
        .as_array()
        .unwrap()
        .iter()
        .find(|site| site["active"].is_null() && site["bytes"].is_number())
        .unwrap();
    let id: laravel::str::Uuid = site["id"].as_str().unwrap().parse()?;
    let site = Site::query().filter(Site::public_id.eq(id)).first_or_fail().await?;
    let mut backup = Backup::query()
        .filter(Backup::site_id.eq(site.id))
        .order_by(Backup::id.desc())
        .first_or_fail()
        .await?;
    update!(backup {
        status: BackupStatus::Running,
        finished_at: None
    })
    .await?;

    // After five times PostgreSQL takes one plan for any values, when it looks cheaper than those for the values had
    // been on average. A few expensive questions about the whole team make it win every time.
    db::query!("SET LOCAL cpu_tuple_cost = 1000").statement().await?;
    for _ in 0..VISITS {
        SiteCoverage::load(Of::Team(owner.current_team_id)).await?;
    }
    db::query!("SET LOCAL cpu_tuple_cost = 0.01").statement().await?;
    // That plan is made again after an ANALYZE. Other tests leave empty pages in the tables, which would make reading
    // a whole table look expensive, so pages cost nothing while it is made.
    db::query!("ANALYZE backups").statement().await?;
    db::query!("SET LOCAL seq_page_cost = 0").statement().await?;
    SiteCoverage::load(Of::Team(owner.current_team_id)).await?;
    db::query!("SET LOCAL seq_page_cost = 1").statement().await?;
    let mut watch = Watch::start();
    for visit in 1..=VISITS {
        watch.quiet = visit != 1 && visit != VISITS;
        let answer = watch
            .check("/backups again", None, async { Ok(poll.ask(&app, &owner).await) })
            .await?;
        let answer = answer.json();
        let sites = answer["props"]["sites"].as_array().unwrap();
        assert_eq!(sites.len(), 1);
        assert_eq!((&sites[0]["id"], &sites[0]["active"]), (&json!(id), &json!("running")));
    }
    assert!(watch.problems.is_empty(), "{:#?}", watch.problems);
    Ok(())
}

#[laravel::test]
async fn deploy_news_follows_the_chosen_sites_and_a_build_before_it_runs(app: Application) -> laravel::Result<()> {
    use app::models::{BuildState, SiteBuild};

    let (user, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 0).await?;
    update!(site {
        runtime: Runtime::Php,
        builds_on: BuildsOn::Server
    })
    .await?;
    let (other, _) = support::site_with_releases(&team, 0).await?;
    let list = app
        .get(format!("/deployments?site={}&result=running", site.public_id))
        .acting_as(&user)
        .await;
    let list = list.assert_inertia();
    let before = list.prop("deploy_version").unwrap().clone();
    let build = app
        .get(format!("/sites/{}/build", site.public_id))
        .acting_as(&user)
        .await;
    let build = build.assert_inertia();
    build
        .reload_only(&["deploy_news"])
        .await
        .equals("deploy_news.id", json!(null))
        .missing("build");
    running(&other).await?;
    list.reload_only(&["deploy_news"])
        .await
        .equals("deploy_news", before.clone())
        .missing("active");
    let deploy = running(&site).await?;
    create!(SiteBuild {
        deployment_id: deploy.id,
        site_id: site.id,
        server_id: site.server_id,
        state: BuildState::Waiting,
        memory_mib: 600,
    })
    .await?;
    let after = list.reload_only(&["deploy_news"]).await;
    assert_ne!(after.prop("deploy_news").unwrap(), &before);
    build
        .reload_only(&["deploy_news"])
        .await
        .equals("deploy_news.id", deploy.public_id)
        .equals("deploy_news.status", "running")
        .equals("deploy_news.build", deploy.public_id)
        .equals("deploy_news.state", "waiting")
        .missing("deployments")
        .missing("build");
    Ok(())
}

#[laravel::test]
async fn release_news_notices_the_commits_and_another_deploy_of_the_same_release(
    app: Application,
) -> laravel::Result<()> {
    app.freeze_second();
    let (user, team) = support::owner().await?;
    let (site, releases) = support::site_with_releases(&team, 1).await?;
    let mut deploy = support::deployed(&site, &releases[0], DeploymentStatus::Succeeded).await?;
    update!(deploy {
        finished_at: laravel::now()
    })
    .await?;
    let answer = app
        .get(format!("/deployments/{}", deploy.public_id))
        .acting_as(&user)
        .await;
    let page = answer.assert_inertia();
    page.equals("changes.live", true).equals("changes.source", "pending");
    let news = page.reload_only(&["release_news"]).await;
    news.equals("release_news.live", true)
        .equals("release_news.pending", true)
        .missing("log")
        .missing("changes")
        .missing("steps");
    app.travel(3.minutes());
    page.reload_only(&["release_news"])
        .await
        .equals("release_news.pending", false);
    support::deployed(&site, &releases[0], DeploymentStatus::Succeeded).await?;
    page.reload_only(&["release_news"])
        .await
        .equals("release_news.live", false);
    page.reload_only(&["changes"]).await.equals("changes.live", false);
    Ok(())
}

/// One idle poll from each of ten pages. Count the response body before compression, without headers.
#[laravel::test]
async fn deploy_poll_cost_for_ten_pages(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (user, team) = support::owner().await?;
    let (mut site, releases) = support::site_with_releases(&team, 1).await?;
    update!(site { runtime: Runtime::Php }).await?;
    let server = site.server().first_or_fail().await?;
    let mut watch = Watch::start();
    let mut count = 1;
    for sites in [1, 10, 400] {
        for n in count..sites {
            let name = format!("shop-{n}");
            Site::factory()
                .recycle(&team)
                .for_(Site::server, &server)
                .create()
                .name(&name)
                .slug(&name)
                .domain(format!("{name}.example.com"))
                .await?;
        }
        count = sites;
        if sites == 400 {
            add_history(60).await?;
        }
        let deploy = support::deployed(&site, &releases[0], DeploymentStatus::Succeeded).await?;
        for (path, prop) in [
            ("/deployments".to_owned(), "deploy_news"),
            (format!("/sites/{}", site.public_id), "deploy_news"),
            (format!("/sites/{}/deployments", site.public_id), "deploy_news"),
            (format!("/sites/{}/build", site.public_id), "deploy_news"),
            (format!("/deployments/{}", deploy.public_id), "release_news"),
        ] {
            let poll = Poll::open(&app, &user, path, prop).await;
            for page in 1..=10 {
                let answer = watch
                    .check(prop, None, async { Ok(poll.ask(&app, &user).await) })
                    .await?;
                answer
                    .assert_ok()
                    .assert_inertia()
                    .has(prop)
                    .missing("deployments")
                    .missing("build")
                    .missing("log");
                println!(
                    "{sites} sites, {} page {page}: {} queries, {} bytes",
                    poll.path,
                    watch.last.len(),
                    answer.bytes().len()
                );
            }
        }
    }
    assert!(watch.problems.is_empty(), "{:#?}", watch.problems);
    Ok(())
}

#[laravel::test]
async fn deploy_news_notices_a_failure_without_a_deploy(app: Application) -> laravel::Result<()> {
    use app::models::{BuildFailure, FailedBuild};

    let (user, team) = support::owner().await?;
    let (site, _) = support::site_with_releases(&team, 0).await?;
    let list = app.get("/deployments").acting_as(&user).await;
    let list = list.assert_inertia();
    let before = list.prop("deploy_version").unwrap();
    let page = app
        .get(format!("/sites/{}/deployments", site.public_id))
        .acting_as(&user)
        .await;
    let page = page.assert_inertia();
    page.reload_only(&["deploy_news"])
        .await
        .equals("deploy_news.failure", json!(null));
    let failure = create!(FailedBuild {
        site_id: site.id,
        github_run_id: 84_u64,
        github_run_attempt: 1_u64,
        repository: site.repository.to_lowercase(),
        branch: site.branch.clone(),
        sha: "a".repeat(40),
        message: "A push",
        reason: BuildFailure::Failed,
        failed_at: laravel::now(),
    })
    .await?;
    assert_ne!(
        list.reload_only(&["deploy_news"]).await.prop("deploy_news").unwrap(),
        before
    );
    page.reload_only(&["deploy_news"])
        .await
        .equals("deploy_news.failure", failure.failed_at)
        .missing("failed_build")
        .missing("deployments");
    page.reload_only(&["failed_build", "latest_steps"])
        .await
        .equals("failed_build.message", "A push")
        .has_count("latest_steps", 0);
    Ok(())
}

/// The page loads again when one of these differs. One that never agrees would load it every 15 seconds for ever.
#[laravel::test]
async fn deploy_news_says_the_same_as_the_page(app: Application) -> laravel::Result<()> {
    use app::models::{BuildState, SiteBuild};

    let (user, team) = support::owner().await?;
    let (mut site, _) = support::site_with_releases(&team, 1).await?;
    update!(site {
        runtime: Runtime::Php,
        builds_on: BuildsOn::Server
    })
    .await?;
    let deploy = running(&site).await?;
    create!(SiteBuild {
        deployment_id: deploy.id,
        site_id: site.id,
        server_id: site.server_id,
        state: BuildState::Running,
        memory_mib: 600,
    })
    .await?;
    update!(site {
        next_push: Some(db::Json(NextPush {
            sha: "b".repeat(40),
            message: "The next one".into(),
            unsure_since: None,
        }))
    })
    .await?;
    let page = app
        .get(format!("/sites/{}/build", site.public_id))
        .acting_as(&user)
        .await;
    let page = page.assert_inertia();
    let news = page.reload_only(&["deploy_news"]).await;
    for (said, shown) in [
        ("id", "deployments.0.id"),
        ("status", "deployments.0.status"),
        ("release_id", "site.release_id"),
        ("build", "build.last.0.deployment_id"),
        ("state", "build.last.0.state"),
        ("push", "build.waiting_push.sha"),
    ] {
        let shown = page.prop(shown).unwrap();
        assert!(!shown.is_null(), "{said}");
        news.equals(&format!("deploy_news.{said}"), shown);
    }
    Ok(())
}

#[laravel::test]
async fn deploy_news_and_the_picker_stay_in_the_team_and_the_project(app: Application) -> laravel::Result<()> {
    let (user, team) = support::owner().await?;
    let (mut site, releases) = support::site_with_releases(&team, 2).await?;
    let (mut other, _) = support::site_with_releases(&team, 0).await?;
    let project = create!(Project {
        team_id: team.id,
        name: "Elsewhere"
    })
    .await?;
    update!(other { project_id: project.id }).await?;
    let (_, their_team) = support::owner().await?;
    let (theirs, _) = support::site_with_releases(&their_team, 0).await?;
    let project = Project::find_or_fail(site.project_id).await?;

    let all = app.get("/deployments").acting_as(&user).await;
    let all = all.assert_inertia();
    all.has_count("sites", 2);
    let one = app
        .get(format!("/deployments?project={}", project.public_id))
        .acting_as(&user)
        .await;
    let one = one.assert_inertia();
    one.has_count("sites", 1).equals("sites.0.id", site.public_id);
    let (of_all, of_one) = (all.prop("deploy_version").unwrap(), one.prop("deploy_version").unwrap());

    running(&theirs).await?;
    all.reload_only(&["deploy_news"]).await.equals("deploy_news", of_all);
    running(&other).await?;
    assert_ne!(
        all.reload_only(&["deploy_news"]).await.prop("deploy_news").unwrap(),
        of_all
    );
    one.reload_only(&["deploy_news"]).await.equals("deploy_news", of_one);
    // Sokmo can also learn from the server that another release is live.
    update!(site {
        current_release_id: Some(releases[0].id)
    })
    .await?;
    assert_ne!(
        one.reload_only(&["deploy_news"]).await.prop("deploy_news").unwrap(),
        of_one
    );
    Ok(())
}
