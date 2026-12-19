use laravel::config::Section;
use laravel::time::ExactDuration;

/// How Sokmo decides a site is down, and how it talks to notification channels.
#[derive(Debug, Clone, Section)]
pub struct NotificationSettings {
    /// How many `/up` checks in a row must fail before a site counts as down and the team hears
    /// about it (`SOKMO_DOWN_AFTER_CHECKS`). Checks run once a minute.
    #[env("SOKMO_DOWN_AFTER_CHECKS", default = 3)]
    pub down_after_checks: u32,

    /// Lets webhook channels post to private, loopback and link-local addresses
    /// (`SOKMO_NOTIFY_ALLOW_PRIVATE_URLS`). Off by default, so a team member cannot point a webhook
    /// at the panel's own network.
    #[env("SOKMO_NOTIFY_ALLOW_PRIVATE_URLS", default = false)]
    pub allow_private_urls: bool,

    /// How long one delivery attempt may wait for a channel to answer (`SOKMO_NOTIFY_TIMEOUT`).
    #[env("SOKMO_NOTIFY_TIMEOUT", seconds, default = 10)]
    pub timeout: ExactDuration,
}

impl NotificationSettings {
    pub fn current() -> NotificationSettings {
        laravel::config().section::<NotificationSettings>().clone()
    }
}
