//! Laravel for PHP reads `DB_URL` first and then the parts, so `DATABASE_URL` can hold another server. The tunnel ends
//! only at the site's own database server.

use std::net::IpAddr;

use app::actions::{databases::tunnel_address, site_keys};
use app::jobs::SyncSiteKeys;
use app::models::{
    LoginAccess, Membership, PHP_PROGRAM, Runtime, Server, ServerRole, SetupStatus, Site, SiteDatabaseLogin, Team,
    TeamRole, User,
};
use app::services::remote::Remote;
use laravel::model::{create, joined, update};
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use sokmo_engine::{FakeResponse, FakeRunner};

use super::ssh_access::key_on_three_sites;
use crate::support::{self, SignsIn as _};

const OWN: &str = "10.2.4.5";
const OWN_V6: &str = "2001:db8::9";
const OTHER: &str = "DATABASE_URL=postgres://other:secret@198.51.100.7:5432/orders\n";

async fn put_on_database_server(site: &mut Site, team: &Team) -> laravel::Result<()> {
    let host = Server::factory()
        .recycle(team)
        .create()
        .role(ServerRole::Database)
        .ip_address(OWN_V6.parse::<IpAddr>().unwrap())
        .private_ip_address(Some(OWN.parse::<IpAddr>().unwrap()))
        .await?;
    update!(site {
        runtime: Runtime::Php,
        php_version: "8.4",
        binary_name: PHP_PROGRAM,
        database: "server",
        database_server_id: Some(host.id),
        database_network: Some("private"),
        setup_status: SetupStatus::Ok,
    })
    .await?;
    Ok(())
}

/// A PHP site with a key, with its database on another server.
async fn php_site(app: &Application) -> laravel::Result<(FakeRunner, User, Site)> {
    let runner = support::FakeRemote::new().install(app);
    runner.on_key(
        "agent.version",
        FakeResponse::ok().stdout("sokmo-agent 0.21.0 protocol 1 configured"),
    );
    let (owner, team) = support::owner().await?;
    let (_, mut sites) = key_on_three_sites(&owner, &team).await?;
    let mut site = sites.swap_remove(0);
    put_on_database_server(&mut site, &team).await?;
    Ok((runner, owner, site))
}

/// The addresses that went to the app server for the tunnel.
fn sent(runner: &FakeRunner) -> Vec<Value> {
    let lists = runner
        .history()
        .into_iter()
        .filter(|command| command.key == "site.keys");
    let read = |stdin: Vec<u8>| serde_json::from_slice::<Value>(&stdin).unwrap()["database_address"].clone();
    lists.map(|command| read(command.stdin.unwrap())).collect()
}

#[laravel::test]
async fn the_server_and_the_page_get_the_address_of_the_own_database(app: Application) -> laravel::Result<()> {
    let (runner, owner, mut site) = php_site(&app).await?;
    let name = site.database_name();
    update!(site {
        environment: format!("{OTHER}DB_URL=postgres://{name}:secret@{OWN}:5432/{name}\n"),
        ssh_keys_version: 2,
    })
    .await?;

    let remote = laravel::resolve::<dyn Remote>().await?;
    site_keys::sync(&*remote, &site).await?;
    assert_eq!(sent(&runner), [OWN]);

    let server = Server::find_or_fail(site.server_id).await?;
    let page = async || {
        app.get(format!("/sites/{}", site.public_id))
            .acting_as(&owner)
            .await
            .assert_inertia()
    };
    page()
        .await
        .equals(
            "ssh_access.database_tunnel",
            format!("ssh -N -L 5433:{OWN}:5432 {}@{}", site.unix_user(), server.ip_address),
        )
        .equals("ssh_access.database_elsewhere", false)
        .equals("ssh_access.database_waits", false);

    // The person has a key, and the server does not have the latest list.
    let mut site = Site::find_or_fail(site.id).await?;
    update!(site { ssh_keys_version: 3 }).await?;
    page()
        .await
        .equals("ssh_access.database_tunnel", Value::Null)
        .equals("ssh_access.database_elsewhere", false)
        .equals("ssh_access.database_waits", true);
    let colleague = User::factory().create().current_team_id(site.team_id).await?;
    let role = TeamRole::Admin;
    colleague
        .teams()
        .attach((site.team_id, joined!(Membership { role })))
        .await?;
    app.get(format!("/sites/{}", site.public_id))
        .acting_as(&colleague)
        .await
        .assert_inertia()
        .equals("ssh_access.database_waits", false);

    update!(site {
        environment: OTHER,
        ssh_keys_version: 2,
    })
    .await?;
    page()
        .await
        .equals("ssh_access.database_tunnel", Value::Null)
        .equals("ssh_access.database_elsewhere", true);
    // Sokmo closes the login now, or the site has no database of Sokmo: neither is about an address.
    update!(site {
        database_revoking_at: laravel::now()
    })
    .await?;
    page().await.equals("ssh_access.database_elsewhere", false);
    update!(site {
        database: "none",
        database_revoking_at: None::<laravel::time::Timestamp>,
        database_server_id: None::<u64>,
        database_network: None::<String>,
    })
    .await?;
    page().await.equals("ssh_access.database_elsewhere", false);
    // A site that has its database beside it always has a tunnel, and needs only a key.
    update!(site {
        database: "local",
        database_server_id: None::<u64>,
        database_network: None::<String>,
        ssh_keys_version: 3,
    })
    .await?;
    page()
        .await
        .equals("ssh_access.database_tunnel", Value::Null)
        .equals("ssh_access.database_elsewhere", false);
    Ok(())
}

