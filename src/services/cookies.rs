//! The names of the panel's own cookies. Under them, nobody else can put a cookie in their place.
//!
//! A cookie for a whole domain reaches every name below it, and the panel cannot see who set one. An address
//! such as `panel.203-0-113-10.sslip.io` shares sslip.io with strangers, and a panel at `example.com` has the
//! sites below it as neighbours. Browsers accept `__Host-` only from the host itself, over HTTPS.

use laravel::config::Config;
use sha2::{Digest, Sha256};
use url::Url;

fn has_https(config: &Config) -> bool {
    config.app.url.starts_with("https://")
}

pub(super) fn is_secure(config: &Config) -> bool {
    has_https(config) || config.session.secure == Some(true)
}

/// Browsers refuse `__Host-` over plain HTTP, as at `http://10.0.0.5:8000`.
///
/// Cookies do not know ports, so two panels under one name would take each other's, as on `localhost`. Only an
/// https address without a port is sure to be alone. Everywhere else the name ends in a mark of this panel: from
/// its key, and from its address for a copy with the same key.
pub(super) fn name(config: &Config, base: &str) -> String {
    let prefix = if is_secure(config) { "__Host-" } else { "" };
    if has_https(config) && Url::parse(&config.app.url).is_ok_and(|url| url.port().is_none()) {
        return format!("{prefix}{base}");
    }
    let key = config.app.key.as_deref().unwrap_or_default();
    let mark = Sha256::digest(format!("cookies\n{key}\n{}", config.app.url));
    format!("{prefix}{base}_{}", hex::encode(&mark[..4]))
}

/// The framework makes the session's cookie from these. The prefix allows no domain and only the path `/`.
pub fn configure_session(config: &mut Config) {
    config.session.secure = Some(is_secure(config));
    config.session.cookie = name(config, "sokmo_session");
    config.session.domain = None;
    "/".clone_into(&mut config.session.path);
}
