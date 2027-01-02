//! Telling the team what Sokmo saw: a site went down or came back, a deploy ended, a server finished
//! provisioning.
//!
//! Each team adds channels (a signed webhook, Slack, Discord, Telegram or email) and picks the
//! events each one hears about. [`notify`] writes one [`Delivery`] per subscribed channel and
//! queues a [`DeliverNotification`] job for it, so a slow or broken channel never holds up a
//! deploy. The job retries with backoff and keeps the outcome of its last attempt on the delivery.
//!
//! [`rules`] says what a channel wants to hear and when. A message that has to wait for the end of
//! its quiet hours is kept as a held delivery and leaves with [`release_held`].

mod certificate;
mod channel;
mod config;
mod delivery;
mod deployments;
mod digest;
mod email;
mod escalation;
mod events;
mod heartbeat;
mod held;
mod monitor;
mod outages;
mod rules;
mod transport;

use laravel::db;
use laravel::model::create;
use laravel::prelude::*;
use serde::{Deserialize, Serialize};

use crate::support::writes::once;

pub(crate) use certificate::certificate_notice;
pub use channel::{Channel, ChannelEvents, ChannelKind, ChannelPolicy, ChannelSecrets, ChannelSettings, EventName};
pub use config::NotificationSettings;
pub(crate) use delivery::retry_unqueued;
pub use delivery::{DeliverNotification, Delivery, DeliveryStatus, MAX_ATTEMPTS, backoff};
pub use deployments::{deploy_finished, deploy_start_failed};
pub use digest::send_digests;
pub(crate) use email::framed;
pub use email::{AlertEmail, Check, DayPicture, Need, OutagePicture, Picture, Row, Step};
pub use escalation::{OutageEscalation, escalate_outages};
pub(crate) use events::{
    AgentRepair, FailedBackups, agent_recovered, agent_silent, backups_failed, backups_missing, backups_recovered,
    check_refuses_much, database_down, database_recovered, database_unchecked, metric_notice, panel_copy_failed,
    panel_copy_missing, panel_copy_works, panel_security, redis_has_room, redis_nearly_full, restore_tests_failed,
    restore_tests_passed, scheduler_status, server_down, server_recovered, services_stopped, sites_stopped, watch_over,
};
pub use events::{
    SeenOutage, database_password_stuck, environment_failure, provision_finished, site_down, site_recovered,
    site_removal_failure, test_message,
};
pub use heartbeat::{PanelHeartbeat, heartbeat_url, send_heartbeat};
pub(crate) use heartbeat::{deploy_worker_sign, worker_signs};
pub use held::release_held;
pub use monitor::{SiteMonitor, observe, observe_way, tells_next};
pub(crate) use outages::{
    Answered, Ended, Subject, answered as outage_answered, ended as outage_ended, failed as outage_failed,
};
pub use outages::{Outage, OutagePolicy, prune_outages};
pub use rules::{ChannelRules, MinSeverity};
pub(crate) use transport::is_local_name;
pub use transport::{NO_MAIL_SERVER, is_public_ip, signature};

/// What a channel can subscribe to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum EventType {
    SiteDown,
    SiteRecovered,
    SchedulerStopped,
    EnvironmentFailed,
    SiteRemovalFailed,
    DeploySucceeded,
    DeployFailed,
    DeployRolledBack,
    ProvisionSucceeded,
    ProvisionFailed,
    ServerDown,
    ServerRecovered,
    /// The server answers over SSH, independently of its agent.
    AgentSilent,
    AgentRecovered,
    /// Services did not come back after the server installed updates or was started again.
    ServiceStopped,
    /// A database program that sites use takes no connections, or does again.
    DatabaseDown,
    DatabaseRecovered,
    /// A warning for channels that watch databases, without opening an outage.
    DatabaseUnchecked,
    CpuHigh,
    CpuRecovered,
    MemoryHigh,
    MemoryRecovered,
    DiskLow,
    DiskRecovered,
    /// A deploy or rollback an AI agent started through MCP, whatever its outcome.
    AgentDeploy,
    /// Scheduled backups failed twice, or work again.
    BackupFailed,
    /// There is no good backup for two days, or there is one again.
    BackupMissing,
    /// The weekly test found a backup that does not restore, or one passed again.
    RestoreTestFailed,
    /// A limit refuses far more than usual, or the days of Watch are over.
    SiteProtection,
    /// The Redis of a site is nearly full, or has room again.
    RedisFull,
    /// A new version of the panel closes a security problem that this one has.
    PanelSecurity,
    /// A certificate is close to its end, or has been renewed.
    CertificateEndsSoon,
    /// A message sent from the Notifications page to check a channel. Nothing subscribes to it.
    Test,
    // These three follow from a channel's own settings, so nothing subscribes to them either.
    /// Something stays down and nobody reacted.
    StillDown,
    DailyDigest,
    /// What waited for the end of the quiet hours, in one message.
    QuietHours,
}

