/*
 * Props of each Inertia page, one interface per page. Shared props come from ./shared.
 */
import type { PanelSecurity } from './shared';
import type { SecurityFleet, SecurityReport } from './security';
import type { RedisChange, RedisNow, SiteRedis } from './redis';
import type { HorizonChoice, HorizonNow } from './horizon';
import type { TuningReport } from './tuning';
import type { PostgresChoice } from '@/components/PostgresVersion';
import type { PhpDefaults } from '@/lib/findings';
import type { StatusPageFields } from '@/lib/statusPages';
import type {
    AccessToken,
    AuditEntry,
    ChannelTypeOption,
    Daemon,
    DatabaseCopy,
    OtherCopies,
    DeployChanges,
    DeploymentBuild,
    DeploymentCause,
    DeploymentDetail,
    DeploymentRow,
    DeploymentStatus,
    DeploymentStep,
    DiaryEntry,
    DiskOutlook,
    BeforeFirstDeploy,
    EnvKey,
    LeftOut,
    EventTypeOption,
    FailedBuild,
    FleetCountsProp,
    HealthCheck,
    Heartbeat,
    ListedDeployment,
    LogLine,
    McpTool,
    NotificationChannel,
    NotificationDelivery,
    Outage,
    ProvisionStep,
    PublicId,
    ServerDetail,
    Runtime,
    ServerReading,
    ServerRole,
    ServerStatus,
    ServerMetrics,
    MetricsWeek,
    SiteAnswerTimes,
    DatabaseHost,
    ServerOption,
    ServerMarks,
    ServerSummary,
    ServerComposer,
    ServerInstalls,
    ServerUpdates,
    DatabaseKind,
    OutputLine,
    ServerMemory,
    ServerProgram,
    SiteArrival,
    SiteDetail,
    SitePush,
    MissingExtension,
    NamedExtension,
    PhpExtensions,
    PhpValues,
    ProtectionAlert,
    ProtectionListed,
    SitePhp,
    SiteBuild,
    SiteProtection,
    SiteDomains,
    SiteRow,
    SiteStatus,
    SiteUnit,
    WebServer,
    WhatChanged,
    WhereItStops,
    SiteIncident,
    DnsTarget,
    StatusPageDetail,
    StatusPageDomain,
    StatusPageImage,
    StatusPageRow,
    StatusSiteOption,
    Backup,
    BackupKey,
    BackupPlan,
    PanelCopyState,
    BackupDisk,
    BackupNight,
    BackupSite,
    Restore,
    RestoreTests,
    BackupSummary,
    TeamNights,
    NewSitesPlan,
    OldServer,
    StorageConnection,
    SiteStorage,
    StorageOption,
    Timestamp,
    SavedScope,
} from './models';
import type { MakingPair, PairDatabase } from './making';
import type { Project, SavedRole, TeamRole } from './shared';

export interface TeamMember {
    id: PublicId;
    name: string;
    /** Only for owners and admins. */
    email?: string;
    role: SavedRole;
    last_active_at: Timestamp | null;
    is_you: boolean;
    can_manage: boolean;
    /** Servers where this person has an SSH key on root. */
    root_servers?: string[];
}

export interface TeamInvitation {
    id: PublicId;
    email: string;
    role: SavedRole;
    invited_by: string;
    expires_at: Timestamp;
    /** False once the person who invited may no longer give this role: the link is dead. */
    backed: boolean;
    can_manage: boolean;
}

export interface TeamPageProps {
    members: TeamMember[];
    invitations?: TeamInvitation[];
    /** Sites whose server has not confirmed the latest SSH keys. */
    unsynced_sites?: string[];
    can_invite?: boolean;
    grantable_roles?: TeamRole[];
    is_last_owner?: boolean;
    /** The panel can send email. */
    mail_ready?: boolean;
}

export interface OpenInvitation {
    id: string;
    team: string;
    role: TeamRole;
    invited_by: string;
    email: string;
    expires_at: Timestamp;
    /** What the role may do, one line each. */
    can: string[];
    /** A new account needs the code that Sokmo sends to the address. */
    sends_code: boolean;
    next: 'join' | 'switch_account' | 'account' | 'code' | 'has_account';
    /** The account on this page while it waits for its code. */
    waiting: string | null;
}

export interface InvitationPageProps {
    /** Null for any link that does not work, whatever the reason. */
    invitation: OpenInvitation | null;
}

/** The account that a link from the panel's server opens again. */
export interface OpenRescue {
    id: number;
    email: string;
    /** Saving removes the passkeys and the authenticator app too. */
    second_factor: boolean;
    /** The email of somebody else who is signed in here. Saving signs them out. */
    signs_out: string | null;
}

export interface RescuePageProps {
    /** Null for any link that does not work, whatever the reason. */
    rescue: OpenRescue | null;
    errors?: { rescue?: string };
}

export interface LoginPageProps {
    errors?: Partial<Record<'email' | 'password', string>>;
}

export type OverviewSiteState = 'down' | 'slow' | 'deploying' | 'unchecked' | 'waiting' | 'up';

export type SiteStates = Record<OverviewSiteState, number>;

export interface OverviewSummary {
    sites: SiteStates;
    servers: { total: number; waiting: number; unreachable: number; failed: number; stopped: number };
    last_check_seconds?: number;
}

/** One line for each cause, the worst first. */
export type OverviewTrouble =
    | { kind: 'after_deploy'; sites: number; names: string[]; since: Timestamp | null }
    /** `status_code` is 0 when there was no answer. */
    | { kind: 'same_answer'; status_code: number; sites: number; names: string[]; since: Timestamp | null }
    | {
          kind: 'sites';
          server_id: PublicId;
          server_name: string;
          sites: number;
          down: number;
          since: Timestamp | null;
      }
    | {
          kind: 'site';
          id: PublicId;
          name: string;
          server_name: string;
          problem: 'down' | 'setup_failed' | 'removal_failed';
          since: Timestamp | null;
          after_deploy: boolean;
          /** Of its last check; 0 when there was no answer. */
          status_code: number | null;
      }
    | {
          kind: 'unreachable';
          server_id: PublicId;
          server_name: string;
          since: Timestamp | null;
          sites: number;
          down: number;
      }
    | { kind: 'setup_failed'; server_id: PublicId; server_name: string; step: number; runs_panel?: boolean }
    | {
          kind: 'database';
          server_id: PublicId;
          server_name: string;
          programs: DatabaseKind[];
          since: Timestamp | null;
          /** How many sites use them, and how many of those are down. */
          sites: number;
          down: number;
      }
    | {
          kind: 'alerts';
          server_id: PublicId;
          server_name: string;
          alerts: string[];
          /** While the last measurement is fresh. */
          levels?: {
              cpu: number | null;
              memory: number | null;
              disk: number | null;
              disk_bytes: [number, number] | null;
          };
      }
    | { kind: 'servers'; problem: 'unreachable' | 'failed' | 'database' | 'alerts'; servers: number; names: string[] }
    | { kind: 'slow'; sites: number; slowest: Array<{ id: PublicId; name: string; response_ms: number }> }
    | { kind: 'restart'; servers: number; names: string[]; server_id?: PublicId };

