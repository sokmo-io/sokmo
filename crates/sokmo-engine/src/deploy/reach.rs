//! What keeps visitors from a site whose app answers on its server, and when a deploy stays live all the same.

use serde::{Deserialize, Serialize};

use super::LiveRelease;
use crate::Finding;

/// Where the way from a visitor to the server breaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DomainTrouble {
    /// The domain has no DNS record.
    NoRecord,
    /// A record leads to another server.
    Elsewhere,
    /// The proxy asks the server over HTTP and gets a redirect to HTTPS each time, so visitors go in circles.
    Circles,
    /// The proxy refuses the server, because it has no certificate or an expired one.
    NoCertificate,
}

/// What is wrong with the domain of a site whose app answers on its server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DomainProblem {
    /// Where the way breaks.
    pub trouble: DomainTrouble,
    /// The server itself answered the health path with 200 over HTTPS, with a certificate that browsers accept.
    pub server_answers: bool,
    /// The look at the server ended and found nothing wrong. The deploy itself fills it in: before that, nobody looked.
    pub nothing_found: bool,
    /// The same in words, with what to do.
    pub finding: Finding,
}

/// Whether a release stays live although its public address failed the health check. The release before it would meet
/// the same visitors on the same way, so going back repairs nothing and only takes the new version away.
///
/// There is a [`DomainProblem`] only when the app of this release answered the health path on its server. Everything that
/// is less certain is rolled back, also when nobody could look at the server.
pub(super) fn stays_live(live: LiveRelease, problem: &DomainProblem) -> bool {
    live == LiveRelease::New
        && problem.nothing_found
        && match problem.trouble {
            DomainTrouble::Circles | DomainTrouble::Elsewhere => problem.server_answers,
            // Without a certificate the server cannot answer over HTTPS. The proxy itself names the reason.
            DomainTrouble::NoCertificate => true,
            // Often a record that was removed or is still to come, and nothing outside shows that this server is meant.
            DomainTrouble::NoRecord => false,
        }
}

#[cfg(test)]
mod tests {
    use super::DomainTrouble::{Circles, Elsewhere, NoCertificate, NoRecord};
    use super::LiveRelease::{New, Unchanged, Unknown};
    use super::*;

    #[test]
    fn a_release_stays_live_only_when_going_back_repairs_nothing() {
        for (trouble, server_answers, nothing_found, live, stays) in [
            (Circles, true, true, New, true),
            (Elsewhere, true, true, New, true),
            (NoCertificate, false, true, New, true),
            (NoCertificate, true, true, New, true),
            // The server does not give the page either, or not with a good certificate.
            (Circles, false, true, New, false),
            (Elsewhere, false, true, New, false),
            (NoRecord, true, true, New, false),
            (NoRecord, false, true, New, false),
            // This release is not live, or nobody knows.
            (Circles, true, true, Unchanged, false),
            (Circles, true, true, Unknown, false),
            (Elsewhere, true, true, Unknown, false),
            (NoCertificate, false, true, Unchanged, false),
            (NoCertificate, false, true, Unknown, false),
            // Nobody could look at the server, so it can be the reason.
            (Circles, true, false, New, false),
            (Elsewhere, true, false, New, false),
            (NoCertificate, false, false, New, false),
            (NoCertificate, true, false, New, false),
        ] {
            let problem = DomainProblem {
                trouble,
                server_answers,
                nothing_found,
                finding: Finding {
                    message: "It is so".into(),
                    action: "Do this.".into(),
                },
            };
            assert_eq!(
                stays_live(live, &problem),
                stays,
                "{trouble:?} {server_answers} {nothing_found} {live:?}"
            );
        }
    }
}