impl EventType {
    /// The events a channel may subscribe to, in the order the Notifications page lists them.
    pub const SUBSCRIBABLE: [EventType; 29] = [
        Self::SiteDown,
        Self::SiteRecovered,
        Self::SchedulerStopped,
        Self::EnvironmentFailed,
        Self::SiteRemovalFailed,
        Self::DeploySucceeded,
        Self::DeployFailed,
        Self::DeployRolledBack,
        Self::ProvisionSucceeded,
        Self::ProvisionFailed,
        Self::ServerDown,
        Self::ServerRecovered,
        Self::ServiceStopped,
        Self::DatabaseDown,
        Self::DatabaseRecovered,
        Self::CpuHigh,
        Self::CpuRecovered,
        Self::MemoryHigh,
        Self::MemoryRecovered,
        Self::DiskLow,
        Self::DiskRecovered,
        Self::AgentDeploy,
        Self::BackupFailed,
        Self::BackupMissing,
        Self::RestoreTestFailed,
        Self::SiteProtection,
        Self::RedisFull,
        Self::PanelSecurity,
        Self::CertificateEndsSoon,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::SiteDown => "Site down",
            Self::EnvironmentFailed => "Environment update failed",
            Self::SiteRemovalFailed => "Site deletion failed",
            Self::SiteRecovered => "Site recovered",
            Self::SchedulerStopped => "Scheduler stopped",
            Self::DeploySucceeded => "Deploy succeeded",
            Self::DeployFailed => "Deploy failed",
            Self::DeployRolledBack => "Deploy rolled back",
            Self::ProvisionSucceeded => "Server ready",
            Self::ProvisionFailed => "Server setup failed",
            Self::ServerDown => "Server unreachable",
            Self::ServerRecovered => "Server reachable again",
            Self::AgentSilent => "Agent not answering",
            Self::AgentRecovered => "Agent answering again",
            Self::ServiceStopped => "Service did not start again",
            Self::DatabaseDown => "Database stopped",
            Self::DatabaseUnchecked => "Database check failed",
            Self::DatabaseRecovered => "Database working again",
            Self::CpuHigh => "High CPU load",
            Self::CpuRecovered => "CPU load back to normal",
            Self::MemoryHigh => "High memory use",
            Self::MemoryRecovered => "Memory use back to normal",
            Self::DiskLow => "Low disk space",
            Self::DiskRecovered => "Disk space back to normal",
            Self::AgentDeploy => "Deploy by an AI client",
            Self::BackupFailed => "Backup failed",
            Self::BackupMissing => "No recent backup",
            Self::RestoreTestFailed => "Restore test failed",
            Self::SiteProtection => "Protection of a site",
            Self::RedisFull => "Redis nearly full",
            Self::CertificateEndsSoon => "Certificate ends soon",
            Self::PanelSecurity => "Security update for Sokmo",
            Self::Test => "Test message",
            Self::StillDown => "Still down",
            Self::DailyDigest => "Daily summary",
            Self::QuietHours => "After quiet hours",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::EnvironmentFailed => "Writing the environment, restarting the site or checking its health failed.",
            Self::SiteRemovalFailed => "Site deletion stopped and needs attention.",
            Self::SiteDown => "A site failed its /up check several minutes in a row. One alert per incident.",
            Self::SiteRecovered => "A site that was down answers /up with 200 again.",
            Self::SchedulerStopped => "Scheduled tasks stop running or start running again.",
            Self::DeploySucceeded => "A deploy or rollback finished and passed its health check.",
            Self::DeployFailed => "A deploy or rollback stopped with an error.",
            Self::DeployRolledBack => "Sokmo restored a previous release and checked its health.",
            Self::ProvisionSucceeded => "A server is set up and ready for sites.",
            Self::ProvisionFailed => "The setup of a server stopped at a step.",
            Self::ServerDown => {
                "Sokmo cannot reach a server over SSH. This also covers sites that went down with it, or an agent that has not answered for an hour."
            }
            Self::ServerRecovered => "Sokmo can reach the server again. This also covers an agent that answers again.",
            Self::AgentSilent => "The agent has not answered for an hour while SSH works.",
            Self::AgentRecovered => "The agent answers again.",
            Self::ServiceStopped => "A service did not start again after updates or a restart of the server.",
            Self::DatabaseDown => {
                "PostgreSQL, MySQL or MariaDB accepts no connections for several checks in a row. This also warns you if Sokmo cannot check it for 10 minutes."
            }
            Self::DatabaseUnchecked => "Sokmo could not check a database for 10 minutes.",
            Self::DatabaseRecovered => "PostgreSQL, MySQL or MariaDB accepts connections again.",
            Self::CpuHigh => "Load per CPU stays high for about 10 minutes.",
            Self::CpuRecovered => "CPU load is back to normal.",
            Self::MemoryHigh => "Memory use stays high for about 10 minutes.",
            Self::MemoryRecovered => "Memory use is back to normal.",
            Self::DiskLow => "Disk space stays low for about 5 minutes.",
            Self::DiskRecovered => "The server has enough disk space again.",
            Self::AgentDeploy => "An AI client deployed or rolled back a site through MCP.",
            Self::BackupFailed => "A scheduled backup failed twice in a row, or works again.",
            Self::BackupMissing => "A site with a schedule has no good backup for 2 days, or has one again.",
            Self::RestoreTestFailed => "The weekly test could not restore a backup, or it can restore it again.",
            Self::SiteProtection => "Protection refuses far more than usual, or its watch period is over.",
            Self::RedisFull => "The Redis of a site is 80% full, or has room again.",
            Self::CertificateEndsSoon => "A site’s certificate has a week or less left, or it has been renewed.",
            Self::PanelSecurity => {
                "A new version fixes a security problem in yours. Only the team of the panel's owner is told."
            }
            Self::Test => "A test message from the Notifications page.",
            Self::StillDown => "A site, a server or a database stays down and nobody has reacted.",
            Self::DailyDigest => "One message a day with the state of your sites.",
            Self::QuietHours => "Messages that waited for the end of the quiet hours.",
        }
    }

    /// Whether a new channel subscribes to this event unless the owner picks otherwise.
    pub fn is_default(self) -> bool {
        !matches!(self, Self::DeploySucceeded | Self::AgentDeploy | Self::Test)
    }
}