export interface MapServer {
    id: PublicId;
    name: string;
    role?: ServerSummary['role'];
    status: ServerSummary['status'];
    unreachable_since?: Timestamp;
    open_alerts?: string[];
    stopped?: DatabaseKind[];
    states: SiteStates;
    /** Sites that are down, or that could not be set up or deleted. */
    failing: number;
    /** All that are not up, and as many that are up as may fit. */
    sites: Array<{ id: PublicId; name: string; state: OverviewSiteState }>;
}

export interface OverviewMap {
    /** The worst first. */
    servers: MapServer[];
    /** The servers without a line. */
    rest: { servers: number; states: SiteStates; unsettled: boolean } | null;
}

/** The levels in percent. */
export interface ServerUsage {
    id: PublicId;
    name: string;
    cpu: number | null;
    memory: number | null;
    disk: number | null;
}

export interface AnswerTimes {
    typical: number | null;
    /** The last hour, oldest first. */
    points: Array<{
        at: Timestamp;
        typical: number | null;
        /** 5% of the answers were slower than this. */
        slowest: number | null;
        checks: number;
        failed: number;
    }>;
}

export interface OverviewPageProps {
    /** The project of `?project=`. */
    project?: Project | null;
    summary: OverviewSummary;
    /** The newest deploy that failed and put the last release back, while no site is down. */
    went_back?: { deployment_id: PublicId; site: string; at: Timestamp } | null;
    troubles: OverviewTrouble[];
    troubles_total: number;
    map: OverviewMap;
    /** With a few sites, or all of them on one server: the first of them. */
    sites: SiteRow[];
    /** With a few servers: how full they are. */
    servers: ServerSummary[];
    /** With more servers: each one that was measured lately. */
    usage: ServerUsage[];
    answer_times?: AnswerTimes;
    diary: DiaryEntry[];
    /** The last 14 days, oldest first. */
    deploys_per_day: DeployDay[];
}

/** A site that is down, or that could not be set up or deleted. */
export type FailingSite = Pick<
    SiteRow,
    'id' | 'name' | 'server_id' | 'server_name' | 'status' | 'down_since' | 'setup_failed' | 'removal_error'
>;

export interface ServerProblem {
    id: PublicId;
    name: string;
    status: ServerSummary['status'];
    unreachable_since?: Timestamp | null;
    open_alerts: string[];
    marks?: Partial<ServerMarks>;
    /** How many sites of the page run on it. */
    sites: number;
}

/** One day of deploys: `date` is YYYY-MM-DD in the team's time zone. */
export interface DeployDay {
    date: string;
    succeeded: number;
    /** Failed, and the last release was put back. */
    went_back: number;
    failed: number;
}

export interface ServersIndexPageProps {
    project?: Project | null;
    servers: ServerSummary[];
    /** With a few servers: their sites, for the cards. */
    sites?: SiteUnit[];
    /** With many servers: how many sites each has. A server without any is left out. */
    site_counts?: Record<PublicId, { total: number; down: number }> | null;
}

export interface DropletSize {
    slug: string;
    /** DigitalOcean's name for the kind of size, such as "Basic". */
    family: string;
    memory_mb: number;
    vcpus: number;
    disk_gb: number;
    /** US dollars, with the digits DigitalOcean gave. */
    price_monthly: string;
    /** The regions that have it now. */
    regions: string[];
}

/** The panel's own address, while servers can't call it back. */
export interface PanelAddress {
    current: string;
    /** The settings file that holds it. */
    file: string;
    /** Sokmo runs on somebody's own computer. */
    local: boolean;
    /** Sokmo runs from the Docker image. */
    docker: boolean;
}

export interface CreateDropletPageProps {
    missing_address: PanelAddress | null;
    account: { token_hint: string | null; token_changed_at: string } | null;
    scopes: string[];
    /** Names this one order, so it can't create two droplets. */
    attempt: string;
    /** The failed droplet that this one takes the place of. */
    again: {
        server_id: PublicId;
        name: string;
        role: ServerRole;
        web_server: WebServer;
        postgres_version: number;
        region: string;
        image: string;
        /** It is one of two servers that belong together, so its job and its region stay. */
        paired: boolean;
    } | null;
    postgres_versions: PostgresChoice[];
    postgres_default: number;
    /** For a database server that is made with its app server; the suggested one first. */
    pair_databases: PairDatabase[];
    /** Loads after the page; missing without an account. */
    offer?: {
        catalog: {
            regions: { slug: string; name: string }[];
            sizes: DropletSize[];
            images: { slug: string; name: string }[];
        } | null;
        error: string | null;
        token_problem: boolean;
    };
}

export type ServerTab =
    | 'overview'
    | 'sites'
    | 'databases'
    | 'backups'
    | 'access'
    | 'security'
    | 'updates'
    | 'tuning'
    | 'logs'
    | 'settings';

export interface ServersSecurityPageProps {
    fleet: SecurityFleet;
    can_manage: boolean;
}

export type ServerLogName = 'web-server' | 'postgresql' | 'mysql' | 'mariadb' | 'system' | 'agent';

export interface ServerLogs {
    /** The logs of the server itself, the most useful one first. */
    sources: ServerLogName[];
    /** The version that its agent needs for them, when it is older. */
    agent_needed?: string;
    /** The logs of its sites arrive by themselves. */
    sites_live: boolean;
    /** The newest problem that has a log. Without a site it is the agent's. */
    problem?: {
        kind: 'site_down' | 'worker_failed' | 'scheduler_stopped' | 'agent_update_failed';
        since: Timestamp;
        site_id?: PublicId;
    };
}

/** Which lists a server has something in. A page with nothing to say is not in its menu. */
export interface ServerLists {
    sites: boolean;
    databases: boolean;
    backups: boolean;
}

