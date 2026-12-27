use laravel::mail;
use laravel::queue::{Queueable, job};

use crate::actions::account_rescues::RescueEmail;

/// Tells one person that an account was opened again from the panel's server.
#[derive(Queueable)]
pub struct TellAboutRescue {
    pub email: RescueEmail,
}

#[job(name = "accounts.tell_about_rescue", tries = 4, backoff = [1.minutes(), 10.minutes(), 1.hours()], timeout = 30.seconds())]
impl TellAboutRescue {
    async fn handle(self) -> laravel::Result<()> {
        mail::to(self.email.to.as_str()).send(self.email.clone()).await?;
        Ok(())
    }
}
