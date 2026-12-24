use base64ct::{Base64, Encoding};
use laravel::model::model;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};
use sokmo_engine::visitors::{Answer, OwnPage, Question, Visitors};

/// What visitors of a server get who come to none of its sites, one row for each question. A question
/// without a row has never been answered: its web server does what it did before Sokmo asked.
#[model]
pub struct VisitorAnswer {
    pub id: u64,
    pub server_id: u64,
    pub question: VisitorQuestion,
    pub answer: VisitorChoice,
    /// The site that answers. `None` once it is gone, and then the standard page is there.
    pub site_id: Option<u64>,
    /// Where visitors are sent, in the form of [`sokmo_engine::visitors::parse_address`].
    pub address: Option<String>,
    /// Of the owner's own page. `None` is the standard one.
    pub title: Option<String>,
    pub text: Option<String>,
    /// A PNG that Sokmo made itself.
    #[serde(skip)]
    pub logo: Option<Vec<u8>>,
    pub logo_version: Option<String>,
    /// When the server got it. `None` while it waits for a newer agent, or for the next try.
    pub applied_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum VisitorQuestion {
    /// Somebody opens the IP address.
    Address,
    /// A domain points to the server, and no site has it.
    Domain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum VisitorChoice {
    Page,
    Site,
    Send,
    /// The connection closes.
    Nothing,
}

impl VisitorQuestion {
    pub const ALL: [Self; 2] = [Self::Address, Self::Domain];

    pub fn engine(self) -> Question {
        match self {
            Self::Address => Question::Address,
            Self::Domain => Question::Domain,
        }
    }
}

impl VisitorAnswer {
    pub async fn on(server_id: u64) -> laravel::Result<Vec<Self>> {
        Self::query()
            .filter(Self::server_id.eq(server_id))
            .order_by(Self::question)
            .get()
            .await
    }

    /// The questions that this site answers.
    pub async fn by_site(site_id: u64) -> laravel::Result<Vec<VisitorQuestion>> {
        Self::query()
            .filter(Self::site_id.eq(site_id) & Self::answer.eq(VisitorChoice::Site))
            .order_by(Self::question)
            .pluck(Self::question)
            .await
    }

    pub fn engine(&self) -> Answer {
        match (self.answer, self.site_id, &self.address) {
            (VisitorChoice::Site, Some(id), _) => Answer::Site { id },
            (VisitorChoice::Send, _, Some(to)) => Answer::Send { to: to.clone() },
            (VisitorChoice::Nothing, ..) => Answer::Nothing,
            _ => Answer::Page {
                own: self.title.as_ref().map(|title| OwnPage {
                    title: title.clone(),
                    text: self.text.clone().unwrap_or_default(),
                    logo: self.logo.as_deref().map(Base64::encode_string),
                }),
            },
        }
    }
}

/// Both answers of a server, as its agent takes them.
pub fn visitors(answers: &[VisitorAnswer]) -> Visitors {
    let answer = |question| {
        answers
            .iter()
            .find(|answer| answer.question == question)
            .map(VisitorAnswer::engine)
    };
    Visitors {
        address: answer(VisitorQuestion::Address),
        domain: answer(VisitorQuestion::Domain),
    }
}