/** The Backups page for the sites of one server. */
export type ServerBackups = Pick<
    BackupsIndexPageProps,
    | 'sites'
    | 'nights'
    | 'summary'
    | 'without_database'
    | 'storage'
    | 'backup_key'
    | 'can_download_key'
    | 'can_plan'
    | 'can_manage'
>;

/** The databases tab: the programs of the server, and what can be added. */
/** A database program that takes no connections, several checks in a row. */
export interface StoppedDatabase {
    kind: DatabaseKind;
    since: Timestamp;
    /** It runs, and takes no connections all the same. */
    runs: boolean;
    /** The first sites that use it, those that are down before the others. */
    sites: Array<{ id: PublicId; name: string }>;
    used_by: number;
    down: number;
}

/** The stopped program that keeps the data of one site. */
export interface SiteDatabaseStopped {
    kind: DatabaseKind;
    since: Timestamp;
    runs: boolean;
    server_id: PublicId;
    server_name: string;
}

export interface ServerPrograms {
    can_start: boolean;
    programs: Array<
        ServerProgram & {
            /** The exact version, such as "9.7.4". */
            release: string | null;
            running: boolean | null;
            connections: number | null;
            max_connections: number | null;
            /** The day of its last fixes. */
            until: string | null;
        }
    >;
    /** Null before the first reading of the server. */
    memory: ServerMemory | null;
    /** What can be added. Empty when the server has one of them, or for a person who may not add one. */
    offers: ProgramOffer[];
    /** The last installation, unless it is over and worked. */
    installation: ProgramInstallation | null;
}

export interface ProgramOffer extends NewProgram {
    /** Why it cannot be added to this server. */
    refusal: string | null;
}

/** A program that Sokmo can add to a server. */
export interface NewProgram {
    kind: DatabaseKind;
    suggested: string;
    versions: Array<{ version: string; until: string }>;
}

export interface ProgramInstallation {
    kind: DatabaseKind;
    version: string;
    state: 'installing' | 'failed' | 'unknown';
    error: string | null;
    log: OutputLine[];
    started_at: Timestamp;
    finished_at: Timestamp | null;
}

/** What a server carries. */
export interface ServerContents {
    databases: number;
    /** The programs that those are in. */
    database_kinds?: DatabaseKind[];
    /** Those that keep the databases of its sites, or those whose sites use its databases. */
    others: Array<{ id: PublicId; name: string }>;
    workers: number;
    /** Sites whose queue workers stopped by themselves. */
    workers_failed: number;
    /** The only one of them. */
    worker_failed_site?: PublicId;
    backed_up: number;
    last_backup_at?: Timestamp;
    latest_deploy?: { id: PublicId; site: string; status: DeploymentStatus; at: Timestamp; build_stopped?: boolean };
    /** In US dollars, when Sokmo made the server. */
    price_monthly?: string;
}

/** The database login of a site on another server than its own. */
export interface LoginElsewhere {
    site: PublicId;
    domain: string;
    server: string;
}

export interface ServerShowPageProps {
    /** Set while the team was told that it is down. */
    outage?: Outage | null;
    database_sizes?: Record<string, number>;
    databases?: {
        name: string;
        kind?: DatabaseKind;
        site_id: string;
        site_name: string;
        status: SiteStatus;
        response_ms?: number | null;
        app_server: string;
        app_server_id: PublicId;
        network?: string | null;
    }[];
    unchecked_databases?: Array<{ kind: DatabaseKind; reason: string; advice: string }>;
    stopped?: StoppedDatabase[];
    /** On the databases tab: those that stayed here without a site. */
    kept_databases?: Array<{
        name: string;
        kind: DatabaseKind;
        domain: string;
        kept_at: Timestamp;
        confirmed: boolean;
    }>;
    /** On the databases tab: logins of removed sites that this server did not say are closed. */
    open_logins?: Array<{ name: string; domain: string }>;
    /** On the databases tab. */
    database_programs?: ServerPrograms;
    server: ServerDetail;
    /** Which part of the page is open. Missing until the server is set up and its host key is known: then all is one page. */
    tab?: ServerTab | null;
    /** On the settings tab. */
    steps?: ProvisionStep[];
    /** The sites tab has the rows of the list of all sites, the overview cards, the others the names and states. */
    sites: SiteUnit[];
    lists?: ServerLists;
    /** On the backups tab. */
    backups?: ServerBackups;
    /** On the logs tab. */
    logs?: ServerLogs;
    /** On the overview. Missing until the server has been measured once. */
    metrics?: ServerMetrics | null;
    /** The latest reading, on the updates tab. */
    snapshot?: ServerMetrics['latest'] | null;
    disk?: DiskOutlook | null;
    /** Sent only when asked for. */
    metrics_week?: MetricsWeek;
    /** What waits and what uses old files. Missing until the server is set up. */
    updates?: ServerUpdates | null;
    /** How many things there are to look at. Null while nobody knows. */
    security_count?: number | null;
    /** On the security tab. */
    security?: SecurityReport;
    /** On the tuning tab. */
    tuning?: TuningReport;
    /** What it installed, on the updates tab. */
    installs?: ServerInstalls;
    /** On the updates tab. Null before the first build on this server. */
    composer?: ServerComposer | null;
    metric_limits?: { cpu: number; memory: number; disk: number };
    /** What visitors without a site get, on the settings tab. Null for a server without sites. */
    visitors?: ServerVisitors | null;
    /** On the settings tab: what Sokmo closes when this silent server is removed with its sites. */
    logins_elsewhere?: LoginElsewhere[];
    /** On the overview. */
    contents?: ServerContents;
    /** On the overview of a server with sites. */
    answer_times?: AnswerTimes;
    deploys_per_day?: DeployDay[];
    /** Missing until the server has been measured once. */
    reading?: ServerReading | null;
    /** Owners and admins change settings; when false, owner/admin-only actions are hidden. */
    can_manage: boolean;
}

/** `address`: somebody opens the IP address. `domain`: a domain leads here, and no site has it. */
export type VisitorQuestion = 'address' | 'domain';

export type VisitorChoice = 'page' | 'site' | 'send' | 'nothing';

/** A site that can answer for its server. */
export interface VisitorSite extends SiteOption {
    favicon_url?: string;
}

/** The short page with the owner's own words. */
export interface OwnPage {
    title: string;
    text: string;
    /** The version of a saved logo, or a new picture in base64. */
    logo: string | null;
}

export interface VisitorAnswer {
    answer: VisitorChoice | 'unknown';
    /** The server has not confirmed it yet. */
    waiting: boolean;
    site: PublicId | null;
    to: string | null;
    /** Null is the standard page. */
    page: OwnPage | null;
}

