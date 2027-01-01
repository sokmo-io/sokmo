use laravel::time::Timestamp;

use super::{EventType, Fact, Message, Notice, Severity, panel_url};
use crate::actions::certificate_alerts::Change;
use crate::models::Site;
use crate::services::dns::DnsStatus;

pub(crate) fn certificate_notice(site: &Site, dns: &DnsStatus, end: Timestamp, change: Change) -> Notice {
    let event = EventType::CertificateEndsSoon;
    let name = &dns.name;
    let date = end.strftime("%-d %b %Y, %H:%M UTC");
    let dns_step = match dns.status {
        "missing" => Some("The domain has no DNS record. Point it to this server."),
        "elsewhere" => Some("A DNS record leads elsewhere. Point it to this server."),
        _ => None,
    };
    let (title, text, severity) = match change {
        Change::Warn => {
            let step = dns_step.unwrap_or("Check the web server log for a renewal error.");
            (
                format!("{} for {name}", event.label()),
                format!(
                    "Unless it renews by {date}, browsers will warn visitors who reach this server. \
                     {step} Sokmo keeps checking and tells you when the certificate is good again."
                ),
                Severity::Warning,
            )
        }
        Change::Recovered => (
            format!("The certificate for {name} is good again"),
            format!(
                "The new certificate is valid until {date}. {}",
                dns_step.unwrap_or("There is nothing to do.")
            ),
            Severity::Success,
        ),
    };
    Notice {
        team_id: site.team_id,
        event,
        also: None,
        message: Message {
            title,
            text,
            severity,
            url: Some(panel_url(&format!("/sites/{}/settings", site.public_id))),
            facts: vec![Fact::new("Site", &site.name)],
            picture: None,
        },
    }
}