/// How bad the news is, for the colour of a Discord embed or an email subject.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Success,
    Warning,
    Danger,
}

/// The message every channel renders in its own format. It never holds a secret: no `.env`
/// values, tokens or webhook URLs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub title: String,
    pub text: String,
    pub severity: Severity,
    /// Where in the panel to look, such as the deployment's log.
    pub url: Option<String>,
    /// Short labelled values, such as the site and the release.
    pub facts: Vec<Fact>,
    /// What an email draws. The other channels say it in words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<Picture>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fact {
    pub label: String,
    pub value: String,
    /// Only for a program behind a webhook. People read it in the text already.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub data_only: bool,
}

impl Fact {
    pub fn new(label: &str, value: impl Into<String>) -> Self {
        Self {
            label: label.to_owned(),
            value: value.into(),
            data_only: false,
        }
    }

    pub fn data(label: &str, value: impl Into<String>) -> Self {
        Self {
            data_only: true,
            ..Self::new(label, value)
        }
    }
}

/// Something that happened to one team, ready to send.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Notice {
    pub team_id: u64,
    pub event: EventType,
    /// A second event that also reaches its subscribers, such as [`EventType::AgentDeploy`] for a
    /// deploy an agent started. A channel subscribed to both still gets one message.
    pub also: Option<EventType>,
    pub message: Message,
}

