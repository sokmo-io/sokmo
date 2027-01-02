//! The way back to a site's own database after Sokmo tried to close its login. An answer can be lost, so the login is
//! opened again before the app gets the address.

use std::net::IpAddr;

use laravel::validation::invalid;
use sokmo_engine::agent::RemoteDatabase;

use super::{contents, keep_own_database, uses_own_database, with_pending_url};
use crate::actions::{database_logins, databases};
use crate::models::{Runtime, Server, ServerStatus, Site};
use crate::services::{commands, remote::Remote};

const NO_LOGIN: &str = "Sokmo tried to close the login of this site in its own database and has to open it again first. \
                        Enter the whole address that Sokmo made, with its user and password, in DATABASE_URL.";

const CUT_OFF: &str = "The last change of DATABASE_URL was cut off, so Sokmo does not know which database the app uses. \
                       Retry that change, or save the address from before it. Then enter this one.";

const OLD_PASSWORD: &str = "This address does not have the last password that the site's own database had. Enter the \
                            last address that Sokmo made, with its password, in DATABASE_URL.";

/// Like [`keep_own_database`], but a login that may be closed comes first. The new address waits for the job then.
/// `before` is the site without this change.
pub(super) async fn keep_or_wait(site: &mut Site, before: &Site) -> laravel::Result<bool> {
    if !leads_back(site).await? {
        return keep_own_database(site).await;
    }
    // Every write to `.env` brings the pending address while a switch is open, also before the login is.
    if before.database_switch_open && before.pending_database_url.as_deref() != site.pending_database_url.as_deref() {
        invalid!(key => CUT_OFF);
    }
    let Some(login) = login(site).await? else {
        invalid!(key => NO_LOGIN);
    };
    let retired = before.environment_retired.as_deref().map_or("", String::as_str);
    let php = site.runtime == Runtime::Php;
    // Sokmo may have replaced the older one because somebody else knew it.
    if database_logins::last_password(retired, php, login.address, &site.database_name())
        .is_some_and(|last| last != login.password)
    {
        invalid!(key => OLD_PASSWORD);
    }
    Ok(false)
}

/// Opens the login that the app is about to use again. `false`: Sokmo never tried to close it.
pub(crate) async fn open_own_login(remote: &dyn Remote, site: &Site) -> Result<bool, String> {
    let unknown = |error: laravel::Error| {
        error
            .downcast_ref::<laravel::validation::InvalidInput>()
            .and_then(|refused| refused.errors().get("key")?.first().cloned())
            .unwrap_or_else(|| "Sokmo could not check DATABASE_URL. Nothing was changed. Retry.".to_owned())
    };
    if !leads_back(site).await.map_err(unknown)? {
        return Ok(false);
    }
    let mut login = login(site).await.map_err(unknown)?.ok_or(NO_LOGIN)?;
    match login.open(remote, site).await {
        Ok(()) => Ok(true),
        Err(error) if error.is::<databases::WaitsForRestart>() => Err(error.to_string()),
        Err(error) => {
            tracing::warn!(site_id = site.id, %error, "could not open a database login again");
            Err(format!(
                "Sokmo tried to close the login of this site on {} before and could not open it again, so the app was \
                 not changed. Check the page of that server, then retry.",
                login.host.name
            ))
        }
    }
}

/// The way back did not work and the app has its other database again, so the login ends again. `database_login_open`
/// stays: the next change closes it once more and forgets the database, also when no answer comes now.
pub(crate) async fn close_own_login(remote: &dyn Remote, site: &Site) {
    let closed = async {
        let host = databases::host(site).await?;
        let connection = remote.connect(&host).await?;
        databases::revoke(&connection, site.database_identity()).await
    };
    if let Err(error) = closed.await {
        tracing::warn!(site_id = site.id, %error, "could not close a database login after a failed way back");
    }
}

async fn leads_back(site: &Site) -> laravel::Result<bool> {
    if !site.database_login_open {
        return Ok(false);
    }
    let environment = match site.pending_database_url {
        Some(_) => with_pending_url(site),
        None => contents(site).to_owned(),
    };
    uses_own_database(site, &environment).await
}

/// What the database server has to open.
struct Login {
    host: Server,
    password: String,
    source: IpAddr,
    address: IpAddr,
    public: bool,
}

/// `None` when the new address is not the one that Sokmo made.
async fn login(site: &Site) -> laravel::Result<Option<Login>> {
    let app = Server::find_or_fail(site.server_id).await?;
    let host = databases::host(site).await?;
    let url = site.pending_database_url.as_deref();
    let Some(((source, address, public), url)) = databases::endpoints(site, &app, &host).zip(url) else {
        return Ok(None);
    };
    let php = site.runtime == Runtime::Php;
    let password = database_logins::password_at(url, php, address, &site.database_name());
    Ok(password.map(|password| Login {
        host,
        password,
        source,
        address,
        public,
    }))
}

impl Login {
    async fn open(&mut self, remote: &dyn Remote, site: &Site) -> laravel::Result<()> {
        let host = &mut self.host;
        if host.known_status() != ServerStatus::Ready || host.switch_holds_work() {
            return Err(laravel::Error::msg("the database server is not ready"));
        }
        let grant = RemoteDatabase::Grant {
            site: site.database_identity(),
            password: self.password.clone(),
            source: self.source,
            address: self.address,
            public: self.public,
        };
        let connection = remote.connect(host).await?;
        let answer = commands::capture(&*connection.runner, &grant.command()?).await?;
        if let Some(waits) = databases::restart_first(host, site.database_program(), Some(&answer), "retry").await? {
            return Err(waits.into());
        }
        if !answer.succeeded {
            // What it printed can name more than a log should.
            return Err(laravel::Error::msg(format!("the server answered with {}", answer.exit)));
        }
        Ok(())
    }
}
