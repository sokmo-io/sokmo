use std::net::IpAddr;
use std::sync::Arc;

use super::support;
use app::actions::security;
use app::actions::site_arrival::{Behind, BehindOf};
use app::jobs::LookAtSecurity;
use app::models::{Server, ServerSecurity, Site};
use app::notifications::{Channel, ChannelKind, ChannelSecrets, Delivery, EventType, MinSeverity, Severity};
use app::services::dns::Resolver;
use laravel::db::Json;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use sokmo_engine::{Arrival, FakeResponse};

const DAY: i64 = 86_400;
const OTHER: &str = "alias.example.com";

struct Dns(Option<IpAddr>);

#[async_trait::async_trait]
impl Resolver for Dns {
    async fn addresses(&self, _: &str) -> laravel::Result<Vec<IpAddr>> {
        Ok(vec![self.0.ok_or_else(|| laravel::abort(504))?])
    }
}

fn points_to(app: &Application, address: Option<IpAddr>) {
    app.swap_as(Arc::new(Dns(address)) as Arc<dyn Resolver>);
}

pub(super) async fn shop(app: &Application) -> laravel::Result<(Server, Site)> {
    app.freeze_second();
    let (_, team) = support::owner().await?;
    let mut server = Server::factory().recycle(&team).create().await?;
    update!(server {
        ip_address: "192.0.2.1".parse::<IpAddr>()?,
        agent_version: "0.15.0",
        ssh_user: "sokmo",
        agent_private_key: "fake key",
        host_key: "ssh-ed25519 AAAAexample",
    })
    .await?;
    points_to(app, Some(server.ip_address));
    let site = Site::factory().recycle(&team).recycle(&server).create().await?;
    Ok((server, site))
}

pub(super) async fn subscribe(site: &Site) -> laravel::Result<()> {
    let secrets = ChannelSecrets::Email {
        address: "ops@example.com".into(),
    };
    create!(Channel {
        team_id: site.team_id,
        kind: ChannelKind::Email,
        name: "Ops",
        target: "ops@example.com",
        secrets,
        events: vec![EventType::CertificateEndsSoon],
        min_severity: MinSeverity::Warning,
    })
    .await?;
    Ok(())
}

pub(super) fn certificate(site: &Site, name: &str, days: i64) -> Value {
    let end = laravel::now().timestamp().as_second() + days * DAY;
    json!({"site": site.id, "name": name, "from": end - 90 * DAY, "until": end, "trusted": true})
}

pub(super) fn answer(app: &Application, certificates: Value) {
    let facts = json!({"now": laravel::now().timestamp().as_second(), "certificates": certificates});
    let runner = support::FakeRemote::new().install(app);
    runner.on_key("server.security", FakeResponse::ok().stdout(facts.to_string()));
}

async fn look(app: &Application, site: &Site, certificates: Value) {
    answer(app, certificates);
    app.job(LookAtSecurity {
        server_id: site.server_id,
    })
    .await
    .assert_succeeded();
}

pub(super) async fn sent(site: &Site) -> laravel::Result<Vec<Delivery>> {
    Delivery::query()
        .filter(Delivery::team_id.eq(site.team_id))
        .order_by(Delivery::id)
        .get()
        .await
}

#[laravel::test]
async fn one_warning_at_seven_days_and_one_recovery(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (server, site) = shop(&app).await?;
    subscribe(&site).await?;
    let old = certificate(&site, &site.domain, 8);
    look(&app, &site, json!([old])).await;
    app.travel(1.day());
    security::judge_again(&server).await?;
    assert!(sent(&site).await?.is_empty(), "a silent server");
    look(&app, &site, json!([old])).await;
    app.travel(1.day());
    look(&app, &site, json!([old])).await;
    let first = sent(&site).await?;
    assert_eq!(first.len(), 1);
    let warning = &first[0].message;
    assert_eq!(warning.severity, Severity::Warning);
    assert_eq!(warning.title, format!("Certificate ends soon for {}", site.domain));
    assert!(warning.text.contains("UTC"));
    assert!(!warning.text.contains("elsewhere"));
    assert!(
        warning
            .url
            .as_ref()
            .unwrap()
            .ends_with(&format!("/sites/{}/settings", site.public_id))
    );

    let good = certificate(&site, &site.domain, 90);
    for missing in [Value::Null, json!([]), json!([{"site":site.id,"name":site.domain}])] {
        look(&app, &site, missing).await;
    }
    points_to(&app, None);
    look(&app, &site, json!([good])).await;
    assert_eq!(sent(&site).await?.len(), 1);
    points_to(&app, Some(server.ip_address));
    for _ in 0..2 {
        look(&app, &site, json!([good])).await;
    }
    let both = sent(&site).await?;
    assert_eq!(both.len(), 2);
    assert_eq!(both[1].message.severity, Severity::Success);
    assert!(both[1].title.contains(&site.domain));
    Ok(())
}