#[laravel::test]
async fn a_tunnel_never_leads_to_the_server_of_somebody_else(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    put_on_database_server(&mut site, &team).await?;
    let name = site.database_name();
    let own = format!("postgres://{name}:secret@{OWN}:5432/{name}");
    // The same name on another server, from the time before the site moved to Sokmo.
    let copy = format!("postgres://{name}:secret@198.51.100.7:5432/{name}");
    let parts = |host: &str| format!("DB_CONNECTION=pgsql\nDB_HOST={host}\nDB_DATABASE={name}\n");
    for (environment, found) in [
        (format!("DATABASE_URL={own}\nDB_URL=\"${{DATABASE_URL}}\"\n"), Some(OWN)),
        (format!("DATABASE_URL=\"{own}?sslmode=require\"\n"), Some(OWN)),
        (format!("{OTHER}DB_URL={own}\n"), Some(OWN)),
        (format!("{OTHER}DB_URL=pgsql://{name}:secret@{OWN}/{name}\n"), Some(OWN)),
        (format!("{OTHER}{}", parts(OWN)), Some(OWN)),
        (format!("{OTHER}DB_URL=\n{}", parts(OWN)), Some(OWN)),
        (format!("DATABASE_URL={copy}\nDB_URL={own}\n"), Some(OWN)),
        (format!("DATABASE_URL={copy}\n{}", parts(OWN)), Some(OWN)),
        // Laravel before 11 reads the first one.
        (format!("DATABASE_URL={own}\nDB_URL={copy}\n"), Some(OWN)),
        (format!("DATABASE_URL={own}\n{}", parts("198.51.100.7")), Some(OWN)),
        (
            format!("DATABASE_URL={own}\nDB_URL=postgres://{name}:secret@db.example.com/{name}\n"),
            Some(OWN),
        ),
        // The way in is the same for each database of the server.
        (
            format!("{OTHER}DB_URL=postgres://{name}:secret@{OWN}:5432/orders\n"),
            Some(OWN),
        ),
        (
            format!("DATABASE_URL={own} # from Sokmo\nDB_URL=\"${{DATABASE_URL}}\"\n"),
            Some(OWN),
        ),
        (format!("{OTHER}DB_URL=\"{own}\" # ours\n"), Some(OWN)),
        // The other address of the same server, which it did not open for this site.
        (
            format!("{OTHER}DB_URL=postgres://{name}:secret@[{OWN_V6}]:5432/{name}\n"),
            None,
        ),
        (format!("{OTHER}{}", parts(OWN_V6)), None),
        (
            format!("{OTHER}DB_URL=postgres://{name}:secret@[2001:db8::7]:5432/{name}\n"),
            None,
        ),
        (format!("DATABASE_URL={copy}\n"), None),
        (OTHER.to_owned(), None),
        (format!("{OTHER}DB_URL=\"${{REPORTS_URL}}\"\n"), None),
        (
            format!("{OTHER}DB_URL=postgres://{name}:secret@{OWN}:22/{name}\n"),
            None,
        ),
        (format!("{OTHER}DB_URL=mysql://{name}:secret@{OWN}/{name}\n"), None),
        (
            format!("{OTHER}DB_URL=postgres://{name}:secret@127.0.0.1:5432/{name}\n"),
            None,
        ),
        (
            format!("{OTHER}DB_URL=postgres://{name}:secret@db.example.com/{name}\n"),
            None,
        ),
        // The option decides, and this is the socket of the app server.
        (format!("DATABASE_URL={own}?host=/var/run/postgresql\n"), None),
        (String::new(), None),
    ] {
        update!(site {
            environment: environment.as_str()
        })
        .await?;
        let expected = found.map(|address| address.parse().unwrap());
        assert_eq!(tunnel_address(&site).await?, expected, "{environment}");
    }

    // Over the internet it is the public address, and only that one.
    update!(site {
        database_network: Some("public")
    })
    .await?;
    for (environment, found) in [
        (
            format!("{OTHER}DB_URL=postgres://{name}:secret@[{OWN_V6}]:5432/{name}\n"),
            Some(OWN_V6),
        ),
        (format!("{OTHER}{}", parts(OWN_V6)), Some(OWN_V6)),
        (format!("DATABASE_URL={own}\n"), None),
    ] {
        update!(site {
            environment: environment.as_str()
        })
        .await?;
        let expected = found.map(|address| address.parse().unwrap());
        assert_eq!(tunnel_address(&site).await?, expected, "{environment}");
    }

    // The app went to another database, and its old login is still to close.
    let environment = format!("DATABASE_URL={own}\nDB_URL=\"${{DATABASE_URL}}\"\n");
    for (pending, open) in [(Some(own.as_str()), false), (None, true), (None, false)] {
        update!(site {
            environment: environment.as_str(),
            database_network: Some("private"),
            pending_database_url: pending,
            database_login_open: open,
        })
        .await?;
        let there = pending.is_none() && !open;
        assert_eq!(tunnel_address(&site).await?.is_some(), there, "{pending:?} {open}");
    }
    Ok(())
}

