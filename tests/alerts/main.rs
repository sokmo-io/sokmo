//! What Sokmo notices, whom it tells, and what a status page shows.

#[path = "../support/mod.rs"]
mod support;

mod database_answers;
mod emails;
mod flapping;
mod health_checks;
mod notification_rules;
mod notifications_delivery;
mod notifications_events;
mod notifications_settings;
mod outage_escalation;
mod server_alerts;
mod server_changes;
mod status_page_domains;
mod status_page_looks;
mod status_pages;
mod unknown_channels;
mod unknown_deliveries;