#[laravel::test]
async fn a_timely_renewal_or_an_unheard_warning_has_no_recovery(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, site) = shop(&app).await?;
    look(&app, &site, json!([certificate(&site, &site.domain, 5)])).await;
    subscribe(&site).await?;
    for days in [90, 30, 89] {
        look(&app, &site, json!([certificate(&site, &site.domain, days)])).await;
    }
    assert!(sent(&site).await?.is_empty());
    look(&app, &site, json!([certificate(&site, &site.domain, 7)])).await;
    assert_eq!(sent(&site).await?.len(), 1);
    Ok(())
}

#[laravel::test]
async fn a_look_that_answers_after_a_newer_one_opens_no_warning(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (server, site) = shop(&app).await?;
    subscribe(&site).await?;
    look(&app, &site, json!([certificate(&site, &site.domain, 89)])).await;
    update!(ServerSecurity::query().filter(ServerSecurity::server_id.eq(server.id)) {
        certificates_at: laravel::now() + 1.minute(),
    })
    .await?;
    look(&app, &site, json!([certificate(&site, &site.domain, 5)])).await;
    assert!(sent(&site).await?.is_empty());
    app.travel(2.minutes());
    look(&app, &site, json!([certificate(&site, &site.domain, 5)])).await;
    assert_eq!(sent(&site).await?.len(), 1);
    Ok(())
}

#[laravel::test]
async fn each_name_counts_only_while_it_belongs_to_the_site(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (_, mut site) = shop(&app).await?;
    subscribe(&site).await?;
    points_to(&app, Some("198.51.100.8".parse()?));
    let names = |site: &Site, days| json!([certificate(site, &site.domain, days), certificate(site, OTHER, days)]);
    look(&app, &site, names(&site, 5)).await;
    assert_eq!(sent(&site).await?.len(), 1);
    update!(site {
        aliases: vec![OTHER.to_owned()]
    })
    .await?;
    look(&app, &site, names(&site, 5)).await;
    let both = sent(&site).await?;
    assert_eq!(both.len(), 2);
    assert!(both[1].title.contains(OTHER));
    assert!(both[1].message.text.contains("elsewhere"));
    update!(site {
        aliases: Vec::<String>::new()
    })
    .await?;
    look(&app, &site, names(&site, 90)).await;
    assert_eq!(sent(&site).await?.len(), 3);
    let last = &sent(&site).await?[2];
    assert!(last.title.contains(&site.domain));
    assert!(last.message.text.contains("elsewhere") && !last.message.text.contains("nothing to do"));
    update!(site {
        removing_at: laravel::now()
    })
    .await?;
    look(&app, &site, names(&site, 6)).await;
    Site::query().filter(Site::id.eq(site.id)).delete().await?;
    look(&app, &site, names(&site, 6)).await;
    assert_eq!(sent(&site).await?.len(), 3);
    Ok(())
}

#[laravel::test]
async fn a_proxy_or_unreadable_dns_gives_no_warning(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (server, mut site) = shop(&app).await?;
    subscribe(&site).await?;
    let soon = json!([certificate(&site, &site.domain, 4)]);
    for address in [None, Some("104.16.0.9".parse()?)] {
        points_to(&app, address);
        look(&app, &site, soon.clone()).await;
    }
    points_to(&app, Some("198.51.100.8".parse()?));
    for behind in [Behind::Cloudflare, Behind::Other] {
        update!(site {
            behind: Json(BehindOf::from([(site.domain.clone(), behind)]))
        })
        .await?;
        look(&app, &site, soon.clone()).await;
    }
    let own = Arrival::Proxies(vec!["198.51.100.1/32".parse().unwrap()]);
    for arrival in [Arrival::Cloudflare, own] {
        update!(site {
            behind: Json(BehindOf::default()),
            arrival: Json(arrival)
        })
        .await?;
        look(&app, &site, soon.clone()).await;
    }
    assert!(sent(&site).await?.is_empty());
    // The same site, but this name leads straight to the server.
    points_to(&app, Some(server.ip_address));
    look(&app, &site, soon).await;
    assert_eq!(sent(&site).await?.len(), 1);
    Ok(())
}