#[laravel::test]
async fn rust_and_go_have_only_the_address_in_database_url(_app: Application) -> laravel::Result<()> {
    let (_, team) = support::owner().await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    put_on_database_server(&mut site, &team).await?;
    let name = site.database_name();
    let address = |host: &str, database: &str| format!("postgres://{name}:secret@{host}:5432/{database}");
    for runtime in [Runtime::Rust, Runtime::Go] {
        for (first, second, found) in [
            (address(OWN, &name), address("198.51.100.7", &name), true),
            (address(OWN, "orders"), address("198.51.100.7", &name), true),
            (address("198.51.100.7", &name), address(OWN, &name), false),
        ] {
            update!(site {
                runtime,
                environment: format!("DATABASE_URL={first}\nDB_URL={second}\n"),
            })
            .await?;
            let expected = found.then(|| OWN.parse().unwrap());
            assert_eq!(tunnel_address(&site).await?, expected, "{runtime:?} {first}");
        }
    }
    Ok(())
}

#[laravel::test]
async fn the_login_comes_from_the_key_that_gave_the_tunnel(app: Application) -> laravel::Result<()> {
    let (_, owner, mut site) = php_site(&app).await?;
    let name = site.database_name();
    let near = |password: &str| Some(format!("postgres://{name}:{password}@127.0.0.1:5433/{name}"));
    let far = "postgres://other:secret@198.51.100.7:5432/orders";
    for (environment, tunnel, url) in [
        (
            format!("{OTHER}DB_URL=postgres://{name}:mine@{OWN}:5432/{name}\n"),
            true,
            near("mine"),
        ),
        (
            format!(
                "{OTHER}DB_CONNECTION=pgsql\nDB_HOST={OWN}\nDB_DATABASE={name}\nDB_USERNAME={name}\nDB_PASSWORD='p/s @1'\n"
            ),
            true,
            near("p%2Fs%20%401"),
        ),
        // Laravel takes the parts as they are written, also when one looks encoded.
        (
            format!(
                "{OTHER}DB_CONNECTION=pgsql\nDB_HOST={OWN}\nDB_DATABASE={name}\nDB_USERNAME={name}\nDB_PASSWORD=a%2Fb\n"
            ),
            true,
            near("a%252Fb"),
        ),
        (
            format!("DATABASE_URL=postgres://{name}:mine@{OWN}:5432/{name}\nDB_URL={far}\n"),
            true,
            near("mine"),
        ),
        // Without a tunnel it is what the app reads first.
        (
            format!("DATABASE_URL=postgres://b:c@203.0.113.8:5432/d\nDB_URL={far}\n"),
            false,
            Some(far.to_owned()),
        ),
    ] {
        update!(site {
            environment: environment.as_str()
        })
        .await?;
        let login = app
            .post(format!("/sites/{}/database/login", site.public_id))
            .signed_in_as(&owner)
            .json(json!({"purpose": "copy"}))
            .await
            .assert_ok()
            .json();
        assert_eq!(tunnel_address(&site).await?.is_some(), tunnel, "{environment}");
        assert_eq!(login["tunnel"], tunnel, "{environment}");
        assert_eq!(login["url"].as_str().map(str::to_owned), url, "{environment}");
    }
    Ok(())
}

