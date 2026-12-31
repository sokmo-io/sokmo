//! What the recovery file says of the settings that somebody added to the panel's `.env`, and of passkeys.

use std::fs;

use app::services::own_settings::SettingsFile;
use laravel::model::update;
use laravel::testing::prelude::*;

use super::panel_copies::{download, page, plan, turned_on};

const KEY: &str = "base64:QkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkI=";
const PREVIOUS: &str = "base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

fn panel() -> Application {
    app::testing::configure()
        .with_envs([
            ("SOKMO_STORAGE_ALLOW_PRIVATE_ENDPOINTS", "true"),
            ("APP_KEY", KEY),
            ("APP_PREVIOUS_KEYS", PREVIOUS),
            ("APP_CIPHER", "aes-256-cbc"),
        ])
        .create()
}

const LIST: &str = "You also changed or added these settings";
const MAIL: &str = "APP_NAME=Sokmo\nMAIL_MAILER=resend\nRESEND_API_KEY=re_made_up\nMAIL_FROM_NAME=\"Made Up\"\n";

#[laravel::test(app = panel)]
async fn the_file_names_the_settings_somebody_added_and_never_their_values(app: Application) -> laravel::Result<()> {
    let folder = tempfile::tempdir()?;
    let settings = folder.path().join(".env");
    fs::write(&settings, MAIL)?;
    app.swap(SettingsFile::at(&settings));
    let world = turned_on(app).await?;
    let file = download(&world).await;
    let (_, list) = file.split_once(LIST).expect("the list");
    let (list, _) = list.split_once("# 6.").unwrap();
    for needed in [
        "\n#      MAIL_FROM_NAME\n#      MAIL_MAILER\n#      RESEND_API_KEY\n",
        "password manager",
    ] {
        assert!(list.contains(needed), "{needed}");
    }
    assert!(!list.contains("APP_NAME"));
    for value in ["re_made_up", "Made Up", "=resend"] {
        assert!(!file.contains(value), "{value}");
    }
    Ok(())
}

#[laravel::test(app = panel)]
async fn without_settings_of_ones_own_the_file_has_no_list(app: Application) -> laravel::Result<()> {
    let folder = tempfile::tempdir()?;
    let settings = folder.path().join(".env");
    app.swap(SettingsFile::at(&settings));
    let world = turned_on(app).await?;
    for text in ["", "APP_NAME=Sokmo\nAPP_URL=https://panel.example.com\nSMS_FROM=\n"] {
        fs::write(&settings, text)?;
        let file = download(&world).await;
        assert!(!file.contains(LIST) && !file.contains("password manager"));
        assert!(file.contains(&format!("#   APP_KEY={KEY}\n#   APP_CIPHER=aes-256-cbc\n")));
        assert!(file.contains(&format!("#   APP_PREVIOUS_KEYS={PREVIOUS}\n#\n# 6. Bring the copy in")));
    }
    // What cannot be read is not an empty list.
    app_cannot_read(&world.app, folder.path());
    assert_eq!(page(&world, &world.owner).await["settings_unreadable"], true);
    let file = download(&world).await;
    assert!(file.contains("Sokmo could not read its settings"));
    assert!(file.contains("Leave out settings for the queue"));
    assert_eq!(page(&world, &world.owner).await["settings_unreadable"], true);
    Ok(())
}

/// A folder in place of the file.
fn app_cannot_read(app: &Application, folder: &std::path::Path) {
    app.swap(SettingsFile::at(folder));
}

#[laravel::test(app = panel)]
async fn other_names_ask_for_a_new_file_and_other_values_do_not(app: Application) -> laravel::Result<()> {
    let folder = tempfile::tempdir()?;
    let settings = folder.path().join(".env");
    app.swap(SettingsFile::at(&settings));
    let world = turned_on(app).await?;
    let outdated = async || page(&world, &world.owner).await["file_outdated"].clone();
    // Before there is a file, none is too old.
    fs::write(&settings, MAIL)?;
    assert_eq!(outdated().await, json!(null));
    download(&world).await;
    assert_eq!(outdated().await, json!(null));
    fs::write(&settings, MAIL.replace("re_made_up", "re_another"))?;
    assert_eq!(outdated().await, json!(null));
    fs::write(&settings, format!("{MAIL}SOKMO_ACME_EMAIL=ops@example.com\n"))?;
    assert_eq!(outdated().await, "settings");
    download(&world).await;
    assert_eq!(outdated().await, json!(null));
    // Also when one goes, or all.
    fs::write(&settings, MAIL)?;
    assert_eq!(outdated().await, "settings");
    fs::write(&settings, "")?;
    assert_eq!(outdated().await, "settings");
    // Nobody knows what is in it now, so nobody says that it changed.
    app_cannot_read(&world.app, folder.path());
    assert_eq!(outdated().await, json!(null));
    Ok(())
}

/// The version before this one kept a fingerprint of the keys alone.
#[laravel::test(app = panel)]
async fn a_file_from_before_is_too_old_only_with_settings_of_ones_own(app: Application) -> laravel::Result<()> {
    let folder = tempfile::tempdir()?;
    let settings = folder.path().join(".env");
    app.swap(SettingsFile::at(&settings));
    let world = turned_on(app).await?;
    download(&world).await;
    let mut plan = plan().await?;
    let parts = [plan.public_key.as_str(), "aes-256-cbc", KEY, PREVIOUS];
    update!(plan {
        file_keys: Some(fingerprint_of_before(&parts))
    })
    .await?;
    let outdated = async || page(&world, &world.owner).await["file_outdated"].clone();
    assert_eq!(outdated().await, json!(null));
    fs::write(&settings, MAIL)?;
    assert_eq!(outdated().await, "settings");
    Ok(())
}

fn fingerprint_of_before(parts: &[&str]) -> String {
    use sha2::{Digest, Sha256};

    let mut sum = Sha256::new();
    for part in parts {
        sum.update(part.len().to_be_bytes());
        sum.update(part);
    }
    hex::encode(sum.finalize())
}

#[laravel::test(app = panel)]
async fn the_file_says_what_to_do_when_a_passkey_does_not_work(app: Application) -> laravel::Result<()> {
    let world = turned_on(app).await?;
    let file = download(&world).await;
    let (_, step) = file.split_once("# 7. ").unwrap();
    let (step, _) = step.split_once("# 8. ").unwrap();
    for needed in ["passkey", "address", "sudo sokmo-rescue <email> --second-factor\n"] {
        assert!(step.contains(needed), "{needed}");
    }
    Ok(())
}
