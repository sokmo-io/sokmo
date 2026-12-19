/*
 * Props of each Inertia page, one interface per page in
 * docs/build/CONTRACT.md. Shared props come from ./shared.
 */
import type {
    AccessToken,
    AuditEntry,
    ChannelTypeOption,
    Daemon,
    DeploymentCause,
    DeploymentDetail,
    DeploymentRow,
    DeploymentStep,
    DiaryEntry,
    EnvKey,
    EventTypeOption,
    FleetCountsProp,
    HealthCheck,
    LogLine,
    McpTool,
    NotificationChannel,
    NotificationDelivery,
    OverviewSummary,
    ProvisionStep,
    ServerDetail,
    ServerMetrics,
    ServerOption,
    ServerSummary,
    SiteDetail,
    SiteRow,
    SiteUnit,
    Timestamp,
} from './models';

export interface LoginPageProps {
    errors?: Partial<Record<'email' | 'password', string>>;
}

export interface OverviewPageProps {
    summary: OverviewSummary;
    /** The same counts the shared `fleet.counts` carries. */
    counts?: FleetCountsProp | null;
    servers: ServerSummary[];
    diary: DiaryEntry[];
    /**
     * Optional, not sent yet: deploys per day for the last 14 days, oldest
     * first, for the Overview's bar chart. Hidden when missing.
     */
    deploys_per_day?: DeployDay[] | null;
}

/** One day of deploys: `date` is YYYY-MM-DD in the team's time zone. */
export interface DeployDay {
    date: string;
    succeeded: number;
    /** Failed and rolled back together. */
    failed: number;
}

export interface ServersIndexPageProps {
    servers: ServerSummary[];
}

export interface ServerShowPageProps {
    server: ServerDetail;
    steps: ProvisionStep[];
    sites: SiteUnit[];
    /** Missing until the server has been measured once. */
    metrics?: ServerMetrics | null;
    /** SOKMO_PANEL_IP is not set, so fail2ban on the server may ban the panel itself. */
    panel_ip_missing?: boolean;
    /** Owners and admins change settings; when false, owner/admin-only actions are hidden. Missing = allowed. */
    can_manage?: boolean;
}

export interface SitesIndexPageProps {
    sites: SiteRow[];
    /** Deploy is allowed from the row; missing = allowed. */
    can_deploy?: boolean;
}

export interface SiteCreatePageProps {
    servers: ServerOption[];
}

export interface SiteShowPageProps {
    site: SiteDetail;
    deployments: DeploymentRow[];
    daemons: Daemon[];
    /** The last 60 health checks, oldest first. */
    pulse: HealthCheck[];
    releases_kept: number;
    /** Owners and admins change settings; when false, owner/admin-only actions are hidden. Missing = allowed. */
    can_manage?: boolean;
    /** Deploy, roll back and restart are allowed; when false they are hidden. Missing = allowed. */
    can_deploy?: boolean;
    /**
     * Optional, not sent yet: daily uptime for the last 90 days, oldest
     * first, for the calendar heatmap. Without it the page shows the last
     * checks only.
     */
    uptime_days?: Array<{ date: string; percent: number | null }> | null;
    /** Optional, not sent yet: the latest deploy's steps, for the step timeline on the site page. */
    latest_steps?: DeploymentStep[] | null;
}

export interface SiteEnvironmentPageProps {
    site: SiteDetail;
    keys: EnvKey[];
    /** Owners and admins change settings; when false, owner/admin-only actions are hidden. Missing = allowed. */
    can_manage?: boolean;
}

export interface DeploymentShowPageProps {
    deployment: DeploymentDetail;
    site: SiteDetail;
    steps: DeploymentStep[];
    log: LogLine[];
    cause?: DeploymentCause | string | null;
    /** Deploy, roll back and restart are allowed; when false they are hidden. Missing = allowed. */
    can_deploy?: boolean;
}

export interface AgentsIndexPageProps {
    tokens: AccessToken[];
    mcp_url: string;
    tools: McpTool[];
    /** Owners and admins change settings; when false, owner/admin-only actions are hidden. Missing = allowed. */
    can_manage?: boolean;
}

export interface AuditIndexPageProps {
    entries: AuditEntry[];
}

export interface TwoFactorChallengePageProps {
    errors?: Partial<Record<'code' | 'recovery_code', string>>;
}

/** The team's registered GitHub App. */
export interface GitHubAppSummary {
    name: string;
    html_url: string;
    /** Where to install the app on repositories; missing when GitHub sent no slug. */
    install_url?: string | null;
    installed: boolean;
}

export interface SettingsGitHubPageProps {
    app?: GitHubAppSummary | null;
    /** The app manifest as a JSON string, posted to GitHub as the `manifest` field. */
    manifest: string;
    /** GitHub's "new app from manifest" URL, with the one-time state. */
    register_url: string;
    webhook_url: string;
    /** Owners and admins change settings; when false, owner/admin-only actions are hidden. Missing = allowed. */
    can_manage?: boolean;
    errors?: Partial<Record<'organization' | 'state' | 'code' | 'installation_id', string>>;
}

export interface TwoFactorState {
    enabled: boolean;
    /** Set up but not confirmed: the QR code and secret are shown until it is. */
    pending: boolean;
    confirmed_at?: Timestamp | null;
    otpauth_url?: string | null;
    /** A server-made SVG of the QR code. */
    qr_svg?: string | null;
    secret?: string | null;
    recovery_codes_left: number;
}

export interface SettingsSecurityPageProps {
    two_factor: TwoFactorState;
    errors?: Partial<Record<'code' | 'password', string>>;
    /** Where this account is signed in. Missing = Sokmo doesn't report sessions yet. */
    sessions?: Array<{
        id: string;
        /** "MacBook Pro", "iPhone". */
        device?: string | null;
        /** "Safari 18 on macOS". */
        browser?: string | null;
        ip?: string | null;
        last_active_at: string;
        /** The session this page was loaded with. */
        current: boolean;
    }>;
    /** The last sign-ins and failed attempts, newest first. Missing = not reported yet. */
    recent_sign_ins?: Array<{
        at: string;
        ip?: string | null;
        browser?: string | null;
        /** False for a failed attempt (wrong password or code). */
        ok: boolean;
        /** Why it failed, e.g. "Wrong code". */
        reason?: string | null;
    }>;
    /** When the password was last changed. */
    password_changed_at?: string | null;
}

export interface ErrorPageProps {
    /** The contract's prop. */
    status?: number;
    /** What Laravel for Rust's error_page sends: `{ status, message }`. */
    error?: { status: number; message?: string };
    /** The failed request's id, for a 5xx, so a report can point at the log line. */
    request_id?: string;
}

export interface SettingsNotificationsPageProps {
    channels: NotificationChannel[];
    event_types: EventTypeOption[];
    /** The latest 25 deliveries, newest first. */
    deliveries: NotificationDelivery[];
    channel_types: ChannelTypeOption[];
    /** Owners and admins add, change and test channels; everyone else reads. */
    can_manage: boolean;
}