/// A [`Notice`] as it is saved until its deliveries are. After going back to an older panel, that one can
/// find an event which it does not know.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedNotice {
    pub team_id: u64,
    pub event: EventName,
    pub also: Option<EventName>,
    pub message: Message,
}

impl From<Notice> for SavedNotice {
    fn from(notice: Notice) -> Self {
        Self {
            team_id: notice.team_id,
            event: notice.event.into(),
            also: notice.also.map(EventName::from),
            message: notice.message,
        }
    }
}

impl SavedNotice {
    fn reaches(&self, channel: &Channel) -> bool {
        let subscribed = channel.subscribes_to_name(&self.event)
            || (self.also.as_ref()).is_some_and(|also| channel.subscribes_to_name(also));
        let severity = match self.event.known() {
            Some(event) => MinSeverity::of(event, self.message.severity),
            None => self.message.severity.into(),
        };
        subscribed && severity >= channel.min_severity
    }
}

/// Queues the notice for every channel of the team that subscribes to it, and returns how many
/// deliveries were queued.
pub async fn notify(notice: impl Into<SavedNotice>) -> laravel::Result<usize> {
    notify_with(notice, &[]).await
}

/// [`notify`] that also reaches the channels in `told`, whatever they subscribe to: they heard about
/// the outage because nobody reacted, so they must hear that it is over.
pub(crate) async fn notify_with(notice: impl Into<SavedNotice>, told: &[u64]) -> laravel::Result<usize> {
    let notice = notice.into();
    let channels = Channel::known()
        .filter(Channel::team_id.eq(notice.team_id))
        .order_by(Channel::id)
        .get()
        .await?;
    let mut queued = 0;

    for channel in channels
        .iter()
        .filter(|channel| notice.reaches(channel) || told.contains(&channel.id))
    {
        deliver(channel, notice.event.clone(), &notice.message).await?;
        queued += 1;
    }

    Ok(queued)
}

/// [`notify`] without the channels that subscribe to `heard`: they know already.
pub(crate) async fn notify_others(notice: Notice, heard: EventType) -> laravel::Result<()> {
    let notice = SavedNotice::from(notice);
    let channels = Channel::known()
        .filter(Channel::team_id.eq(notice.team_id))
        .order_by(Channel::id)
        .get()
        .await?;
    for channel in channels
        .iter()
        .filter(|channel| notice.reaches(channel) && !channel.subscribes_to(heard))
    {
        deliver(channel, notice.event.clone(), &notice.message).await?;
    }
    Ok(())
}

/// [`notify`] for code that must carry on whatever happens, such as a deploy: a failure is
/// logged, never returned.
pub async fn notify_quietly(notice: Notice) {
    let event = notice.event;
    let team_id = notice.team_id;

    if let Err(error) = notify(notice).await {
        tracing::error!(%error, ?event, team_id, "could not queue notifications");
    }
}

/// Writes the delivery and queues the job that sends it.
pub async fn deliver(channel: &Channel, event: impl Into<EventName>, message: &Message) -> laravel::Result<Delivery> {
    let event = event.into();
    once(async {
        let delivery = create!(Delivery {
            team_id: channel.team_id,
            channel,
            event,
            title: truncate(&message.title, 250),
            message,
        })
        .await?;
        let job = DeliverNotification {
            delivery: delivery.clone(),
        };
        db::after_commit(async move || job.enqueue().await).await?;
        Ok(delivery)
    })
    .await
}

/// The panel's address for a path such as `/sites/4`.
pub(crate) fn panel_url(path: &str) -> String {
    format!("{}{path}", laravel::config().app.url.trim_end_matches('/'))
}

/// Cuts `text` to at most `max` characters, ending with an ellipsis when it had to cut.
pub(crate) fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }

    let mut cut: String = text.chars().take(max.saturating_sub(1)).collect();
    cut.push('…');
    cut
}
