//! Connecting, watching, updating and removing servers.

#[path = "../support/mod.rs"]
mod support;

mod agent_updates;
mod connect;
mod database_sizes;
mod droplets;
mod found_programs;
mod install_command;
mod kept_removal;
mod local_server;
mod own_pairs;
mod panel_server;
mod php_tunnels;
mod provision_server_job;
mod server_addresses;
mod server_agents;
mod server_checks;
mod server_databases;
mod server_host_keys;
mod server_installs;
mod server_jobs;
mod server_key_repair;
mod server_lists;
mod server_logs;
mod server_metrics;
mod server_pairs;
mod server_removal;
mod server_security;
mod server_tabs;
mod server_updates;
mod server_visitors;
mod setup_restart;
mod sokmo_before;
mod ssh_access;
mod tuning;
mod unknown_agent_phase;
mod unknown_pairs;
mod unknown_program;
mod unknown_servers;
mod unknown_tunings;
mod web_server_choice;