export interface ServerVisitors {
    refusal?: string;
    /** The agent version that the server still needs for this. */
    agent_needed?: string;
    /** Null while nobody has answered: the web server does what it did before. */
    address: VisitorAnswer | null;
    domain: VisitorAnswer | null;
    sites: VisitorSite[];
}

/** Used and total bytes. */
export type Use = [used: number, total: number];

/** A server of a project's page: it runs sites, keeps their data, or belongs to the project. */
export interface ProjectServer {
    id: PublicId;
    new_sites?: boolean;
    name: string;
    role: ServerRole;
    status: ServerStatus;
    provider: string;
    region: string | null;
    unreachable_since: Timestamp | null;
    reached_at: Timestamp | null;
    open_alerts: string[];
    /** How many of the project's sites run on it, and how many of those are down. */
    sites: number;
    sites_down: number;
    /** From the last measurement; null when there is none to go by. */
    memory: Use | null;
    storage: Use | null;
    /** The databases it keeps for these sites. `bytes` only when every size is known. */
    databases: Array<{ kind: DatabaseKind; version: string | null; count: number; bytes: number | null }>;
    /** Database programs that it says do not run. */
    stopped: DatabaseKind[];
    /** How many of the project's sites keep their data in those, and how many of these are down. */
    stopped_for?: Use;
    /** The biggest databases, when the sites have no rows. */
    largest?: Array<{ name: string; bytes: number }>;
    /** Its own project, when that is another one. */
    project?: string;
}

/** An app server and a database server that its sites use. */
export interface ProjectLink {
    server_id: PublicId;
    database_server_id: PublicId;
    /**
     * `works`: the database server answers, its program is not known to be stopped, and a site that uses it
     * is up. `broken`: it does not answer, or its program does not run. `waiting`: nothing is connected yet.
     * `ready`: the two are connected, and no site uses that yet.
     */
    state: 'works' | 'broken' | 'waiting' | 'ready' | 'unknown';
    network: 'private' | 'public' | null;
    sites: number;
    up: number;
    down: number;
    /** Both servers are ready, and nobody has connected them. */
    can_connect?: boolean;
    /** The ID of the pair, when another test may find a private network by now. */
    test_again?: PublicId;
}

export interface ProjectSite {
    id: PublicId;
    name: string;
    domain: string;
    favicon_url?: string;
    runtime: Runtime;
    status: SiteStatus;
    server_id: PublicId;
    database: {
        server_id: PublicId;
        name: string;
        kind: DatabaseKind;
        /** The last known size, and when that was. */
        bytes: number | null;
        measured_at: Timestamp | null;
    } | null;
}

export interface ProjectShowPageProps {
    /** Two servers at a time, until they are connected and have a site. */
    making: MakingPair[];
    project: Project;
    counts: FleetCountsProp;
    servers: ProjectServer[];
    /** For each app server the database server that most of its sites use comes first. */
    links: ProjectLink[];
    /** The sites with a row of their own, problems first. Null when the page only counts them. */
    sites: ProjectSite[] | null;
    deployments: Array<{
        id: PublicId;
        site: string;
        repository?: string;
        sha: string;
        message: string;
        status: DeploymentStatus;
        build_stopped?: boolean;
        /** The release that its site serves now. */
        serving?: boolean;
        created_at: Timestamp;
    }>;
    status_page: { id: PublicId; name: string; published: boolean; address: string } | null;
    backups: BackupSummary;
    /** Sites that are down or failed to set up, except those whose server, or database server, does not answer. */
    site_problems: Array<{ id: PublicId; name: string; server: string; down: boolean; since: Timestamp | null }>;
    site_problems_total: number;
}

export interface UnreachableServer {
    id: PublicId;
    name: string;
    since: Timestamp;
}

/** `?extension=` and `?php=`: the server sends only the sites that match. */
export interface PhpFilter {
    extension: NamedExtension | null;
    values: 'changed' | 'standard' | null;
}

/** What the PHP sites of the list differ in, whatever it is filtered by. */
export interface PhpChoices {
    extensions: Array<NamedExtension & { sites: number }>;
    changed: number;
    standard: number;
}

export interface SitesIndexPageProps {
    panel_server?: Pick<ServerSummary, 'id' | 'name' | 'status' | 'unreachable_since' | 'marks' | 'open_alerts'> | null;
    sites: SiteRow[];
    php_filter?: PhpFilter | null;
    /** Null without a PHP site. */
    php_choices?: PhpChoices | null;
    unreachable_servers?: UnreachableServer[];
    project?: Project | null;
    /** Suggest projects: the first project holds many sites, and this person may move them. */
    projects_hint?: boolean;
}

export interface ProtectionSite {
    id: PublicId;
    name: string;
    domain: string;
}

/** Up to three of the sites that need the same, and how many there are. */
interface SomeOf<T> {
    total: number;
    sites: T[];
}

export interface SitesProtectionPageProps {
    counts: Record<ProtectionListed, number>;
    needs: {
        alerts: SomeOf<
            Pick<ProtectionAlert, 'check' | 'refused' | 'before' | 'before_days'> & { site: ProtectionSite }
        >;
        /** Watch is over and found something that a person has to look at. */
        to_look_at: SomeOf<ProtectionSite>;
        /** Watch is over and found only scanners. */
        ready: SomeOf<ProtectionSite>;
    };
    /** After a restore of the panel, so many wait until somebody sends their settings. */
    held?: number;
    sites: {
        /** The mode is null when the site has no Protection tab: it is off, and the server's agent is too old. */
        rows: Array<ProtectionSite & { mode: ProtectionListed | null; server: { name: string; provider: string } }>;
        page: number;
        pages: number;
    };
    /** For whoever has one site: that one, instead of a list. */
    only: {
        site: { id: PublicId; name: string; runtime: Runtime; favicon_url?: string | null };
        protection: SiteProtection | null;
    } | null;
}

export interface LocalServerChoice {
    state: 'ready' | 'running' | 'done' | 'failed' | 'unknown';
    web_server: WebServer | null;
    memory_mib: number | null;
    refusal: string | null;
}

