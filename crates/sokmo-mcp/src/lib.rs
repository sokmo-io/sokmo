//! Sokmo's MCP server.
//!
//! Coding agents call Sokmo's tools over MCP's Streamable HTTP transport, authenticated with a
//! personal access token. This crate holds everything except the data: the backend plugs in
//!
//! - a [`PanelApi`] that reads and changes servers and sites for the caller's team,
//! - a [`TokenVerifier`] that turns a Bearer token into a [`Caller`] (team, token name, scope),
//! - an [`AuditSink`] that writes one [`AuditEntry`] per tool call,
//!
//! and mounts [`McpService`] at `/mcp`.
//!
//! The tools are listed in `docs/mcp.md`. A token's [`Scope`] decides which it may call
//! ([`authorize`]): `read` tokens call the read tools, `deploy` tokens also deploy, roll back
//! and restart. A denied call gets a JSON-RPC error with code [`FORBIDDEN`] and changes nothing.
//!
//! ```
//! use std::sync::Arc;
//! use sokmo_mcp::memory::{InMemoryAudit, InMemoryPanel, InMemoryVerifier};
//! use sokmo_mcp::{McpConfig, McpService};
//!
//! let service = McpService::new(
//!     Arc::new(InMemoryPanel::new()),
//!     Arc::new(InMemoryVerifier::new()),
//!     Arc::new(InMemoryAudit::new()),
//!     McpConfig::default().with_allowed_hosts(["panel.example.com"]),
//! );
//! // `service` is a `tower::Service<http::Request<B>>`: mount it at `/mcp`.
//! # drop(service);
//! ```

mod audit;
mod auth;
mod http;
pub mod memory;
mod panel;
mod scope;
mod server;
mod tools;

pub use audit::{AuditEntry, AuditError, AuditOutcome, AuditSink};
pub use auth::{TokenVerifier, VerifyError};
pub use http::{McpBody, McpConfig, McpService};
pub use panel::{
    AppCommand, AppLog, AppPhp, ApplyTuning, Arrival, ArrivalWay, BackupState, Backups, BranchList, Build,
    BuildFrontend, BuildState, BuildWorkflow, BuildsOn, Caller, ChangedBefore, ChosenManager, CommandResult,
    ConnectCommand, Daemon, DaemonKind, DaemonRestarted, DatabaseChoice, DatabaseKindChoice, DatabaseQueued, DeployLog,
    Deployment, DeploymentStarted, DeploymentStatus, DeploymentStep, DnsRecord, DnsStatus, EnvKey, EnvList, EnvSaved,
    EnvType, EnvValue, FailedJob, FailedStore, FailureKind, FolderApp, Found, HealthCheck, InstalledProgram, JobOrigin,
    JobRetried, LastBuild, MAX_APP_LOG_LINES, MeasurementStatus, Member, MemberList, MemberRole, MetricPoint,
    MetricsSnapshot, MetricsWindow, NewServer, NewSite, PanelApi, PanelError, Protection, ProtectionFiles,
    ProtectionLimit, ProtectionMode, Provider, QueueCounts, QueueDriver, QueueState, QueueStatus, Release, Repository,
    RepositoryApp, RepositoryList, Runtime, SecurityAccepted, SecurityThing, Server, ServerDatabase, ServerInstall,
    ServerList, ServerMetrics, ServerSecurity, ServerStatus, ServerTuning, SetArrival, SetBuild, SetEnv, SetProtection,
    SetVisitors, Site, SiteChange, SiteCreated, SiteList, SiteSetup, SiteState, SiteStatus, StepStatus,
    StoppedDatabase, StopsAt, Trigger, TunedSite, TuningChoice, TuningRun, VisitorAnswer, VisitorChoice,
    VisitorQuestion, Visitors, WebServer, WrongDnsRecord,
};
pub use panel::{FailedBuild, Finding};
pub use scope::{ParseScopeError, Scope, authorize};
pub use server::{FORBIDDEN, SokmoMcp};
pub use tools::{ToolInfo, ToolName, UnknownTool, tool_catalog};
