//! Whether email leaves this panel. Everything that offers, sends or reports an email asks here.

use laravel::config::mail::{Mail, MailerConfig};

/// The log mailer writes the whole email to the log, links included, so it must never get one, also
/// not as the last mailer of a failover.
pub fn mail_is_set_up() -> bool {
    delivers(&laravel::config().mail)
}

fn delivers(mail: &Mail) -> bool {
    match mail.mailers.get(&mail.default) {
        Some(MailerConfig::Failover(failover)) => {
            let logs = |name: &String| {
                matches!(
                    mail.mailers.get(name),
                    None | Some(MailerConfig::Log | MailerConfig::Failover(_))
                )
            };
            !failover.mailers.iter().any(logs) && failover.mailers.iter().any(|name| sends(mail.mailers.get(name)))
        }
        mailer => sends(mailer),
    }
}

fn sends(mailer: Option<&MailerConfig>) -> bool {
    match mailer {
        // Without its key the mailer starts, and refuses every email.
        Some(MailerConfig::Resend(resend)) => !resend.key.trim().is_empty(),
        Some(MailerConfig::Custom(_)) => true,
        // The panel is built without the `ses` feature.
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use laravel::config::mail::Resend;

    use super::*;

    fn mail(default: &str) -> Mail {
        let mut mail = Mail {
            default: default.into(),
            ..Mail::default()
        };
        mail.add_mailer("real", MailerConfig::custom("smtp"));
        mail.add_mailer("resend", Resend::new("re_test"));
        mail.add_mailer("keyless", Resend::new(""));
        mail.add_mailer("with_log", MailerConfig::failover(["real", "log"]));
        mail.add_mailer("two", MailerConfig::failover(["keyless", "real"]));
        mail.add_mailer("no_keys", MailerConfig::failover(["keyless", "keyless"]));
        mail
    }

    #[test]
    fn only_a_mailer_that_can_deliver_counts() {
        for (name, expected) in [
            ("log", false),
            ("with_log", false),
            ("missing", false),
            ("keyless", false),
            ("no_keys", false),
            ("ses", false),
            ("real", true),
            ("resend", true),
            ("two", true),
        ] {
            assert_eq!(delivers(&mail(name)), expected, "{name}");
        }
    }
}