export interface SiteCreatePageProps {
    closed_panel_server?: PublicId | null;
    local_server?: LocalServerChoice;
    has_database_servers?: boolean;
    database_servers?: {
        project_id?: string;
        id: string;
        name: string;
        unreachable?: boolean;
        private_ip_address?: string | null;
        databases?: DatabaseHost;
        taken_names?: string[];
    }[];
    /** What Sokmo can add to a server, with its versions. */
    new_programs?: NewProgram[];
    site_names: string[];
    reserved_slugs: string[];
    reserved_names: string[];
    github_connected: boolean;
    /** The PHP versions of Sokmo. */
    php: PhpDefaults;
    servers: ServerOption[];
}

export type SiteTab =
    | 'overview'
    | 'deployments'
    | 'logs'
    | 'environment'
    | 'database'
    | 'redis'
    | 'backups'
    | 'queue'
    | 'php'
    | 'protection'
    | 'settings'
    /** A page of the settings. */
    | 'build';

/** What the app asks for and the site does not give it, read after a deploy. */
export interface AppNews {
    sha: string;
    /** Whether that release is the live one. */
    live: boolean;
    php: { runs: string; asked: string | null; blocked_by: string | null; suggested: string | null } | null;
    /** The PHP extensions that it needs and the site lacks. */
    extensions: MissingExtension[];
    /** Those that it needs and the site has, but PHP does not load. */
    failing: MissingExtension[];
    /** With some drivers the workers have nothing to do. */
    queue: { workers: number; driver: QueueDriver; waits_for_restart: boolean } | null;
}

/** The last new password of the app's own database login, while it still says something. */
export interface PasswordChange {
    id: number;
    state: 'queued' | 'running' | 'undoing' | 'done' | 'kept' | 'unknown';
    unfinished: boolean;
    /** Why the old password stays. */
    error: string | null;
    /** A line or file needs attention before the old password can go back. */
    repair: boolean;
    /** No attempt is running or queued. */
    waiting: boolean;
    /** A retry was requested but has not claimed the site. */
    retry_queued: boolean;
    at: string;
}

/** What an app does not write to the log that Sokmo shows, and mail that nobody gets. */
export interface AppOutput {
    /** Where the log goes instead. `unknown`: the app has no such channel and does not start. */
    log: 'file' | 'days' | 'elsewhere' | 'unknown' | null;
    /** Bytes of the one file, when the server said it lately. */
    size: number | null;
    mail: 'log' | 'unset' | null;
    /** The log settings are saved, and the app does not use them yet. */
    waiting: boolean;
}

/** Requests that PHP ended in the last days, for the worst limit. */
export interface PhpLimit {
    of: 'memory' | 'seconds';
    /** Missing when failures from before the values changed are in the number. */
    count?: number;
    last: string;
}

export interface SiteShowPageProps {
    /** The part that the address names. */
    tab: SiteTab;
    site: SiteDetail;
    /** On the settings tab of a site that visitors without a site see: what can take its place. */
    instead_sites?: VisitorSite[] | null;
    /** Set while the team was told that it is down. */
    outage?: Outage | null;
    /** Also while the site itself still answers its check. */
    database_stopped?: SiteDatabaseStopped | null;
    /** Only on the overview of a site that is down. */
    what_changed?: WhatChanged | null;
    /** Only there too. It comes after the page, because the server is asked for it. */
    where_it_stops?: WhereItStops | null;
    /** The newest build that failed on GitHub, until a good one comes after it. */
    failed_build?: FailedBuild | null;
    app_news?: AppNews | null;
    /** Null while no request ran into a limit since the values changed. */
    php_limit?: PhpLimit | null;
    /** Only on the Logs tab, once the site is set up. */
    app_output?: AppOutput | null;
    deployments: DeploymentRow[];
    daemons: Daemon[];
    /** Whether the server's agent can follow a log, so the Logs tab gets it as one stream. */
    live_logs?: boolean;
    /** The last 60 health checks, oldest first. */
    pulse: HealthCheck[];
    answers_day: SiteAnswerTimes;
    /** Sent only when asked for. */
    answers_week?: SiteAnswerTimes;
    answers_month?: SiteAnswerTimes;
    releases_kept: number;
    /** The last pushes to its repository, newest first. Only on the Deployments tab. */
    pushes?: SitePush[] | null;
    rollback_target: {
        release_id: number;
        live_id: number;
        sha: string;
        message: string;
        built_with?: string | null;
    } | null;
    /** Owners and admins change settings; when false, owner/admin-only actions are hidden. */
    can_manage: boolean;
    /** Deploy, roll back and restart are allowed; when false they are hidden. */
    can_deploy: boolean;
    /** Daily uptime for the last 90 days, oldest first (always 90 entries), for the calendar heatmap. */
    uptime_days: Array<{ date: string; percent: number | null }>;
    /** A status page that shows this site. */
    status_page?: string | null;
    /** A published page with this site, for whoever may write its incidents. */
    incident_page?: string | null;
    /** The latest deploy's steps, for the step timeline on the site page; empty before the first deploy. */
    latest_steps: DeploymentStep[];
    setup_stage?: string | null;
    /** What the installation of PHP says during the setup; empty for other sites. */
    setup_php?: OutputLine[];
    /** The PHP version of a Laravel PHP site; null for others. */
    php?: SitePhp | null;
    /** The PHP tab, loaded when it opens. */
    php_values?: PhpValues | null;
    php_extensions?: PhpExtensions | null;
    /** Developer SSH access to the site’s Unix user. */
    ssh_access?: SshAccess;
    database?: SiteDatabase | Locked | null;
    /** Used and total bytes of the disk the database is on; null when the server has not told lately. */
    database_disk?: [number, number] | null;
    database_choice?: 'local' | 'server' | 'file' | 'none';
    /** Goes with the site’s database; for the Settings tab and a removal that failed. */
    database_copy?: DatabaseCopy | null;
    /** Only when the dialog that deletes the site asks. Null when the server cannot be asked. */
    database_copies?: OtherCopies | null;
    /** The database program that its setup waits for, or failed on. */
    setup_database?: (ProgramInstallation & { server_id: PublicId; server_name: string }) | null;
    /** Null when Sokmo looks after no database of this site. */
    database_logins?: DatabaseLogins | null;
    database_login_change?: PasswordChange | null;
    /** The Redis tab, loaded when it opens. */
    redis?: SiteRedis | null;
    /** The last change of its Redis, on every tab. */
    redis_change?: RedisChange | null;
    /** What the server says, asked for by the open tab. */
    redis_now?: RedisNow | null;
    database_host?: {
        id: string;
        name: string;
        database: string;
        network: 'private' | 'public' | null;
        restart_required: boolean;
        /** A failed setup asked for the login there, and nobody knows whether it is open. */
        may_be_open?: boolean;
        /** A removal closed the login and stopped after that. The next setup makes it again. */
        needs_setup?: boolean;
        unreachable?: boolean;
    } | null;
    queue?: SiteQueue;
    queue_status?: QueueStatus | Locked | null;
    worker_states?: string[] | null;
    /** Null when the app has no Laravel Horizon. Only the parts Queue and Settings ask for it. */
    horizon?: HorizonChoice | null;
    /** What the server says about it, asked for by the open tab. */
    horizon_now?: HorizonNow | null;
    /** The domains, for the Settings tab. */
    domains?: SiteDomains;
    /** How visitors reach the site, and what stands in front of its domains. */
    arrival?: SiteArrival;
    /** The Protection tab, loaded when it opens. Null when it is off and the server's agent is too old. */
    protection?: SiteProtection | null;
    /** The page Build of the settings, loaded when it opens. Null for a site without PHP. */
    build?: SiteBuild | null;
    /** The .env keys, for the Environment tab. */
    env_keys?: EnvKey[];
    /** What is done already before the first deploy. Null after it. */
    first_deploy?: BeforeFirstDeploy | null;
    env_plain?: PlainSettings;
    /** The keys for the browser that changed after the live release was built. A removed one has its type from before. */
    env_next_build?: EnvKey[];
    /** The keys for the browser that a build on the server does not take, with the reason. */
    env_left_out?: Record<string, LeftOut>;
    /** The team's buckets, for the Environment tab; empty for people who can't change settings. */
    storage_connections?: SiteStorage[];
    /** The Backups tab, loaded when it opens; null for a site without a database. */
    backups?: SiteBackups | null;
}

