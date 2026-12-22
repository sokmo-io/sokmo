//! Keeping a site's secrets out of logs.
//!
//! An app can print its own configuration, and a failing command can echo a connection string, so
//! every line Sokmo stores or hands to an agent passes through [`Redactor::redact`] first. It
//! replaces the values of the site's `.env` that could be secret: every Secret key's value, except a
//! short list of keys that only pick a driver or a mode. Config values are readable in the panel
//! anyway, so they stay. A password inside any URL value is always replaced.

use crate::actions::environments::unquote;
use crate::models::Site;

const REDACTED: &str = "[redacted]";

/// Values shorter than this are left alone: they are words like `true` or `stderr`, and replacing
/// them would blank out ordinary output.
const MIN_SECRET_LEN: usize = 6;

/// Keys whose values are settings, not secrets.
const PLAIN_KEYS: &[&str] = &[
    "APP_NAME",
    "APP_ENV",
    "APP_DEBUG",
    "APP_URL",
    "APP_LOCALE",
    "APP_TIMEZONE",
    "LOG_CHANNEL",
    "LOG_LEVEL",
    "DB_CONNECTION",
    "CACHE_STORE",
    "QUEUE_CONNECTION",
    "SESSION_DRIVER",
    "SESSION_LIFETIME",
    "BROADCAST_CONNECTION",
    "FILESYSTEM_DISK",
    "MAIL_MAILER",
    "MAIL_FROM_NAME",
    "MAIL_FROM_ADDRESS",
    "SERVER_SHUTDOWN_TIMEOUT",
];

#[derive(Clone, Debug, Default)]
pub struct Redactor {
    secrets: Vec<String>,
}

impl Redactor {
    /// A redactor for the site's current `.env`.
    pub fn for_site(site: &Site) -> Self {
        Self::for_environment_with_config(
            site.environment.as_deref().map(String::as_str).unwrap_or_default(),
            &site.environment_config_keys,
        )
    }

    pub fn for_environment(environment: &str) -> Self {
        Self::for_environment_with_config(environment, &[])
    }

    pub fn for_environment_with_config(environment: &str, config: &[String]) -> Self {
        let mut secrets = Vec::new();
        let mut database_passwords = Vec::new();

        for line in environment.lines() {
            let line = line.trim();
            if line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.trim_start_matches("export ").split_once('=') else {
                continue;
            };
            let key = key.trim();
            let raw = value.trim();
            let value = unquote(raw);
            let readable = PLAIN_KEYS.contains(&key) || config.iter().any(|name| name == key);
            if !readable || key == "DATABASE_URL" {
                secrets.push(value.clone());
                if raw != value {
                    secrets.push(raw.trim_matches('"').to_owned());
                }
            }

            // A connection string's password also shows up on its own, such as in an error message.
            if let Ok(url) = url::Url::parse(&value)
                && let Some(password) = url.password()
            {
                let values = if key == "DATABASE_URL" {
                    &mut database_passwords
                } else {
                    &mut secrets
                };
                values.push(password.to_owned());
                if let Ok(decoded) = urlencoding_decode(password) {
                    values.push(decoded);
                }
            }
            // A log prints a value of several lines one line at a time.
            if (!readable || key == "DATABASE_URL") && value.contains('\n') {
                secrets.extend(value.lines().map(|line| line.trim().to_owned()));
            }
            // `base64:...` keys appear without their prefix too.
            if let Some(key) = value.strip_prefix("base64:") {
                secrets.push(key.to_owned());
            }
        }

        secrets.retain(|secret| secret.len() >= MIN_SECRET_LEN);
        secrets.extend(database_passwords.into_iter().filter(|password| !password.is_empty()));
        // Longer secrets first, so a secret that contains another is replaced whole.
        secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
        secrets.dedup();

        Self { secrets }
    }

    pub fn redact(&self, text: &str) -> String {
        let mut text = text.to_owned();
        for secret in &self.secrets {
            if text.contains(secret.as_str()) {
                // A short value like "a" must not repeatedly expand previous redactions.
                text = if REDACTED.contains(secret) {
                    text.split(REDACTED)
                        .map(|part| part.replace(secret, REDACTED))
                        .collect::<Vec<_>>()
                        .join(REDACTED)
                } else {
                    text.replace(secret, REDACTED)
                };
            }
        }
        text
    }
}

fn urlencoding_decode(value: &str) -> Result<String, std::string::FromUtf8Error> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && let Some(hex) = value.get(index + 1..index + 3)
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            decoded.push(byte);
            index += 3;
            continue;
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8(decoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_redaction_preserves_the_marker() {
        let redactor = Redactor::for_environment("TOKEN=apple-pie-123\nOTHER=banana-split-9");
        assert_eq!(
            redactor.redact(&redactor.redact("apple-pie-123 banana-split-9")),
            "[redacted] [redacted]"
        );
    }

    #[test]
    fn hides_secrets_but_not_settings_or_short_words() {
        let redactor = Redactor::for_environment(
            "APP_ENV=production\nAPP_KEY=base64:c2VjcmV0LWtleS1ieXRlcw==\n\
             DATABASE_URL=postgres://shop:pa%2Fss-w0rd@127.0.0.1:5432/shop\n\
             STRIPE_SECRET=\"sk_live_123456\"\nDEBUG_FLAG=on\n# COMMENT=ignored-value\n",
        );

        let line = "env: production key=base64:c2VjcmV0LWtleS1ieXRlcw== \
                    url=postgres://shop:pa%2Fss-w0rd@127.0.0.1:5432/shop pw=pa/ss-w0rd stripe=sk_live_123456 on";

        assert_eq!(
            redactor.redact(line),
            "env: production key=[redacted] url=[redacted] pw=[redacted] stripe=[redacted] on"
        );
        assert_eq!(redactor.redact("ignored-value"), "ignored-value");
    }

    #[test]
    fn config_values_stay_readable_but_url_passwords_never_do() {
        let config = vec!["BUCKET".to_owned(), "CACHE_URL".to_owned()];
        let redactor = Redactor::for_environment_with_config(
            "BUCKET=orders-export-eu\nCACHE_URL=redis://cache:hunter2-long@10.0.0.5:6379\nTOKEN=tok_9876543",
            &config,
        );
        assert_eq!(
            redactor.redact("bucket=orders-export-eu pw=hunter2-long token=tok_9876543"),
            "bucket=orders-export-eu pw=[redacted] token=[redacted]"
        );
    }
}
