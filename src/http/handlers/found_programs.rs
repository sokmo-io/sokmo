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
        if input.again {
            if !found_programs::can_start(&current).await? {
                invalid!(server => "Run the command on the server again. It says what still stands in the way.");
            }
            found_programs::forget(&mut current).await?;
        }
        if current.needs_an_answer() {
            return Ok(false);
        }
        found_programs::start_when_ready(current).await
    })
    .await?;
    answered(&server, started).await
}

/// Where the page goes after an answer.
pub(super) async fn answered(server: &Server, started: bool) -> laravel::Result<Redirect> {
    if ServerPair::of(server.id).await?.is_some() {
        return Ok(Redirect::back());
    }
    if started {
        inertia::flash(
            "started",
            format!("Setting up {}. This page shows each step.", server.name),
        )?;
    }
    Ok(redirect!(servers::show, server))
}

/// "Use another server".
pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    server: Server,
    remote: Inject<dyn Remote>,
) -> laravel::Result<Redirect> {
    user.authorize(ServerPolicy::delete, &server).await?;
    // It leaves the panel first, under the lock of the answers, so nobody can start a setup on it while its key goes.
    let (current, token, project, paired) = laravel::db::transaction(async |_| {
        connect::lock_user(&user).await?;
        let current = waiting(&server).await?;
        let token = ConnectToken::for_server(current.id).await?;
        let project = Project::find_or_fail(current.project_id).await?.public_id;
        let paired = own_pairs::wait_for_another(&user, &current).await?;
        Box::pin(server_removal::remove(&user, &current, None, None)).await?;
        Ok((current, token, project, paired))
    })
    .await?;
    // A machine that was refused before its key was added has nothing to take off.
    let report = token.as_ref().and_then(|token| token.report.as_ref());
    let has_key = report.is_none_or(|report| report["facts"]["installed"] == true);
    let clean = found_programs::take_key_off(&current, &*remote).await || !has_key;
    let name = &current.name;
    if clean && current.provision_step > 0 {
        // The last step can ask too.
        inertia::flash(
            "success",
            format!("{name} is no longer in Sokmo. What the setup installed stays on it."),
        )?;
    } else if clean {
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
    // "A different server" was answered before this one was connected.
    Ok(Redirect::to(format!("/servers/create?project={project}&different=1")))
}

/// Locks it. Somebody has to say what happens to what is there before the setup goes on.
pub(super) async fn waiting(server: &Server) -> laravel::Result<Server> {
    let current = Server::query()
        .filter(Server::id.eq(server.id))
        .lock_for_update()
        .first_or_fail()
        .await?;
    if current.known_status() != ServerStatus::Waiting || !current.needs_an_answer() {
        invalid!(server => "This server no longer waits for an answer. Reload the page.");
    }
    Ok(current)
}
