//! The answer to what ran on a server before Sokmo: set it up beside that, or leave the machine as it is.

use laravel::container::Inject;
use laravel::inertia;
use laravel::prelude::*;
use laravel::validation::invalid;

use crate::actions::{connect, found_programs, own_pairs, server_removal};
use crate::http::handlers::servers;
use crate::models::{ConnectToken, Project, Server, ServerPair, ServerPolicy, ServerStatus, User};
use crate::services::remote::Remote;

#[laravel::input]
#[validate(authorize(ServerPolicy::provision, route))]
pub struct Answer {
    /// The names on the page, in its order.
    #[validate(required, max_items(20), each(max_length(32)))]
    seen: Vec<String>,
    /// What stood in the way was stopped there, so the first step looks again.
    #[serde(default)]
    again: bool,
    /// The app server of the pair still reaches the old database.
    #[serde(default = "yes")]
    keep_open: bool,
}

const fn yes() -> bool {
    true
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    server: Server,
    Valid(input): Valid<Answer>,
) -> laravel::Result<Redirect> {
    let started = laravel::db::transaction(async |_| {
        let mut current = waiting(&server).await?;
        if !input.again {
            found_programs::agree(&user, &mut current, &input.seen, input.keep_open).await?;
            own_pairs::take_postgresql(&mut current).await?;
        }
        let token = ConnectToken::for_server(current.id).await?;
        let ready = !current.ip_address.is_unspecified()
            && current.host_key.is_some()
            && !current.adding_root_key()
            && token.as_ref().is_none_or(ConnectToken::passed);
        // Without a way in for its owner the page asks for that next.
        let access = current.console_access
            || connect::owner_keys(&current)
                .await?
                .iter()
                .any(|key| current.has_root_key(token.as_ref(), key));
        if input.again {
            if !(ready && access) {
                invalid!(server => "Run the command on the server again. It says what still stands in the way.");
            }
            found_programs::forget(&mut current).await?;
        }
        if ready && access {
            let console_access = current.console_access;
            connect::start(current, console_access).await?;
        }
        Ok(ready && access)
    })
    .await?;
    if ServerPair::of(server.id).await?.is_some() {
        return Ok(Redirect::back());
    }
    if started {
        inertia::flash(
            "started",
            format!("Setting up {}. This page shows each step.", server.name),
        )?;
    }
    Ok(redirect!(servers::show, &server))
}

/// "Use another server".
pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    server: Server,
    remote: Inject<dyn Remote>,
) -> laravel::Result<Redirect> {
    user.authorize(ServerPolicy::delete, &server).await?;
    let current = laravel::db::transaction(async |_| waiting(&server).await).await?;
    // A machine that was refused before its key was added has nothing to take off.
    let token = ConnectToken::for_server(current.id).await?;
    let report = token.as_ref().and_then(|token| token.report.as_ref());
    let has_key = report.is_none_or(|report| report["facts"]["installed"] == true);
    let project = Project::find_or_fail(current.project_id).await?.public_id;
    let clean = connect::take_key_off(&current, &*remote).await || !has_key;
    let paired = laravel::db::transaction(async |_| {
        connect::lock_user(&user).await?;
        own_pairs::wait_for_another(&user, &current).await
    })
    .await?;
    Box::pin(server_removal::remove(&user, &current, None, None)).await?;
    let name = &current.name;
    if clean {
        inertia::flash("success", format!("{name} is as it was, and no longer in Sokmo."))?;
    } else {
        inertia::flash(
            "error",
            format!(
                "{name} is no longer in Sokmo, but its key is still on it. Remove the line that ends with sokmo@bootstrap from /root/.ssh/authorized_keys."
            ),
        )?;
    }
    if paired {
        return Ok(Redirect::to(format!("/projects/{project}")));
    }
    Ok(Redirect::to(format!("/servers/create?project={project}")))
}

/// Locks it. Nothing is installed on it, and somebody has to say what happens to its programs.
async fn waiting(server: &Server) -> laravel::Result<Server> {
    let current = Server::query()
        .filter(Server::id.eq(server.id))
        .lock_for_update()
        .first_or_fail()
        .await?;
    if current.status != ServerStatus::Waiting || !current.needs_an_answer() {
        invalid!(server => "This server no longer waits for an answer. Reload the page.");
    }
    Ok(current)
}