#[laravel::test]
async fn beside_the_site_each_address_of_the_server_is_the_same_database(app: Application) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let mut site = Site::factory().recycle(&team).create().await?;
    let server = Server::find_or_fail(site.server_id).await?;
    let name = site.database_name();
    let local = format!("DATABASE_URL=postgres://{name}:near@127.0.0.1:5432/{name}\n");
    for (address, password) in [
        (server.ip_address.to_string(), "mine"),
        ("localhost".to_owned(), "mine"),
        // Somebody else's, so the local one is the one that the tunnel opens.
        ("198.51.100.7".to_owned(), "near"),
    ] {
        update!(site {
            runtime: Runtime::Php,
            php_version: "8.4",
            binary_name: PHP_PROGRAM,
            database: "local",
            setup_status: SetupStatus::Ok,
            environment: format!("{local}DB_URL=postgres://{name}:mine@{address}:5432/{name}\n"),
        })
        .await?;
        let login = app
            .post(format!("/sites/{}/database/login", site.public_id))
            .signed_in_as(&owner)
            .json(json!({"purpose": "copy"}))
            .await
            .assert_ok()
            .json();
        assert_eq!(login["tunnel"], true, "{address}");
        assert_eq!(
            login["url"],
            format!("postgres://{name}:{password}@127.0.0.1:5433/{name}"),
            "{address}"
        );
    }
    Ok(())
}

#[laravel::test]
async fn a_change_of_the_address_reaches_the_server(app: Application) -> laravel::Result<()> {
    let (runner, owner, mut site) = php_site(&app).await?;
    let name = site.database_name();
    let own = format!("postgres://{name}:secret@{OWN}:5432/{name}");
    let far = "postgres://other:secret@198.51.100.7:5432/orders";
    let parts = format!("DB_CONNECTION=pgsql\nDB_HOST=198.51.100.7\nDB_DATABASE={name}\n");
    for (environment, key, value, address) in [
        (
            format!("{OTHER}DB_URL={far}\n"),
            "DB_URL",
            own.as_str(),
            Some(json!(OWN)),
        ),
        (format!("{OTHER}DB_URL={own}\n"), "DB_URL", far, Some(Value::Null)),
        (format!("{OTHER}{parts}"), "DB_HOST", OWN, Some(json!(OWN))),
        // The tunnel stays where it is.
        (format!("{OTHER}DB_URL={own}\n"), "MAIL_HOST", "mail.example.com", None),
    ] {
        let queue = laravel::queue::fake();
        site = Site::find_or_fail(site.id).await?;
        update!(site {
            environment: environment.as_str(),
            environment_changes: Vec::<String>::new(),
            environment_error: None::<String>,
        })
        .await?;
        let before = (site.ssh_keys_version, sent(&runner).len());
        app.post(format!("/sites/{}/environment", site.public_id))
            .signed_in_as(&owner)
            .json(json!({"key": key, "value": value}))
            .await
            .assert_redirect();
        // Saved together with the change, so it is not lost when the job is.
        let saved = Site::find_or_fail(site.id).await?;
        let changed = address.is_some();
        assert_eq!(saved.ssh_keys_version > before.0, changed, "{key}");

        app.job(support::environment_job(&site).await?).await.assert_succeeded();
        queue.assert_pushed_times::<SyncSiteKeys>(usize::from(changed));
        app.job(SyncSiteKeys { site_id: site.id }).await.assert_succeeded();
        assert_eq!(
            sent(&runner)[before.1..],
            address.into_iter().collect::<Vec<_>>(),
            "{key}"
        );
        let done = Site::find_or_fail(site.id).await?;
        assert_eq!(done.ssh_keys_synced_version, done.ssh_keys_version);
    }
    Ok(())
}