export interface Leftover {
    name: string;
    /** Null when the database of the site has moved to another server since then. */
    server: string | null;
    reason: 'old_agent' | 'working' | 'unproven' | 'silent' | 'unknown' | null;
}

export interface SiteBackups {
    /** Says so when the app uses another database than the one in the backups. */
    other_database?: string | null;
    /** Null when the site never had a schedule. */
    plan: BackupPlan | null;
    /** No backup can run before this server is on the Sokmo agent. */
    needs_agent: OldServer | null;
    /** The newest ones. */
    rows: Backup[];
    /** How many there are in all. */
    total: number;
    /** The last 14, oldest first. */
    nights: BackupNight[];
    tests: RestoreTests;
    /** Null when the server never sent a reading. */
    disk: BackupDisk | null;
    /** The second database of the site, or why there is none. */
    restore: Restore | null;
    /** The database now in use missed migrations of the live release. */
    deploy_again?: boolean;
    /** Temporary databases that a restore or a test left and that are not gone yet. */
    leftovers?: Leftover[];
    /** The newest complete backup, also when it is too old for `rows`. */
    last_good: Backup | null;
    backup_key: BackupKey | null;
    can_download_key: boolean;
    /** The repository of the code, such as "acme/shop". No backup has to hold that. */
    code: string;
    /**
     * Where the `APP_KEY` is; null before the first deploy made one. `kept`: Sokmo took the key of the server in place
     * of the one saved here, and nobody decided yet. `changing`: the server may still have the old one.
     */
    app_key: 'saved' | 'kept' | 'changing' | 'waiting' | 'unclear' | 'server' | null;
    /** The one the site used last comes first. */
    storage: StorageOption[];
    can_start: boolean;
    can_manage: boolean;
}

export interface BackupsIndexPageProps {
    view: 'sites' | 'history';
    /** Every site with a database; empty in the history. */
    sites: BackupSite[];
    nights: TeamNights;
    /** Null in the history. */
    summary: BackupSummary | null;
    new_sites: NewSitesPlan | null;
    without_database: number;
    /** The best guess for a new schedule comes first. */
    storage: StorageOption[];
    /** Newest first; empty in the list of sites. */
    backups: Backup[];
    newer_page: string | null;
    older_page: string | null;
    backup_key: BackupKey | null;
    /** Only the owner gets the key. */
    can_download_key: boolean;
    /** Turn schedules on and off. */
    can_plan: boolean;
    can_stop: boolean;
    /** Download and delete, and keep backups for a shorter time. */
    can_manage: boolean;
    /** Null for everybody but the owner of the panel, on the page of the panel's first team. */
    panel_copy?: PanelCopyState | null;
}

export interface SiteDatabase {
    name: string;
    role: string;
    /** Whether its server makes the next one in UTF-8. Only beside `encoding`. */
    new_in_utf8?: boolean;
    facts: {
        version: number;
        /** Such as `9.7`, when the first number does not say enough. */
        release?: string;
        /** Such as `SQL_ASCII`, only when it is not UTF-8. */
        encoding?: string;
        bytes: number;
        connections: number;
        tables: number;
        largest: Array<{ name: string; bytes: number }>;
    };
}

/** The app's own login, as somebody's computer uses it. Only in the answer to a confirmed request. */
export interface AppLogin {
    host: string;
    port: number;
    database: string;
    user: string;
    password: string;
    /** All of it in one address. */
    url: string;
    /** The address is the near end of the SSH tunnel. */
    tunnel: boolean;
}

/** A login of a person or a tool. Its password is nowhere but in the answer that made it. */
export interface DatabaseLogin {
    id: string;
    label: string;
    username: string;
    access: 'read' | 'write';
    ready: boolean;
    /** A later setup checked this login. Older rows without a confirmation are unfinished. */
    problem?: 'gone' | 'unconfirmed';
}

export interface DatabaseLogins {
    /** The site's own login must be set up again first. */
    needs_setup?: boolean;
    /** How many a site can have. */
    most: number;
    /** Null until the Database tab asked for them. */
    logins: DatabaseLogin[] | null;
}

/** Something else holds a table, for example a migration. */
export type Locked = 'locked';

/** What Laravel's own queue connections do with a job. `other` is a connection of the app's own. */
export type QueueDriver =
    | 'database'
    | 'sqs'
    | 'redis'
    | 'beanstalkd'
    | 'failover'
    | 'other'
    | 'sync'
    | 'deferred'
    | 'background'
    | 'discard';

export interface SiteQueue {
    /** The database queue used without an explicit list, when known. */
    default_queue?: string | null;
    /** The value of QUEUE_CONNECTION. Null when only the app can read it. */
    connection: string | null;
    driver: QueueDriver;
    /** The value was saved, and the running app still has the one from before. */
    waits_for_restart: boolean;
    /** The jobs wait in the Redis that Sokmo made for the site, and its page counts them. */
    in_site_redis?: boolean;
}

