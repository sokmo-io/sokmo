//! The page that a link from `sokmo:rescue` opens. It works for people who are signed in and for everybody else.
//!
//! The link holds its secret after the `#`. The page sends it here once and gets a session value instead, so the
//! secret leaves the address bar. Every step looks at the link again.

use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::head::{self, Head};
use laravel::inertia::{self, Inertia, Page, props};
use laravel::prelude::*;
use laravel::validation::{ValidRequest, invalid};
use serde::Serialize;

use crate::actions::account_rescues::{self, Saved};
use crate::http::handlers::invitations::INTENDED;
use crate::http::handlers::{sessions, two_factor};
use crate::models::User;
use crate::services::trusted_devices;

const GRANT: &str = "account_rescue";

#[derive(Serialize)]
struct Rescue {
    id: u64,
    email: String,
    /// The passkeys and the authenticator app go too.
    second_factor: bool,
    /// Somebody else is signed in here. Saving signs them out.
    signs_out: Option<String>,
}

/// One page for a link that ended, was used or never existed: it does not say which.
pub async fn show(auth: Auth<User>, session: Session) -> laravel::Result<Page> {
    let found = match session.get::<String>(GRANT) {
        Some(digest) => account_rescues::find(&digest).await?,
        None => None,
    };
    let here = auth.user().await?;
    let rescue = found.map(|(rescue, user)| Rescue {
        id: rescue.id,
        signs_out: here.filter(|here| here.id != user.id).map(|here| here.email.clone()),
        second_factor: rescue.second_factor && user.has_two_factor(),
        email: user.email,
    });
    head::merge(Head::new().title("Choose a new password"));
    Ok(inertia::render("Auth/Rescue", props! { rescue }))
}

pub mod links {
    use super::*;

    #[laravel::input]
    #[validate(anyone)]
    pub struct RescueLink {
        #[validate(required, max_length(255))]
        token: String,
    }

    pub async fn store(session: Session, Valid(link): Valid<RescueLink>) -> laravel::Result<Redirect> {
        let digest = account_rescues::digest(&link.token);
        session.forget(GRANT);
        if account_rescues::find(&digest).await?.is_some() {
            session.regenerate()?;
            session.put(GRANT, digest);
        }
        Ok(redirect!(super::show))
    }
}

#[laravel::input]
#[validate(anyone)]
pub struct NewPassword {
    /// The rescue on the page. Another tab may have opened another link since.
    rescue: u64,
    #[validate(required, min_length(12), confirmed)]
    password: Password,
}

pub async fn store(auth: Auth<User>, history: Inertia, input: ValidRequest<NewPassword>) -> laravel::Result<Response> {
    let (form, request) = input.into_parts();
    let session = request.session()?;
    let here = auth.user().await?;
    let saved = match session.get::<String>(GRANT) {
        Some(digest) => Box::pin(account_rescues::finish(&digest, form.rescue, &form.password)).await?,
        None => Saved::Over,
    };
    if matches!(saved, Saved::Done(..) | Saved::Over) {
        session.forget(GRANT);
    }
    let (user, second_factor) = match saved {
        Saved::Done(user, second_factor) => (user, second_factor),
        Saved::Over => invalid!(rescue =>
            "Nothing was saved. This link ended, or this browser used another one since. Open it again, or run the \
             command for a new one."),
        Saved::Another => invalid!(rescue =>
            "Nothing was saved. Another link was opened in this browser since, and this page now shows its account."),
        Saved::Several => invalid!(rescue =>
            "Nothing was saved. Another account has the same email in other capital letters. Ask an owner to invite \
             you with another email."),
    };
    // From here the password is new, so nothing may end in an error page.
    sessions::forget_tries(&request, &user.email).await;
    // Whoever was signed in here, the next page is the sign-in for this account.
    if let Some(here) = here
        && let Err(error) = trusted_devices::forget_current(session, &here).await
    {
        tracing::error!(user_id = here.id, %error, "a remembered browser stays after a rescue");
    }
    auth.logout().await?;
    history.clear_history();
    if second_factor {
        session.put(INTENDED, route!(two_factor::show)?);
        session.put(two_factor::REMOVED, user.id);
    }
    inertia::flash("success", "New password saved. Sign in with it.")?;
    Ok(trusted_devices::without_cookie(redirect!(sessions::create)))
}