#[laravel::test]
async fn a_login_of_a_person_can_go_without_a_tunnel(app: Application) -> laravel::Result<()> {
    let (runner, owner, mut site) = php_site(&app).await?;
    let mut host = Server::find_or_fail(site.database_server_id.unwrap()).await?;
    let keys = app::services::ssh_keys::generate("sokmo@test")?;
    update!(host {
        ssh_user: "sokmo",
        agent_private_key: &keys.private_key,
    })
    .await?;
    update!(site { environment: OTHER }).await?;
    let login = create!(SiteDatabaseLogin {
        site_id: site.id,
        label: "Report",
        username: format!("{}_report", site.database_name()),
        access: LoginAccess::Read,
        ready_at: laravel::now(),
    })
    .await?;
    let logins = format!("/sites/{}/database/logins", site.public_id);

    let refused = app
        .post(&logins)
        .signed_in_as(&owner)
        .json(json!({"label": "Jo", "access": "read"}))
        .await;
    refused
        .assert_status(422)
        .assert_see("does not use the address of this database");
    app.get(format!("/sites/{}/database", site.public_id))
        .acting_as(&owner)
        .await
        .assert_inertia()
        .equals("database_logins.logins.0.label", "Report");
    // While Sokmo closes the whole database for the app, nobody changes a login in it.
    for (revoking, shown) in [(Some(laravel::now()), false), (None, true)] {
        update!(site {
            database_revoking_at: revoking
        })
        .await?;
        let page = app
            .get(format!("/sites/{}/database", site.public_id))
            .acting_as(&owner)
            .await;
        let page = page.assert_inertia();
        if shown {
            page.equals("database_logins.logins.0.label", "Report");
        } else {
            page.equals("database_logins", Value::Null);
        }
    }
    app.delete(format!("{logins}/{}", login.public_id))
        .signed_in_as(&owner)
        .await
        .assert_redirect()
        .assert_valid(&["login"]);
    assert_eq!(SiteDatabaseLogin::query().count().await?, 0);
    let asked = runner.keys();
    let about: Vec<_> = asked.iter().filter(|key| key.contains("login")).collect();
    assert_eq!(about.len(), 1, "{asked:?}");
    Ok(())
}

#[path = "../../database/migrations/2026_12_30_000699_send_the_database_tunnels_once_more.rs"]
mod send_once_more;

#[laravel::test]
async fn the_upgrade_sends_the_address_to_the_servers_that_may_have_a_wrong_one(
    _app: Application,
) -> laravel::Result<()> {
    let (owner, team) = support::owner().await?;
    let (_, mut sites) = key_on_three_sites(&owner, &team).await?;
    // The last one has no key.
    sites.push(Site::factory().recycle(&team).create().await?);
    for at in [0, 1, 3] {
        put_on_database_server(&mut sites[at], &team).await?;
    }
    let rust = &mut sites[1];
    update!(rust { runtime: Runtime::Rust }).await?;
    // Its database is beside it, so its tunnel was never wrong.
    let beside = &mut sites[2];
    update!(beside {
        runtime: Runtime::Php,
        php_version: "8.4",
        binary_name: PHP_PROGRAM,
    })
    .await?;
    laravel::db::transaction(async |tx| send_once_more::migrate(tx).await).await?;
    let mut waits = Vec::new();
    for site in &sites {
        let site = Site::find_or_fail(site.id).await?;
        waits.push(site.ssh_keys_version > site.ssh_keys_synced_version);
    }
    assert_eq!(waits, [true, true, false, false]);
    Ok(())
}