export interface QueueStatus {
    /** The agent reads the jobs table used by this app. */
    counts_jobs?: boolean;
    state: 'ready' | 'missing' | 'unsupported';
    /** Whether the app records its failed jobs in the table that Sokmo reads. Only then it changes them. */
    failed_store: 'here' | 'unknown' | 'elsewhere';
    /** Empty with `missing`: an agent before 0.17.0 does not say which. */
    missing_tables?: string[];
    /** Where a retry sends all of them, not only those in `failed`. Null when nobody can say it. */
    origins?: Array<{ connection: string | null; queue: string }> | null;
    queues: Array<{ queue: string; pending: number; reserved: number; failed: number; oldest_seconds: number | null }>;
    failed: Array<{
        job_id: string;
        name: string;
        /** Where a retry sends it. Missing from an older agent. */
        connection?: string | null;
        queue: string;
        failed_at: string;
        error: string;
    }>;
}

/** A developer SSH key as a site lists it. */
export interface SshKeyOption {
    direct: boolean;
    via: string[];
    id: string;
    name: string;
    fingerprint: string;
    /** The team member who added it. */
    owner: string;
}

/** Who may log in to a site's Unix user over SSH. */
export interface SshAccess {
    can_connect?: boolean;
    database_tunnel?: string | null;
    /** No key helps: the app does not use the address of the database that Sokmo made. */
    database_elsewhere?: boolean;
    /** You have a key, and the server does not have the latest list yet. */
    database_waits?: boolean;
    shared_sites: string[];
    user: string;
    host: string;
    port: number;
    /** The server runs through the Sokmo agent; developer keys need it. */
    agent: boolean;
    keys: SshKeyOption[];
    /** Team members' keys not granted yet; empty for people who cannot grant. */
    available: SshKeyOption[];
    /** The server does not have the latest grants yet; Sokmo retries every five minutes. */
    pending?: boolean;
    /** Why the last attempt failed. */
    error?: string | null;
}

/** One of your SSH keys on Settings → SSH keys. */
export interface SshKeyRow {
    id: string;
    name: string;
    fingerprint: string;
    /** Sites this key may log in to. */
    sites: number;
    created_at: string;
}

export interface SettingsSshKeysPageProps {
    keys: SshKeyRow[];
    errors?: Partial<Record<'name' | 'public_key', string>>;
}

/** Settings such as APP_ENV, for people who may change them. */
export interface PlainSettings {
    values: Record<string, string>;
    /** Marked Secret, though they could be shown. */
    hidden: string[];
}

export interface SiteEnvironmentPageProps {
    remoteDatabase?: boolean;
    /** Sokmo backs up the database that it made for the site. */
    backedUp?: boolean;
    site: SiteDetail;
    keys: EnvKey[];
    plain?: PlainSettings;
    storage?: SiteStorage[];
    /** The keys for the browser that changed after the live release was built. */
    nextBuild?: EnvKey[];
    /** The ones that a build on the server does not take, with the reason. */
    leftOut?: Record<string, LeftOut>;
    /** Owners and admins change settings; when false, owner/admin-only actions are hidden. */
    can_manage: boolean;
}

export type DeploymentResult = 'running' | 'failed' | 'rolled_back' | 'succeeded';

export interface SiteOption {
    runtime?: Runtime;
    id: PublicId;
    name: string;
    domain: string;
}

export interface DeploymentsIndexPageProps {
    deploy_version?: string;
    project?: Project | null;
    /** Running deploys, then waiting ones; only on the first page. */
    active: ListedDeployment[];
    /** Builds that failed on GitHub and no good one replaced, one a site; only on the first page. */
    failed_builds?: FailedBuild[];
    /** Finished deploys, newest first. */
    deployments: ListedDeployment[];
    newer_page: string | null;
    older_page: string | null;
    /** The filters this list was made with. */
    filters: { site: PublicId | null; result: DeploymentResult | null };
    /** The sites to filter by; empty with `many_sites`, when the field finds them in the search index. */
    sites: SiteOption[];
    many_sites: boolean;
    /** The site of the filter. */
    site: SiteOption | null;
}

export interface DeploymentShowPageProps {
    deployment: DeploymentDetail;
    site: SiteDetail;
    steps: DeploymentStep[];
    log: LogLine[];
    cause?: DeploymentCause;
    /** No deploy of this site came after it. */
    newest?: boolean;
    /** For the newest deploy when it failed, and for the one that is live: the healthy release a rollback would restore. */
    rollback_sha?: string | null;
    /** For the newest deploy, when it failed: the names in the site’s environment. */
    env_keys?: string[];
    /** Only for a deploy that went live. */
    changes?: DeployChanges | null;
    /** Null when GitHub Actions built it. */
    build?: DeploymentBuild | null;
    /** What went wrong after the release went live. */
    warnings?: string[];
    /** Deploy, roll back and restart are allowed; when false they are hidden. */
    can_deploy: boolean;
}

export interface ConnectedApp {
    id: string;
    name: string;
    scope: SavedScope;
    workspace: string;
    signed_in_by: string;
    /** The person looking is the one who allowed it. Only they see `waiting` and `expired`. */
    mine: boolean;
    /** Allowed and not back for its key yet, too late for it, or connected. */
    state: 'waiting' | 'expired' | 'connected';
    last_used_at: Timestamp | null;
    /** What to ask first; empty after the app's first tool call. */
    examples: string[];
}

export interface SiteChoice {
    id: PublicId;
    domain: string;
}

export interface AgentsIndexPageProps {
    grants: ConnectedApp[];
    tokens: AccessToken[];
    /** The team’s sites, to limit a new token to some of them. */
    sites: SiteChoice[];
    mcp_url: string;
    tools: McpTool[];
    /** Owners and admins change settings; when false, owner/admin-only actions are hidden. */
    can_manage: boolean;
}

export interface AuditIndexPageProps {
    entries: AuditEntry[];
    next_page: string | null;
    activity: Array<{ date: string; total: number; bad: number }>;
}

