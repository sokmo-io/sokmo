//! What each member may read in the Diary, and how much one search may ask.

use crate::support;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::support::SignsIn as _;
use app::models::{ActorType, AuditLog, Membership, Team, TeamRole, User};
use laravel::model::{create, joined};
use laravel::testing::prelude::*;

#[path = "../../database/migrations/2026_12_25_000570_name_people_in_the_diary_without_address.rs"]
mod diary_names;

async fn viewer_of(team: &Team) -> laravel::Result<User> {
    let viewer = User::factory().create().current_team_id(team.id).await?;
    viewer
        .teams()
        .attach((team.id, joined!(Membership { role: TeamRole::Viewer })))
        .await?;
    Ok(viewer)
}

#[laravel::test]
async fn signing_out_everywhere_keeps_the_address_of_the_person_out_of_the_diary(
    app: Application,
) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    app.delete("/settings/security/sessions")
        .signed_in_as(&owner)
        .await
        .assert_redirect_to("/login");
    let viewer = viewer_of(&team).await?;
    let page = app.get("/audit?q=sessions.revoke").acting_as(&viewer).await;
    let page = page.assert_ok().assert_inertia();
    let entries = page.page().props["entries"].clone();
    assert_eq!(entries[0]["actor_name"], json!(owner.name));
    assert!(!entries.to_string().contains(&owner.email), "{entries}");
    Ok(())
}

/// Rows from before the change lose the address, and rows about something else keep their target.
#[laravel::test]
async fn old_rows_lose_the_address_too(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    for action in ["two_factor.enable", "two_factor.disable", "login", "sessions.revoke"] {
        AuditLog::user(&owner, action, &owner.email, "succeeded", None).await?;
    }
    AuditLog::user(&owner, "site.create", "shop.test", "succeeded", None).await?;
    laravel::db::transaction(async |tx| diary_names::migrate(tx).await).await?;
    let kept = AuditLog::query().order_by(AuditLog::id).pluck(AuditLog::target).await?;
    assert_eq!(kept, ["", "", "", "", "shop.test"]);
    let viewer = viewer_of(&team).await?;
    let search = async |words: &str| {
        let page = app.get(format!("/audit?q={words}")).acting_as(&viewer).await;
        page.assert_ok().assert_inertia().page().props["entries"].clone()
    };
    let all = search("").await;
    assert_eq!(all.as_array().or_abort(500)?.len(), 5);
    assert!(!all.to_string().contains(&owner.email), "{all}");
    assert_eq!(search(&owner.email).await, json!([]));
    assert_eq!(search("shop.test").await[0]["target"], "shop.test");
    Ok(())
}

/// During an update the release before this one still answers, and it writes the address into new rows.
#[laravel::test]
async fn a_row_written_during_an_update_shows_no_address(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    laravel::db::transaction(async |tx| diary_names::migrate(tx).await).await?;
    for action in ["two_factor.enable", "two_factor.disable", "login", "sessions.revoke"] {
        AuditLog::user(&owner, action, &owner.email, "succeeded", None).await?;
    }
    AuditLog::user(&owner, "site.create", "shop.test", "succeeded", None).await?;
    let viewer = viewer_of(&team).await?;
    for page in ["/", "/audit"] {
        app.get(page)
            .acting_as(&viewer)
            .await
            .assert_ok()
            .assert_see("shop.test")
            .assert_dont_see(&owner.email);
    }
    let search = async |words: &str| {
        let page = app.get(format!("/audit?q={words}")).acting_as(&viewer).await;
        page.assert_ok().assert_inertia().page().props["entries"].clone()
    };
    assert_eq!(search(&owner.email).await, json!([]));
    assert_eq!(search("sessions.revoke").await[0]["target"], "");
    assert_eq!(search("shop.test").await[0]["target"], "shop.test");
    Ok(())
}

#[laravel::test]
async fn a_search_counts_ten_words_and_asks_the_same_for_one_or_many(app: Application) -> laravel::Result<()> {
    let (owner, _) = support::owner().await?;
    AuditLog::user(&owner, "server.create", "web-1", "succeeded", None).await?;
    AuditLog::user(&owner, "server.create", "web-2", "succeeded", None).await?;
    let asked = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&asked);
    laravel::db::listen(move |_| {
        counter.fetch_add(1, Ordering::SeqCst);
    });
    let search = async |words: &str| -> laravel::Result<(usize, usize)> {
        let before = asked.load(Ordering::SeqCst);
        let page = app
            .get(format!("/audit?q={}", words.replace(' ', "+")))
            .acting_as(&owner)
            .await;
        let entries = page.assert_ok().assert_inertia().page().props["entries"].clone();
        let found = entries.as_array().or_abort(500)?.len();
        Ok((found, asked.load(Ordering::SeqCst) - before))
    };
    // The first visit also notes when they were last active.
    search("web").await?;
    let (found, one) = search("web-1").await?;
    assert_eq!(found, 1);
    let ten = "s e r v c a t w b .";
    assert_eq!(search(ten).await?, (2, one));
    assert_eq!(search(&format!("{ten} nowhere")).await?.0, 2, "the eleventh word");
    // A word that stands there twice takes no place of another one.
    assert_eq!(search("s S s S s S s S s S s S web-1").await?.0, 1);
    assert_eq!(search("web-1 nowhere").await?.0, 0);
    assert_eq!(search(&format!("web-1{}nowhere", " ".repeat(200))).await?.0, 1);
    Ok(())
}

/// An AI client can ask for a tool that has the name of such a row. That row is about a site.
#[laravel::test]
async fn a_row_of_an_ai_client_keeps_its_target(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    create!(AuditLog {
        team_id: team.id,
        actor_type: ActorType::Agent,
        actor_name: "agent",
        action: "login",
        target: "shop.test",
        result: "failed",
        meta: json!({"via": "mcp", "reason": "unknown_tool"}),
    })
    .await?;
    laravel::db::transaction(async |tx| diary_names::migrate(tx).await).await?;
    for page in ["/audit", "/audit?q=shop.test"] {
        let page = app.get(page).acting_as(&owner).await;
        let entries = page.assert_ok().assert_inertia().page().props["entries"].clone();
        assert_eq!(entries[0]["target"], "shop.test", "{entries}");
    }
    Ok(())
}
