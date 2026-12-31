use laravel::head::{self, Head};
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::http::server_security::Fleet;
use crate::models::{Server, Team, TeamRole, User, team_access};

/// The security of all servers.
pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    let team = Team::current(&user).await?;
    let can_manage = team_access(&user, team.id, TeamRole::can_manage).await?.allowed();
    let servers = Server::query()
        .filter(Server::team_id.eq(team.id) & Server::host_key.is_not_null())
        .filter(Server::with_status(crate::models::ServerStatus::Ready))
        .order_by(Server::name.asc())
        .order_by(Server::id.asc())
        .get()
        .await?;
    head::merge(Head::new().title("Security of the servers"));
    Ok(inertia::render(
        "Servers/Security",
        props! {
            fleet => Fleet::of(servers, can_manage).await?,
            can_manage,
        },
    ))
}

/// A look that a person asks for.
pub mod looks {
    use laravel::db::{self, Json};
    use laravel::model::row;
    use laravel::prelude::*;
    use laravel::validation::invalid;

    use crate::actions::security;
    use crate::jobs::LookAtSecurity;
    use crate::models::{Server, ServerPolicy, ServerSecurity, User};

    pub async fn store(Authenticated(user): Authenticated<User>, server: Server) -> laravel::Result<Redirect> {
        user.authorize(ServerPolicy::provision, &server).await?;
        if !server.settled() || !security::supported(&server) {
            invalid!(security => "This server cannot answer yet.");
        }
        db::transaction(async |_| {
            ServerSecurity::upsert(
                row!([ServerSecurity {
                    server_id: server.id,
                    memory: Json(serde_json::json!({})),
                    requested_at: Some(laravel::now().timestamp()),
                }]),
                [ServerSecurity::server_id],
                (ServerSecurity::requested_at,),
            )
            .await?;
            LookAtSecurity { server_id: server.id }.dispatch().await?;
            Ok(())
        })
        .await?;
        Ok(Redirect::back())
    }
}

/// What stays as it is on purpose, for a while.
pub mod acceptances {
    use laravel::db::{self, Json};
    use laravel::inertia;
    use laravel::model::{create, update};
    use laravel::prelude::*;
    use laravel::str::Uuid;
    use laravel::time::civil::Date;
    use laravel::time::{Dates, Timestamp, ToSpan};
    use laravel::validation::invalid;
    use serde_json::json;

    use crate::actions::security;
    use crate::http::server_security::found;
    use crate::models::{AuditLog, SecurityAcceptance, Server, ServerPolicy, ServerSecurity, User};

    #[laravel::input]
    #[validate(authorize(ServerPolicy::accept_risk, route))]
    pub struct NewAcceptance {
        #[validate(required, max_length(40))]
        kind: String,
        #[validate(required, max_items(500))]
        subjects: Vec<String>,
        #[validate(required, max_length(300))]
        reason: String,
        until: Date,
    }

    #[laravel::input]
    #[validate(authorize(ServerPolicy::accept_risk, route))]
    pub struct Correction {
        #[validate(required, max_length(300))]
        reason: String,
        until: Date,
    }

    /// The end of that day.
    fn end_of(until: Date) -> laravel::Result<Timestamp> {
        let today = laravel::now().timestamp().in_tz("UTC")?.date();
        if until <= today {
            invalid!(until => "Choose a day after today.");
        }
        if until > today.plus(1.year()) {
            invalid!(until => "Choose a day within a year.");
        }
        Ok(until.plus(1.day()).in_tz("UTC")?.timestamp())
    }

    pub async fn store(
        Authenticated(user): Authenticated<User>,
        server: Server,
        Valid(mut input): Valid<NewAcceptance>,
    ) -> laravel::Result<Redirect> {
        let until = end_of(input.until)?;
        input.subjects.sort();
        input.subjects.dedup();
        db::transaction(async |_| {
            // Two people can press at once.
            let row = ServerSecurity::query()
                .filter(ServerSecurity::server_id.eq(server.id))
                .lock_for_update()
                .first()
                .await?;
            let accepted = security::accepted(&[server.id]).await?;
            let found = row.and_then(|row| found(&row, &accepted, &input.kind, &input.subjects));
            let Some(found) = found else {
                invalid!(subjects => "This is not there any more. Reload the page.");
            };
            let accepted = create!(SecurityAcceptance {
                server_id: server.id,
                user_id: Some(user.id),
                user_name: &user.name,
                kind: &input.kind,
                subjects: Json(input.subjects.clone()),
                title: found,
                reason: input.reason.trim(),
                until,
            })
            .await?;
            note(
                &user,
                &server,
                "server.risk_accept",
                accepted.public_id,
                Some(input.until),
            )
            .await
        })
        .await?;
        inertia::flash("success", "Accepted. Sokmo asks again when the time is over.")?;
        Ok(Redirect::back())
    }

    pub async fn update(
        Authenticated(user): Authenticated<User>,
        server: Server,
        acceptance: SecurityAcceptance,
        Valid(input): Valid<Correction>,
    ) -> laravel::Result<Redirect> {
        let mut acceptance = of(&server, acceptance)?;
        let until = end_of(input.until)?;
        db::transaction(async |_| {
            // From now on it is this person's decision.
            update!(acceptance {
                reason: input.reason.trim(),
                until,
                user_id: Some(user.id),
                user_name: &user.name,
            })
            .await?;
            note(
                &user,
                &server,
                "server.risk_change",
                acceptance.public_id,
                Some(input.until),
            )
            .await
        })
        .await?;
        inertia::flash("success", "Saved.")?;
        Ok(Redirect::back())
    }

    pub async fn destroy(
        Authenticated(user): Authenticated<User>,
        server: Server,
        acceptance: SecurityAcceptance,
    ) -> laravel::Result<Redirect> {
        user.authorize(ServerPolicy::accept_risk, &server).await?;
        let mut acceptance = of(&server, acceptance)?;
        db::transaction(async |_| {
            update!(acceptance {
                ended_at: Some(laravel::now().timestamp())
            })
            .await?;
            note(&user, &server, "server.risk_end", acceptance.public_id, None).await
        })
        .await?;
        inertia::flash("success", "It is a thing to look at again.")?;
        Ok(Redirect::back())
    }

    fn of(server: &Server, acceptance: SecurityAcceptance) -> laravel::Result<SecurityAcceptance> {
        if acceptance.server_id != server.id || acceptance.ended_at.is_some() {
            return Err(laravel::abort(404));
        }
        Ok(acceptance)
    }

    /// Every member can read the Diary, so it does not say what was accepted.
    async fn note(
        user: &User,
        server: &Server,
        action: &str,
        acceptance: Uuid,
        until: Option<Date>,
    ) -> laravel::Result<()> {
        let meta = json!({ "server_id": server.public_id, "acceptance_id": acceptance, "until": until });
        AuditLog::for_team(user, server.team_id, action, &server.name, "succeeded", Some(meta)).await?;
        Ok(())
    }
}