export interface TwoFactorChallengePageProps {
    has_totp: boolean;
    has_passkey: boolean;
    has_recovery: boolean;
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

/** What GitHub says about the team's app now. */
export type GitHubConnection =
    | { state: 'deleted' | 'not_installed' | 'unknown' }
    | {
          state: 'installed';
          /** The person or organization that has the repositories. */
          account: string;
          repositories: Array<{ full_name: string; sites: number }>;
          /** Where GitHub lets a person choose the repositories. */
          settings_url: string;
          /** What the account allowed the app, such as `contents` to `read`. */
          permissions: Record<string, string>;
      };

export type PushDestination =
    | { state: 'here' }
    | { state: 'unknown' }
    | { state: 'elsewhere'; address: string; app_id: number };

export interface GitHubShowPageProps {
    pushes?: PushDestination;
    app?: GitHubAppSummary | null;
    /** The app manifest as a JSON string, posted to GitHub as the `manifest` field. */
    manifest: string;
    /** GitHub's "new app from manifest" URL, with the one-time state. */
    register_url: string;
    webhook_url: string;
    /** Owners and admins change settings; when false, owner/admin-only actions are hidden. */
    can_manage: boolean;
    /** The organization that a link to this page named. */
    organization?: string | null;
    /** Comes after the page, and only with an app. */
    github?: GitHubConnection;
    errors?: Partial<Record<'organization' | 'state' | 'code' | 'installation_id', string>>;
}

export interface TwoFactorState {
    totp?: boolean;
    must_keep_factor?: boolean;
    enabled: boolean;
    /** Set up but not confirmed: the QR code and secret are shown until it is. */
    pending: boolean;
    confirmed_at?: Timestamp | null;
    /** A setup waits, and its QR code comes back after a new confirmation. */
    paused?: boolean;
    /** The QR code and the key are of no use after this. */
    setup_seconds_left?: number;
    otpauth_url?: string | null;
    /** A server-made SVG of the QR code. */
    qr_svg?: string | null;
    secret?: string | null;
    recovery_codes_left: number;
    recovery_version?: string;
    /** The panel requires it of this owner or admin and it is not on yet. */
    required?: boolean;
    /** A new password from the panel's server removed them in this browser, and there is no new one yet. */
    removed?: boolean;
    /** The page to go on to: while a second factor is required, and once after it was turned on. */
    next?: string;
}

export interface SavedPasskey {
    id: number;
    name: string;
    created_at: Timestamp;
    last_used_at: Timestamp | null;
}

export interface RememberedDevice {
    id: string;
    name: string;
    ip_address: string | null;
    last_used_at: Timestamp;
    expires_at: Timestamp;
    is_current: boolean;
}

export interface SettingsSecurityPageProps {
    passkeys: SavedPasskey[];
    devices: RememberedDevice[];
    two_factor: TwoFactorState;
    /** "Chrome on macOS": the name of a passkey that is made without asking for one. */
    this_device?: string;
    errors?: Partial<Record<'code' | 'password', string>>;
}

export interface ErrorPageProps {
    /** What Laravel for Rust's error_page sends: `{ status, message }`. */
    error: { status: number; message: string };
    /** The failed request's id, for a 5xx, so a report can point at the log line. */
    request_id?: string | null;
}

export interface StorageIndexPageProps {
    connections: StorageConnection[];
    /** Owners and admins add, change, test and remove connections; everyone else reads. */
    can_manage: boolean;
}

export interface ConnectionsIndexPageProps {
    pushes?: PushDestination['state'];
    /** Only for owners and admins, like the GitHub page. */
    github?: { registered: boolean; installed: boolean };
    storage: { buckets: number; untested: number; failed: Array<{ name: string; error: string }> };
    /** `waiting` and `expired` name an app this person allowed that has no key yet, or never collected it. */
    ai: { apps: number; tokens: number; waiting: string | null; expired: string | null };
    /** Only for owners and admins, who may create droplets. */
    digitalocean?: { connected: boolean; problem: string | null };
    can_manage: boolean;
}

export interface StatusPagesIndexPageProps {
    pages: StatusPageRow[];
    can_manage: boolean;
    has_sites: boolean;
}

export interface StatusPagesCreatePageProps {
    slug: string;
    /** Every site of the team, project by project. */
    sites: StatusSiteOption[];
    /** The sites that are ticked already: of a project or a server, or one site. */
    chosen: string[];
}

export interface StatusPagesEditPageProps {
    page: StatusPageFields & { id: string; published: boolean; images: StatusPageImage[] };
    domain_status: StatusPageDomain | null;
    record?: DnsTarget;
    /** The address before the slug, such as "https://panel.example.com/status/". */
    address: string;
    sites: StatusSiteOption[];
    /** Sites that joined a project of the page after it was last saved. */
    new_sites: StatusSiteOption[];
}

export interface StatusPagesShowPageProps {
    page: StatusPageDetail;
    incidents: SiteIncident[];
    /** Sites that joined a project of the page after it was last saved; empty for people who can't add them. */
    new_sites: StatusSiteOption[];
    can_manage: boolean;
    can_deploy: boolean;
    /** Loads after the page. `null` for a page without its own domain. */
    record?: DnsTarget | null;
}

export interface NotificationsIndexPageProps {
    channels: NotificationChannel[];
    event_types: EventTypeOption[];
    /** The latest 25 deliveries, newest first. */
    deliveries: NotificationDelivery[];
    channel_types: ChannelTypeOption[];
    /** Owners and admins add, change and test channels; everyone else reads. */
    can_manage: boolean;
    /** What is down now, oldest first. */
    outages?: Outage[];
    /** Null for everyone but the panel's owner. */
    heartbeat?: Heartbeat | null;
    /** Email leaves this panel. Without it, an email channel gets nothing. */
    mail_ready?: boolean;
}

export type PanelUpdateStatus = 'waiting' | 'running' | 'succeeded' | 'failed' | 'cancelled' | 'unknown';

/** An update of the panel itself. While it runs, the updater on the server reports the step and log. */
export interface PanelUpdateProgress {
    from_version: string;
    to_version: string;
    status: PanelUpdateStatus;
    step: string | null;
    error: string | null;
    log: string | null;
    /** Deploys and setups that an update in line still waits for. */
    waiting_for: number;
    running_version: string;
    finished_at: Timestamp | null;
}

export interface PanelUpdates {
    release: {
        version: string;
        notes: string | null;
        published_at: Timestamp | null;
        url: string;
        /** False until its signature was checked. */
        signed: boolean;
    } | null;
    security: PanelSecurity | null;
    checked_at: Timestamp | null;
    check_error: string | null;
    check_daily: boolean;
    /** False on a server installed before updates from the panel existed. */
    updater_installed: boolean;
    last: PanelUpdateProgress | null;
}

export interface AboutPageProps {
    /** Null for everyone but the panel's owner. */
    updates?: PanelUpdates | null;
    /** `/licences.txt` is there. Only a release has it. */
    licences?: boolean;
}
