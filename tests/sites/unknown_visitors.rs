use crate::support::{self, FakeRemote};
use app::actions::after_restore;
use app::http::handlers::{server_visitors::Answers, sites::DeleteSite};
use app::jobs::{RemoveSite, ServerUpkeep};
use app::models::{Server, ServerRole, Site, VisitorAnswer, VisitorChoice, VisitorQuestion};
use laravel::model::update;
use laravel::testing::prelude::*;
use laravel::{db, queue};
use sokmo_engine::FakeResponse;

#[test]
fn newer_visitor_question() {
    let question: VisitorQuestion = serde_json::from_value(json!("port")).unwrap();
    assert_eq!(json!(question), "unknown");
    assert!(!VisitorQuestion::ALL.contains(&question));
}

#[test]
fn newer_visitor_choice() {
    let choice: VisitorChoice = serde_json::from_value(json!("redirect")).unwrap();
    assert_eq!(json!(choice), "unknown");
}

#[test]
fn both_forms_refuse_unfamiliar_answers() {
    for name in ["unknown", "redirect"] {
        let wish = json!({"answer":name});
        assert!(serde_json::from_value::<Answers>(json!({"domain":wish})).is_err());
        assert!(serde_json::from_value::<DeleteSite>(json!({"confirmation":"shop","instead":wish})).is_err());
    }
}

#[laravel::test]
async fn a_new_question_keeps_its_site(app: Application) -> laravel::Result<()> {
    db::query!("ALTER TABLE visitor_answers DROP CONSTRAINT visitor_answers_question_known")
        .statement()
        .await?;
    preserves_answers(app, "port", "site").await
}

#[laravel::test]
async fn a_new_answer_stays_on_the_server(app: Application) -> laravel::Result<()> {
    db::query!("ALTER TABLE visitor_answers DROP CONSTRAINT visitor_answers_answer_known")
        .statement()
        .await?;
    preserves_answers(app, "domain", "redirect").await
}

async fn preserves_answers(app: Application, question: &str, choice: &str) -> laravel::Result<()> {
    let queue = queue::fake();
    let runner = FakeRemote::new().install(&app);
    let (user, team) = support::owner().await?;
    let mut server = Server::factory()
        .recycle(&team)
        .create()
        .role(ServerRole::AppDatabase)
        .await?;
    update!(server {
        ssh_user: "sokmo",
        host_key: "ssh-ed25519 known",
        agent_version: "0.17.0",
        agent_private_key: app::services::ssh_keys::generate("agent")?.private_key,
    })
    .await?;
    let site = Site::factory().recycle(&team).recycle(&server).create().await?;
    let (host, id) = (server.id.cast_signed(), site.id.cast_signed());
    db::query!(
        "INSERT INTO visitor_answers (server_id, question, answer, site_id, created_at, updated_at)
         VALUES ({host}, {question}, {choice}, {id}, now(), now())"
    )
    .statement()
    .await?;
    let why = "Update Sokmo before changing what visitors see on this server.";
    let path = format!("/sites/{}", site.public_id);
    assert!(VisitorAnswer::by_site(site.id).await?.is_empty());
    app.delete(&path)
        .acting_as(&user)
        .with_session(support::backups::confirmed())
        .json(json!({"confirmation":site.name,"forget":false}))
        .await
        .assert_invalid_messages(&[("confirmation", why)])
        .assert_valid(&["instead.answer"]);
    db::query!(
        "INSERT INTO visitor_answers (server_id, question, answer, site_id, created_at, updated_at)
         VALUES ({host}, 'address', 'site', {id}, now(), now())"
    )
    .statement()
    .await?;
    let rows = VisitorAnswer::on(server.id).await?;
    assert!(app::models::visitor_answer::visitors(&rows).is_none());
    let url = format!("/servers/{}", server.public_id);
    app.get(format!("{url}/settings"))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("visitors.refusal", why)
        .equals("visitors.address.answer", "site")
        .equals("visitors.address.site", site.public_id.to_string());
    app.get(&path)
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("site.default_for", json!(["address"]));
    app.put(format!("{url}/visitors"))
        .acting_as(&user)
        .json(json!({"address":{"answer":"nothing"}}))
        .await
        .assert_invalid_messages(&[("visitors", why)]);
    app.delete(&path)
        .acting_as(&user)
        .with_session(support::backups::confirmed())
        .json(json!({"confirmation":site.name,"instead":{"answer":"page"},"forget":false}))
        .await
        .assert_invalid_messages(&[("confirmation", why)]);
    queue.assert_not_pushed::<RemoveSite>();
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.17.0 protocol 1 configured"),
    );
    app.job(ServerUpkeep { server_id: server.id }).await.assert_succeeded();
    assert!(!runner.keys().iter().any(|key| key == "visitors.apply"));
    app.assert_database_has(
        "visitor_answers",
        json!({"site_id":id,"question":"address","answer":"site","applied_at":null}),
    )
    .await;
    // A panel that came back from a copy does not know what the server has now.
    after_restore::close_unfinished().await?;
    let rows = VisitorAnswer::on(server.id).await?;
    assert!(rows.len() == 2 && rows.iter().all(|row| row.applied_at.is_some()));
    app.assert_database_has(
        "visitor_answers",
        json!({"site_id":id,"question":question,"answer":choice}),
    )
    .await;
    Ok(())
}
