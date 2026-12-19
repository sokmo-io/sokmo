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
    servers: ServerSummary[];
    diary: DiaryEntry[];
}

export interface ServersIndexPageProps {
    servers: ServerSummary[];
}

export interface ServerShowPageProps {
    server: ServerDetail;
    steps: ProvisionStep[];
    sites: SiteUnit[];
    /** Missing until Oyen has measured the server once. */
    metrics?: ServerMetrics | null;
    /** SOKMO_PANEL_IP is not set, so fail2ban on the server may ban the panel itself. */
    panel_ip_missing?: boolean;
    /** Owners and admins change settings; when false, owner/admin-only actions are hidden. Missing = allowed. */
    can_manage?: boolean;
}

export interface SitesIndexPageProps {
    sites: SiteRow[];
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
}

export interface ErrorPageProps {
    /** The contract's prop. */
    status?: number;
    /** What Laravel for Rust's error_page sends: `{ status, message }`. */
    error?: { status: number; message?: string };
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
