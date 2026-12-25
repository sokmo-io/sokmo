//! The code that proves an invited address, before an account for it is made.
//!
//! The person who invites also sees the link, so the link alone does not say who opens it. The code goes only to
//! the address. Until it comes back, nothing is stored but a value in the session of that browser.

use laravel::cache;
use laravel::hash::{self, Password, PasswordHash};
use laravel::mail::{self, Mailable, Message};
use laravel::str::Uuid;
use laravel::time::{Dates, Timestamp, ToSpan};
use laravel::validation::invalid;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::models::TeamInvitation;
use crate::notifications::framed;

pub const MINUTES: i64 = 10;
/// Wrong codes before a new one is needed.
pub const TRIES: u64 = 5;
/// Codes to one address in a day, for one team and for all teams of the panel.
const FOR_TEAM: u64 = 10;
const FOR_ADDRESS: u64 = 50;

const TOO_MANY: &str = "Too many codes went to this address today. Try again tomorrow.";
const NOT_SENT: &str = "The email with the code could not be sent. Try again in a few minutes.";

/// An account that waits for its code.
#[derive(Serialize, Deserialize)]
pub struct Waiting {
    /// The invitation, by the hash of its token.
    pub digest: String,
    pub name: String,
    password: String,
    /// Tells it from another one in the same browser, and counts the tries, also of requests at the same time.
    pub id: Uuid,
    /// The code came back. The address has an account already, and the person decides what becomes of it.
    pub proved: bool,
    code: String,
    ends_at: Timestamp,
}

impl Waiting {
    /// Emails a code for a new account.
    pub async fn start(invitation: &TeamInvitation, name: &str, password: &Password) -> laravel::Result<Self> {
        let password = hash::make(password).await?.into_string();
        Self::send(invitation, name.to_owned(), password).await
    }

    /// Emails another code. The one before stops working.
    pub async fn again(self, invitation: &TeamInvitation) -> laravel::Result<Self> {
        Self::send(invitation, self.name, self.password).await
    }

    async fn send(invitation: &TeamInvitation, name: String, password: String) -> laravel::Result<Self> {
        let code = new_code()?;
        let hashed = hash::make(&Password::from(code.as_str())).await?.into_string();
        let address = hex::encode(Sha256::digest(&invitation.email));
        let counts = [
            (format!("invitation-codes:{}:{address}", invitation.team_id), FOR_TEAM),
            (format!("invitation-codes:{address}"), FOR_ADDRESS),
        ];
        for (at, (key, most)) in counts.iter().enumerate() {
            if cache::increment_or_add(key, 1, 24.hours()).await? > i64::try_from(*most)? {
                // Nothing was sent, so it counts nowhere.
                for (key, _) in &counts[..=at] {
                    cache::decrement(key, 1).await?;
                }
                invalid!(email => TOO_MANY);
            }
        }
        let ends_at = laravel::now().plus(MINUTES.minutes()).timestamp();
        let waiting = Self {
            digest: invitation.token_hash.clone(),
            name,
            password,
            id: laravel::str::uuid(),
            proved: false,
            code: hashed,
            ends_at,
        };
        let email = CodeEmail {
            team: invitation.team.name.split_whitespace().collect::<Vec<_>>().join(" "),
            code,
        };
        if let Err(error) = mail::to(invitation.email.as_str()).send(email).await {
            tracing::warn!(team_id = invitation.team_id, %error, "the code for an invitation could not be emailed");
            for (key, _) in &counts {
                cache::decrement(key, 1).await?;
            }
            invalid!(email => NOT_SENT);
        }
        Ok(waiting)
    }

    pub fn has_ended(&self) -> bool {
        self.ends_at <= laravel::now().timestamp()
    }

    /// Refuses a wrong code, with how many tries are left.
    pub async fn check(&self, code: &str) -> laravel::Result<()> {
        if self.has_ended() {
            invalid!(code => "This code has ended. Send a new one.");
        }
        let key = format!("invitation-code:{}", self.id);
        let tries = u64::try_from(cache::increment_or_add(&key, 1, (2 * MINUTES).minutes()).await?).unwrap_or(u64::MAX);
        let is_right =
            tries <= TRIES && hash::check(&Password::from(code), &PasswordHash::from(self.code.as_str())).await;
        if is_right {
            return Ok(());
        }
        match TRIES.saturating_sub(tries) {
            0 => invalid!(code => "Too many wrong codes. Send a new one."),
            1 => invalid!(code => "That code is not right. You have 1 try left."),
            left => invalid!(code => format!("That code is not right. You have {left} tries left.")),
        }
    }

    /// The code was right. The person has as long again to decide.
    pub fn prove(&mut self) {
        self.proved = true;
        self.ends_at = laravel::now().plus(MINUTES.minutes()).timestamp();
    }

    pub fn password(&self) -> PasswordHash {
        PasswordHash::from(self.password.as_str())
    }
}

fn new_code() -> laravel::Result<String> {
    let mut bytes = [0; 8];
    getrandom::fill(&mut bytes)?;
    Ok(format!("{:06}", u64::from_le_bytes(bytes) % 1_000_000))
}

pub struct CodeEmail {
    pub team: String,
    pub code: String,
}

impl Mailable for CodeEmail {
    fn build(&self) -> laravel::Result<Message> {
        let subject = format!("{} is your code for Sokmo", self.code);
        let values = json!({
            "subject": subject,
            "team": "",
            "name": self.team,
            "code": self.code,
            "minutes": MINUTES,
        });
        Ok(framed("mail.code", &values).subject(&subject).text(format!(
            "Your code to join {}:\n\n{}\n\nIt works for {MINUTES} minutes. Nobody from Sokmo or your team will ask you for this code. If you did not ask for it, ignore this email.\n",
            self.team, self.code,
        )))
    }
}
