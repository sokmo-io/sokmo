//! One site: its setup, settings, logs and data.

#[path = "../support/mod.rs"]
mod support;

mod agent_answers;
mod app_key;
mod app_key_file;
mod app_readings;
mod database_logins;
mod database_passwords;
mod database_people;
mod environment;
mod environment_imports;
mod first_deploy;
mod hidden_values;
mod horizon;
mod kept_removal;
mod log_channels;
mod missing_certificates;
mod new_site_redis;
mod php_sites;
mod protected_files;
mod redis_doubts;
mod redis_full;
mod redis_lost;
mod request_limits;
mod restart_turn;
mod site_arrival;
mod site_changes;
mod site_data;
mod site_databases;
mod site_log_streams;
mod site_logs;
mod site_look;
mod site_protection;
mod site_redis;
mod site_services;
mod site_setup_job;
mod site_sources;
mod sites_domains_and_workers;
mod unknown_passwords;
mod unknown_redis;
mod unknown_runtime;
mod unknown_sites;
mod unseen_app_key;
mod unsure_logins;
mod what_changed;
