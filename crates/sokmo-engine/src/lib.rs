//! Sokmo's engine: the plans that provision a server and deploy a site, and the runners that
//! carry them out over SSH.
//!
//! The panel builds a plan from plain values, then runs it with a [`Runner`], a
//! [`HealthChecker`] and an [`Observer`] that receives each step's progress and output lines:
//!
//! ```no_run
//! use std::time::Duration;
//! use sokmo_engine::*;
//!
//! # async fn deploy() -> Result<(), Box<dyn std::error::Error>> {
//! let server = ServerTarget {
//!     host: "203.0.113.10".into(),
//!     port: 22,
//!     user: "sokmo".into(),
//!     key_path: "/var/lib/sokmo/keys/server-1".into(),
//!     web_server: WebServer::Caddy,
//! };
//! let site = SiteTarget {
//!     id: 1, database: "site_1".into(),
//!     domain: "example.com".into(),
//!     runtime: Runtime::Rust,
//!     php: None,
//!     php_settings: Default::default(),
//!     php_extensions: Default::default(),
//!     binary_name: "example-app".into(),
//!     user: "site_1".into(),
//!     base_dir: "/home/site_1/example-com".into(),
//!     port: 8001,
//!     health_path: "/up".into(),
//!     aliases: vec!["www.example.com".into()],
//!     www_redirect: false,
//!     redirects: Vec::new(),
//!     arrival: Default::default(),
//!     protection: Default::default(),
//!     workers: Workers { count: 2, queues: vec!["high".into(), "default".into()], horizon: false },
//! };
//! let release = Release { sha: "4f2a9c1e".into(), artifact_url: Some("https://example.net/artifact.zip".into()), build_id: None, artifact_sha256: None };
//!
//! let plan = DeployPlan::new(&server, site, release, DeployOptions::default())?;
//! let runner = SshRunner::new(server, SshOptions::new("/var/lib/sokmo/known_hosts/server-1"))?;
//! let health = HttpHealthChecker::new(Duration::from_secs(5))?;
//! let outcome = run_deploy(&plan, &runner, &health, &mut |event: StepEvent| println!("{event:?}")).await;
//! println!("{}", outcome.status());
//! # Ok(())
//! # }
//! ```
//!
//! [`ProvisionPlan`] (US-1), [`SitePlan`] (US-2) and [`RollbackPlan`] (US-4) work the same way.
//!
//! Nothing here touches the panel's database: the observer and the outcome are how results get
//! out.

pub mod agent;
pub mod arrival;
pub mod build;
pub mod certificate;
pub mod copies;
pub mod database;
pub mod database_programs;
pub mod deploy;
pub mod diagnosis;
pub mod error;
pub mod failures;
pub mod health;
pub mod horizon;
pub mod job;
pub mod known;
pub mod laravel_php;
pub mod look;
pub mod mysql;
pub mod php;
pub mod protection;
pub mod provision;
pub mod redis;
pub mod release_copy;
pub mod restore;
pub mod runner;
pub mod security;
pub mod shell;
pub mod site;
pub mod step;
pub mod target;
pub mod trial;
pub mod updates;
pub mod uploads;
pub mod visitors;
pub mod web_server;

pub use arrival::{Arrival, CloudflareNetworks, Network};
pub use deploy::{
    DeployOptions, DeployOutcome, DeployPlan, DomainProblem, DomainTrouble, LiveRelease, RollbackOutcome, RollbackPlan,
    run_deploy, run_rollback,
};
pub use diagnosis::{Cause, Diagnosis, Finding, classify};
pub use error::{HealthError, PlanError, RunnerError, ScriptsError, ValidationError};
pub use health::{FakeHealth, FakeHealthChecker, HealthChecker, HealthResponse, HttpHealthChecker, Place};
pub use provision::{
    PROVISION_STEPS, ProvisionOutcome, ProvisionPlan, ProvisionScript, ProvisionScripts, RestartWait, run_provision,
};
pub use runner::{
    CommandExit, FakeResponse, FakeRunner, LocalRunner, OutputLine, OutputRoom, OutputStream, RemoteCommand, Runner,
    RunningCommand, SshOptions, SshRunner,
};
pub use site::{
    ENV_KEY_MOVED, ENV_NOT_KNOWN, ENV_NOT_REPLACED, ENV_UNCHANGED, SiteFile, SiteFiles, SitePlan, SiteSetupOutcome,
    SiteTemplates, TemplateError, UNIT_RESTART_TIMEOUT, WORKER_STOP_SECS, app_key_command, env_replace_command,
    env_write_command, render_template, run_site_setup,
};
pub use step::{Observer, PlannedStep, StepEvent, StepStatus};
pub use target::{
    MAX_ALIASES, MAX_QUEUES, MAX_WORKERS, Release, Runtime, ServerTarget, SiteTarget, UnknownRuntime, Workers,
    is_queue_name, www_counterpart,
};
pub use web_server::{Tuned, UnknownWebServer, WebServer};
