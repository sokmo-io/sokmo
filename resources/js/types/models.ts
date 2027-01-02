/*
 * The records the backend sends.
 * Optional fields (`?`) are ones the contract marks optional, or extra
 * detail the page can show when it is there.
 */

import type { SokmoBefore } from './sokmoBefore';
import type { PackageManager } from '@/lib/findings';

import type { RedisPlaces } from './redis';

export type Id = number;

/** A row's ID in URLs: a version 7 UUID, so URLs do not reveal or walk row IDs. */
export type PublicId = string;

/** An ISO 8601 timestamp, as the backend serializes it. */
export type Timestamp = string;

export type ServerRole = 'unknown' | 'app_database' | 'app' | 'database';
export type WebServer = 'caddy' | 'nginx';
export type ServerStatus = 'unknown' | 'waiting' | 'provisioning' | 'ready' | 'failed';
export type ServerProvider = string;
/** `unchecked`: up at its last check, but that is more than five minutes ago. `unknown`: only a newer panel knows it. */
export type SiteStatus = 'up' | 'down' | 'deploying' | 'waiting' | 'unchecked' | 'unknown';
export type Runtime = 'rust' | 'go' | 'php' | 'unknown';
/** Here and in the next two, `unknown` is a name that only a newer panel knows. */
export type DeploymentStatus = 'queued' | 'running' | 'succeeded' | 'failed' | 'rolled_back' | 'unknown';
export type DeploymentTrigger = 'push' | 'manual' | 'mcp' | 'unknown';
export type StepStatus = 'pending' | 'running' | 'ok' | 'failed' | 'skipped' | 'unknown';
export type ActorType = 'user' | 'agent' | 'github' | 'sokmo';
export type TokenScope = 'read' | 'deploy' | 'admin';
/** A scope as a row has it. `unknown` is one that only a newer version of Sokmo knows: it allows nothing. */
export type SavedScope = TokenScope | 'unknown';
export type LogKind = 'info' | 'warn' | 'err' | 'ok';
export type DaemonKind = 'web' | 'worker' | 'scheduler' | 'unknown';
/** The daemons POST /sites/{site}/restart accepts; without one, both restart. */
export type RestartableDaemon = Extract<DaemonKind, 'web' | 'worker'>;
/** Whether the site's units, web server file, timer and database are on the server yet. `unknown` as for a deploy. */
export type SetupStatus = 'pending' | 'running' | 'ok' | 'failed' | 'unknown';

/** A site's last 24 health checks in a list. It says only what differs from a 200 every minute. */
export interface PulseStrip {
    /** The minute of the newest check, counted from 1970. */
    at: number;
    /** Response times, oldest first; null when there was no answer. */
    ms: Array<number | null>;
    /** The status codes other than 200, by their place in `ms`. */
    codes?: Record<number, number>;
    /** Minutes between one check and the next, when not each is 1. */
    gaps?: number[];
}

/** What links a diary or audit row to the thing it touched; null when unknown. */
export interface TargetRef {
    /** 'site', 'server', 'deployment' or 'token'; other values are shown without a link. */
    target_type?: string | null;
    target_id?: PublicId | null;
    target_url?: string | null;
}

/** A site as one unit in a server rack. */
export interface SiteUnit {
    id: PublicId;
    server_id?: PublicId;
    name: string;
    domain: string;
    favicon_url?: string;
    runtime: Runtime;
    status: SiteStatus;
    release_sha?: string | null;
    response_ms?: number | null;
    note?: string | null;
    /** When the deploy in `note` shipped. */
    deployed_at?: string | null;
    /** When it was last checked. */
    checked_at?: Timestamp;
    /** The last deploy failed or went back. */
    deploy_failed?: boolean;
}

/** The fuller of a server's `/` and `/home`. */
export interface DiskOutlook {
    used_percent: number;
    /** 90 % full, or full within 30 days. */
    almost_full: boolean;
    /** Over the readings that are kept, which are at least a day apart. */
    grew_bytes?: number;
    over_days?: number;
    /** Only while it fills steadily and soon. */
    full_at?: Timestamp;
}

/** What a list needs to say the same about a server as its page. See `serverTrouble`. */
export interface ServerMarks {
    /** Sites, each counted once, by its worst. */
    down: number;
    slow: number;
    /** The last deploy failed or went back. */
    failed: number;
    disk_almost_full: boolean;
    /** Database programs that take no connections while sites need them. Missing when there are none. */
    stopped?: DatabaseKind[];
    /** Those that sites on other servers cannot reach. Missing when there are none. */
    unreachable?: DatabaseKind[];
    /** The last reading, however old. Missing until the first one. */
    measured_at?: Timestamp;
}

/** Of the last reading, what every tab of a server says. */
export interface ServerReading {
    at: Timestamp;
    cpu_percent?: number | null;
    mem_used_percent?: number | null;
    disk_used_percent?: number | null;
    reboot_required?: boolean | null;
    services_need_restart?: number | null;
    uptime_seconds?: number | null;
}

export interface ServerSummary {
    runs_panel?: boolean;
    project_id?: PublicId;
    role: ServerRole;
    database_count?: number;
    /** On a database server, the sites that keep their database there. */
    hosted?: { site_id: PublicId; network: string | null }[];
    id: PublicId;
    name: string;
    ip_address: string;
    size_label: string | null;
    /** The provider's code of its place, such as `fsn1-dc14`. */
    region?: string | null;
    status: ServerStatus;
    unreachable_since?: Timestamp;
    metrics_error?: string;
    open_alerts?: string[];
    /** On the servers page. */
    marks?: ServerMarks;
    command_expires_at?: Timestamp;
    /** While the server's droplet is made at DigitalOcean. */
    droplet_state?: DropletState | null;
    /** Provision steps finished so far, 0 to 8. */
    provision_step: number;
    cpu_percent?: number | null;
    /** The latest measurements; all of these are missing when they are stale. */
    disk_used_percent?: number | null;
    mem_used_percent?: number | null;
    /** Used and total bytes, of the fuller disk and of the memory. */
    disk_bytes?: [number, number] | null;
    mem_bytes?: [number, number] | null;
    cpus?: number | null;
    reboot_required?: boolean | null;
    metrics_at?: Timestamp | null;
    /** The sokmo-agent version on a server run through the agent. Missing on root servers. */
    agent_version?: string | null;
    agent_phase?: 'key_stored' | 'bootstrapped' | 'verified' | 'unknown' | null;
    /** The agent is out of date or its settings are not applied; the server page says why. */
    agent_needs_attention?: boolean;
    /** Missing when nothing waits, or when the server does not answer. */
    updates?: UpdatesNote | null;
    /** Where the server runs; `custom` is the owner's own machine. */
    provider: ServerProvider;
}

export type UpdatesNote = 'waiting' | 'by_hand' | 'old_files' | 'unknown';

export interface UpdateSource {
    kind: 'ubuntu' | 'php' | 'postgresql' | 'mysql' | 'mariadb' | 'nginx' | 'caddy' | 'sokmo' | 'other';
    /** Its host. */
    name: string;
    /** The last time it was read without an error. */
    read_at: Timestamp | null;
    problem: 'busy' | 'signature' | 'expired' | 'unreachable' | 'missing' | 'renamed' | 'unreadable' | null;
    /** That time is recent enough. */
    current: boolean;
    /** When its key ends, if that is near or over. */
    key_ends_at?: Timestamp;
    /** An update of the agent brings the next key. */
    agent_renews_key: boolean;
}

export interface WaitingUpdate {
    kind:
        | 'php'
        | 'postgresql'
        | 'mysql'
        | 'mariadb'
        | 'nginx'
        | 'caddy'
        | 'ubuntu_security'
        | 'kernel'
        | 'sokmo'
        | 'other'
        | 'unknown';
    program?: string | null;
    release?: string | null;
    packages: number;
    /** Package the server was told to leave on hold. */
    held?: string;
    /** A hold stops this group, without naming a package to release. */
    blocked_by_hold?: boolean;
    /** Database packages left out of nightly updates. */
    kept_database?: string[];
    /** A server without it is behind. */
    fix: boolean;
    /** Null when nobody knows. */
    installer: 'server' | 'person' | null;
}

/** Something that started before an update and still uses the files from then. */
export interface OldFiles {
    kind: 'php_site' | 'site' | 'postgresql' | 'mysql' | 'service' | 'server' | 'unknown';
    /** The site's name, or the systemd unit. */
    name: string;
    site_id?: PublicId;
    /** The site runs the older PHP. */
    php: boolean;
}

export interface ServerUpdates {
    state: 'unknown' | 'behind' | 'up_to_date';
    reason?: 'silent' | 'agent' | 'no_answer' | 'source' | 'plan' | 'newer';
    /** The oldest of the last good looks at its sources. */
    looked_at?: Timestamp;
    /** Only the ones with a problem, or with a key that ends soon. */
    sources: UpdateSource[];
    waiting: WaitingUpdate[];
    /** The agent can be on hold even when it has no update. */
    agent_held?: boolean;
    /** Null when no restart is planned, missing when the server could not say. */
    reboot_at?: Timestamp | null;
    old_files: OldFiles[];
    skipped: number;
    /** The first agent that can say what waits. */
    agent_needed: string;
    /** A restart also reloads PHP sites that started during an installation. */
    reloads_started: boolean;
}

export interface InstalledProgram {
    name: string;
    from: string;
    to: string;
    packages: number;
}

/** What a server installed at one time, or its restart. */
export interface ServerInstall {
    id: number;
    at: Timestamp;
    restarted: boolean;
    /** The daily updates of the server did it. */
    automatic: boolean;
    /** With what sites need most first. */
    programs: InstalledProgram[];
    more_programs: number;
    /** How many sites answered before it. */
    sites: number;
    /** The ones that did not answer after it. Without an ID, the site is gone. */
    stopped: Array<{ name: string; id?: PublicId }>;
    more_stopped: number;
    unchecked?: number;
    /** Services that did not come back. */
    services: string[];
}

export interface ServerInstalls {
    /** The first agent that notes them, when this server has an older one. */
    agent_needed?: string;
    list: ServerInstall[];
    /** Older ones that are not in the list. 101 stands for any number above 100. */
    more: number;
}

export interface FoundRootKey {
    comment: string;
    kind: string;
    fingerprint: string;
}

export type DropletState = 'queued' | 'checking' | 'asking' | 'created' | 'active' | 'failed';

export interface DropletDetail {
    state: DropletState;
    problem: string | null;
    /** What went wrong and what to do. */
    message: string | null;
    /** DigitalOcean's own words. */
    detail: string | null;
    region: string;
    size: string;
    price_monthly: string;
    ip_address: string | null;
    tag: string;
    /** Its page at DigitalOcean, or the list of droplets. */
    url: string;
    created: boolean;
    /** The number of the droplet at `url` that only looks like this server, so a person says what it is. */
    similar: number | null;
    /** It exists at DigitalOcean, or might. */
    may_still_run: boolean;
    /** It should have connected by now. */
    stalled: boolean;
    /** The scopes a new token needs, when only a new token helps. */
    scopes?: string[];
}

/** A program that ran on a server before Sokmo. */
export interface FoundProgram {
    /** As Linux names it: nginx, mysql, node. */
    name: string;
    kind: 'web' | 'database' | 'other';
    running: boolean;
    /** Those that others can reach. */
    ports: number[];
    /** What a setup does to it. */
    effect: 'stays' | 'closed' | 'replaced' | 'in_the_way';
    /** The ports of it that Sokmo needs, when it is in the way for them. */
    blocks?: number[];
    /** It started after the last answer. */
    new?: boolean;
}

/** Why Sokmo cannot connect to a server. The panel decides it, for the alert too. */
export type ConnectionProblem = 'host_key' | 'key_refused' | 'refused' | 'silent' | 'unknown';

export interface ServerDetail extends Omit<ServerSummary, 'sites'> {
    new_sites?: boolean;
    installations?: string[];
    /** Only while it does not answer. Null when its host key was verified and nobody tried since. */
    connection_problem?: ConnectionProblem | null;
    /** Only while it does not answer. `late`: a check is due for minutes. It may still run, or the schedule starts the next one. */
    check?: 'planned' | 'running' | 'late';
    /** Only while the server is not ready. */
    found?: {
        programs: FoundProgram[];
        /** Setup waits until somebody says what happens to them. */
        asks: boolean;
        before?: SokmoBefore;
    };
    /** The droplet Sokmo made for this server. */
    droplet?: DropletDetail;
    /** Only present for owners who can install a key before setup. */
    /** `id` is missing for a key that the person picked here and did not save in Settings. */
    root_key_choices?: { id?: PublicId; name: string; fingerprint: string; on_root: boolean; signed_in: boolean }[];
    /** The public address of the other family, IPv6 beside IPv4 or IPv4 beside IPv6. */
    second_ip_address?: string | null;
    /** Whether the panel gets an answer there; null when it cannot tell. */
    second_ip_answers?: boolean | null;
    connection?: {
        found_keys?: FoundRootKey[];
        expires_at: string;
        reported: boolean;
        checks?: [string, StepStatus][];
        active: boolean;
        host_changed?: boolean;
        /** `own`: only when the server has no public address, the ones it has. Empty for who may not answer. */
        confirmation?: { source?: string; address?: string; port?: number; own?: string[]; nonce?: string };
        failures: string[];
    } | null;
    ssh_port?: number;
    created_at?: Timestamp;
    /** Sokmo's public key for this server: the line to add to root's authorized_keys. */
    public_key?: string | null;
    /** Whether provisioning has run at least once. */
    provision_started?: boolean;
    console_access: boolean;
    /** Setup starts by itself once an owner signed in with a key. */
    waits_for_sign_in?: boolean;
    /** An owner's key works, perhaps the one of another owner. */
    access_proven?: boolean;
    /** Why the last provisioning run stopped. */
    provision_error?: string | null;
    /** Its setup is in the queue, and no worker has taken it yet. */
    setup_waits?: boolean;
    ssh_user: 'root' | 'sokmo';
    switching_agent: boolean;
    agent_error: string | null;
    /** The sokmo-agent version the server last reported; null until the first check. */
    agent_version?: string | null;
    /** The Ubuntu release, such as 26.04. */
    os_version?: string;
    /** Why the last automatic agent update failed. */
    agent_update_error?: string | null;
    agent_repair?: { title: string; reason: string; command: string };
    /** It answers, and it does not let Sokmo in. */
    key_refused?: boolean;
    /** The command that puts Sokmo's key back. Only on the Access tab, and only for who may manage the server. */
    key_repair?: string;
    /** Its agent speaks a newer protocol than this panel, and `agent_update_error` says so. */
    agent_too_new?: boolean;
    /** The oldest sokmo-agent this panel works with. */
    agent_required?: string;
    tuning_error: string | null;
    reboot_window: boolean;
    postgres_restart_pending: boolean;
    /** The pinned SSH host key's `SHA256:…` fingerprint, once Sokmo has connected. */
    host_key_fingerprint?: string | null;
    host_key_trusted_at?: Timestamp | null;
    /** The database programs it has or is getting, PostgreSQL first. */
    programs?: ServerProgram[];
    /** What serves its sites; null on a server without sites. */
    web_server?: WebServer | 'unknown' | null;
}

export type DatabaseKind = 'postgresql' | 'mysql' | 'mariadb';

/** A database program of a server. */
export interface ServerProgram {
    kind: DatabaseKind;
    /** The one somebody chose, such as "18" or "9.7". */
    version: string;
    state: 'installing' | 'ready' | 'failed' | 'unknown';
    /** New settings wait for its restart. */
    restart_pending?: boolean;
    /** Sites on other servers use these addresses, and it does not listen there until its restart. */
    unreachable_on?: string[];
}

/** What stands in the memory of a server, in MB. The rest is free. */
export interface ServerMemory {
    total: number;
    /** Ubuntu, sites and the panel together. */
    kept: number;
    /** The part of kept used by the panel, when measured. */
    panel?: number | null;
    sites: boolean;
    programs: ProgramMemory[];
    /** What each program that can be added would take. One server gets one of them. */
    offered: ProgramMemory[];
    /** What stays free for the Redis of a new site. */
    redis?: number;
}

export interface ProgramMemory {
    kind: DatabaseKind;
    /** Null when the server did not say. */
    now: number | null;
    /** With a full cache and many connections. */
    most: number;
}

export interface ProvisionStep {
    position: number;
    label: string;
    status: StepStatus;
    /** Only while it runs. */
    started_at?: Timestamp;
    duration_ms?: number | null;
    /** What the step printed; empty until it runs. */
    output?: string | null;
    /** The new server restarts in this step, or did. */
    restarts?: boolean;
}

export type DiaryMeta = string | Record<string, string | number | boolean | null>;

export interface DiaryEntry extends TargetRef {
    id: Id;
    actor_type: ActorType;
    actor_name: string;
    /** The sentence after the actor's name, e.g. "deployed api.example.com over MCP." */
    text: string;
    time: Timestamp;
    meta?: DiaryMeta | null;
}

export interface SiteRow {
    removing?: boolean;
    removal_error?: string | null;
    id: PublicId;
    name: string;
    domain: string;
    favicon_url?: string;
    /** Visitors without a site see it. */
    default_site?: boolean;
    runtime: Runtime;
    project_id: PublicId;
    server_name: string;
    server_id: PublicId;
    status: SiteStatus;
    down_since?: Timestamp | null;
    /** It went down soon after its last deploy began. */
    after_deploy?: boolean;
    setup_failed?: boolean;
    /** The last deploy failed or went back. */
    deploy_failed?: boolean;
    /** Its queue workers stopped by themselves. */
    worker_failed?: boolean;
    release_sha?: string | null;
    /** The serving release’s commit message. */
    release_message?: string | null;
    /** `owner/name`, for the SHA's GitHub link. */
    repository: string;
    last_deploy_at?: Timestamp | null;
    /** The last check, only when the site is not checked any more. */
    checked_at?: Timestamp;
    response_ms?: number | null;
    /** Missing before the first check. */
    pulse?: PulseStrip;
    /** The live Laravel version no longer gets security fixes. */
    laravel_ended?: boolean;
    /** The PHP values that somebody changed, only in a list of such sites. */
    php_changed?: string[];
}

/** A database program of a server, with the sites that use it. */
export interface HostProgram extends ServerProgram {
    /** The day of its last fixes. */
    until: string | null;
    /** The first of them. */
    sites: string[];
    used_by: number;
}

/** Why a program cannot be chosen, by the program. */
export type DatabaseRefusals = Partial<Record<DatabaseKind, string>>;

/** What a server has for the database of a new site. */
export interface DatabaseHost {
    programs: HostProgram[];
    /** Null before the first reading of the server. */
    memory: ServerMemory | null;
    /** Why it cannot get a program that Sokmo adds, or cannot take a site in it. */
    refusals: DatabaseRefusals;
    /** The only program and version that it can get for now. */
    reserved?: { kind: DatabaseKind; version: string };
}

export interface SharedUser {
    /** A site that can lend it. */
    id: PublicId;
    user: string;
    sites: { name: string; domain: string }[];
}

export interface ServerOption {
    runs_panel?: boolean;
    local_setup?: { steps: ProvisionStep[]; error?: string };
    databases?: DatabaseHost;
    /** Why a site here cannot have its database in a program of another server. */
    guest_refusals?: DatabaseRefusals;
    project_id?: PublicId;
    role?: 'app_database' | 'app';
    web_server?: WebServer;
    private_ip_address?: string | null;
    /** The database server that belongs to it. */
    database_server_id?: PublicId;
    taken_names?: string[];
    taken_slugs?: string[];
    /** The Linux users that a new site can have too, each with all its sites. */
    site_users?: SharedUser[];
    /** Why a new site cannot have one of them. */
    users_refusal?: string;
    ip_address: string;
    id: PublicId;
    name: string;
    /** Only a ready server can take a site; the form shows the others disabled. */
    status?: ServerStatus | null;
    sites?: number;
    unreachable?: boolean;
    /** When the newest reading was taken, also an old one. */
    read_at?: string | null;
    /** What is free, only from a fresh reading. */
    room?: { memory: FreeSpace | null; disk: FreeSpace | null } | null;
    /** Why it cannot run Laravel PHP sites now. */
    php_problem?: string;
    /** It has as many Laravel PHP sites as its memory holds. */
    php_full?: string;
    /** The PHP versions its sites run already. */
    php_versions?: string[];
    /** The Redis that a new site here can have. */
    redis?: {
        limit_mb: number | null;
        /** What the server leaves free for one of this limit. */
        kept_mb?: number | null;
        refusal?: string;
        memory: 'enough' | 'small' | 'unknown';
        /** The same as `php_full`, together with this Redis. */
        php_full?: string;
    };
    /** Why it cannot build an app now. */
    build_problem?: string | null;
    /** The same for an app with a frontend, which needs a newer agent. */
    frontend_refusal?: string | null;
    /** It can build a frontend, and has too little memory for it. */
    too_small?: string | null;
    /** The same for Vue and Svelte, whose builds need more. */
    too_small_for_heavy?: string | null;
    composer?: BuildComposer | null;
}

/** Where the releases of a site are made. */
export type BuildsOn = 'server' | 'github';

export interface BuildComposer {
    version: string | null;
    /** The server does not have it yet, and gets it before the first build. */
    installs_first: boolean;
}

export type BuildState = 'waiting' | 'running' | 'built' | 'failed' | 'stopped' | 'unknown';

export type BuildProblemCode =
    | 'memory'
    | 'server_memory'
    | 'disk'
    | 'time'
    | 'extension'
    | 'token'
    | 'lock'
    | 'php'
    | 'node'
    | 'app'
    | 'code_parts'
    | 'command'
    | 'code'
    | 'network'
    | 'interrupted'
    | 'user'
    | 'server'
    /** A newer version saved it. `text` still says what happened. */
    | 'unknown';

/** What can make the same commit build. */
export type BuildOffer =
    /** `from_disk_mib`: the part that the server takes from its swap. */
    | { kind: 'memory'; memory_mib: number; from_disk_mib: number | null }
    | { kind: 'extension'; id: string; name: string }
    | { kind: 'token' }
    | { kind: 'github' }
    | { kind: 'again' };

/** The build of one deploy on its own server. */
export interface DeploymentBuild {
    another_server?: boolean;
    state: BuildState;
    /** The site that builds there now. Without an ID when the reader may not see it. */
    waits_for: { site_id: PublicId | null; name: string } | null;
    can_stop: boolean;
    stopped_by: string | null;
    memory_mib: number;
    peak_mib: number | null;
    problem: {
        code: BuildProblemCode;
        /** A whole sentence from the panel. */
        text: string;
        /** The extensions that the site does not have. */
        missing: string[];
        needed_mib: number | null;
        free_mib: number | null;
        /** The words of the agent for it, where `code` alone does not say what helps. */
        said?: string;
    } | null;
    offer: BuildOffer | null;
    /** The file that asks for a Node.js version that does not exist. Null when somebody chose the version. */
    node_file?: string | null;
    packages?: PackagesOrigin[];
    /** The reader can build the same commit again without the packages that the server keeps. */
    can_build_fresh?: boolean;
}

/** Where the packages of a build came from. An older agent says nothing about it. */
export interface PackagesOrigin {
    kind: 'php' | 'frontend';
    /** They are those of an earlier build. */
    kept: boolean;
    /** A whole sentence from the panel. */
    text: string;
}

export type BuildCommandKey = 'install' | 'before_live' | 'after_live';

export interface BuildCommand {
    value: string | null;
    suggestion: string | null;
    custom: boolean;
}

export interface LastBuild {
    deployment_id: PublicId;
    sha: string;
    state: BuildState;
    at: Timestamp;
    total_ms: number | null;
    peak_mib: number | null;
    steps: Partial<
        Record<
            'build_code' | 'build_packages' | 'build_prepare' | 'build_node' | 'build_frontend' | 'build_pack',
            number | null
        >
    >;
    packages?: PackagesOrigin[];
}

/** What a package manager does with the code of a site. */
export interface ManagerCommands {
    name: PackageManager;
    /** Its lock file in this code. */
    lock: string | null;
    /** The lock file that it would write. */
    writes: string;
    install: string;
    build: string;
}

/** A command that somebody wrote. `value` is only for who may change it. */
export interface OwnCommand {
    value: string | null;
    custom: boolean;
}

/** Why a build on the server does not take a value for the browser. */
export type LeftOut = 'secret' | 'name' | 'size';

/** What builds the JavaScript of a site on its server. `unread`: GitHub did not say whether there is any. */
export type SiteFrontend =
    | { state: 'unread' }
    | {
          state: 'found';
          library: 'react' | 'vue' | 'svelte' | null;
          node: {
              choice: string | null;
              /** The version without a choice. */
              automatic: string;
              /** What the code asks for, in its own words. */
              asked: { text: string; file: string } | null;
              /** No version is what the code asks for. */
              unmet?: boolean;
              /** The versions to choose from, with the day of their last fixes. */
              lines: { version: string; until: string }[];
          };
          manager: {
              choice: PackageManager | null;
              automatic: PackageManager;
              /** The file that names it. */
              file: string | null;
          };
          managers: ManagerCommands[];
          install: OwnCommand;
          build: OwnCommand;
      };

/** Where a site is built and how. */
export interface SiteBuild {
    builds_on: BuildsOn | 'unknown';
    /** Why its server cannot build it. */
    refusal: string | null;
    /** Nothing for an app without one, and while nobody read the code. */
    frontend: SiteFrontend | null;
    /** The two that count only for an app with a frontend: its server cannot, or it has little memory for it. */
    frontend_refusal: string | null;
    too_small: string | null;
    /** The same for Vue and Svelte, whose builds need more. */
    too_small_for_heavy: string | null;
    commands: Record<BuildCommandKey, BuildCommand>;
    /** A sign-in for private packages is there. The panel never sends it. */
    has_composer_auth: boolean;
    memory: {
        limit_mib: number;
        suggested_mib: number;
        custom: boolean;
        peak_mib: number | null;
        free_mib: number | null;
    };
    /**
     * A push that came during a build. It builds by itself when that one has ended. With `unsure_since`, Sokmo asks
     * GitHub first whether it is the newest one.
     */
    waiting_push: { sha: string; message: string; unsure_since?: Timestamp } | null;
    /** The new release answers before visitors get it. */
    tries_first: boolean;
    composer: BuildComposer | null;
    /** The newest first. */
    last: LastBuild[];
}

/** The Composer that builds on a server use. */
export interface ServerComposer {
    version: string;
    /** A person chose it. Otherwise builds keep it up to date. */
    chosen: boolean;
    /** The one to go back to. */
    before: string | null;
    newest: string | null;
    /** Who builds with it. */
    sites: string[];
    changing: 'newest' | 'before' | null;
    error: string | null;
}

/** One line of what the server does. */
export interface OutputLine {
    at: Timestamp;
    /** `output`: what a program on the server printed, not our words. */
    tone: 'step' | 'good' | 'bad' | 'output';
    text: string;
}

export type PhpState = 'new' | 'suggested' | 'supported' | 'security_only' | 'ended';

/** The PHP version of a site, and what it can change to. */
export interface SitePhp {
    version: string;
    state: PhpState;
    /** The newest first. `installed`: another site on the server runs it. */
    choices: Array<{
        version: string;
        state: PhpState;
        installed: boolean;
        /** Extensions of the site that the server cannot give to this version. */
        lacks?: string[];
        /** The days of its last fixes of all kinds and of its last security fixes, such as "2027-12-31". */
        all_until: string;
        until: string;
    }>;
    /** Why it cannot change now. */
    problem?: string;
    /** The version that built the live release, when it is another one. */
    built_for?: string;
    /** What is still wrong after a retry of an extension that worked. */
    note?: string;
    /** The change that goes on, or the last one when it failed. */
    change?: {
        from: string;
        to: string;
        /** It gives the site other values, and the version stays. */
        settings: boolean;
        /** Extensions come or go, and the version stays. */
        extensions?: {
            added: string[];
            removed: string[];
            /** Installed and tried again, because PHP did not load them. */
            again?: string[];
            /** Xdebug and PCOV, when they only get more time. */
            longer?: string[];
        };
        state: 'queued' | 'running' | 'failed' | 'unknown';
        log: OutputLine[];
        error: string | null;
        started_at: Timestamp;
        finished_at: Timestamp | null;
        /** The version is still on the server after a failed change, and no site uses it. */
        leftover?: {
            /** `kept`: the removal did not work, and `error` says why. */
            state: 'offered' | 'queued' | 'removing' | 'removed' | 'kept';
            error: string | null;
            /** Where the version is, when the site is on another server now. */
            server?: string;
        };
    };
}

/** What somebody chose for the PHP of a site. What is missing follows Sokmo's defaults. Sizes are in MB. */
export interface PhpSettings {
    memory?: number;
    processes?: number;
    start?: 'ready' | 'needed';
    upload?: number;
    seconds?: number;
    fields?: number;
    /** What an app may give one request by itself. */
    max_memory?: number;
    /** For each job of a worker and each scheduled command. Without it, they have no limit. */
    job_memory?: number;
    /** Web pages cannot start programs on the server. */
    block_commands?: true;
    /** Values of `PhpValues.more`, by the names of PHP. */
    more?: Record<string, number>;
}

/** One value that few apps need. */
export interface PhpMore {
    /** As PHP calls it. */
    ini: string;
    name: string;
    about: string;
    unit: string;
    /** 0 is off and 1 is on. */
    switch: boolean;
    least: number;
    most: number;
    step: number;
    usual: number;
    /** Set when 0 turns it off, to the number that comes first after that. */
    from_off: number | null;
}

interface PhpMost {
    most: number;
    at: Timestamp;
}

interface PhpHit {
    /** Missing when failures from before the values changed are in the number. */
    count?: number;
    last: Timestamp;
}

/** What the PHP of a site really used in the last days. Memory and upload in bytes, times in milliseconds. */
export interface PhpUsed {
    read_at: Timestamp;
    /** Up to when the server's log was read, when that is long ago. */
    log_unread_since?: Timestamp;
    /** Up to when the server's log was read for failures. */
    log_read_at: Timestamp;
    /** Since when the failures count, after the server saw new values. */
    failures_since?: Timestamp;
    since: Timestamp;
    requests: number;
    /** Processes that run now. */
    running?: number;
    memory?: PhpMost;
    processes?: PhpMost;
    upload?: PhpMost;
    /** Without waiting for the database. Only this counts for the limit. */
    seconds?: PhpMost;
    slowest?: PhpMost;
    /** How often a request ran into the limit. */
    hits: { memory?: PhpHit; processes?: PhpHit; seconds?: PhpHit; fields?: PhpHit };
}

export interface PhpValues {
    chosen: PhpSettings;
    /** What applies without a choice. The processes follow the memory of the server. */
    usual: {
        memory: number;
        processes: number | null;
        start: 'ready' | 'needed' | null;
        upload: number;
        seconds: number;
        fields: number;
    };
    limits: Record<
        'memory' | 'processes' | 'upload' | 'seconds' | 'fields' | 'max_memory' | 'job_memory',
        [number, number]
    >;
    /** The first PHP version with `max_memory`, when the site runs an older one. */
    max_memory_since?: string;
    /** The functions that `block_commands` takes away. */
    commands: string[];
    more: PhpMore[];
    /** In MiB, and null until the server was read once. `kept` includes the system, panel, database and Redis. */
    memory: { total: number; kept: number; database: boolean; panel?: boolean; redis?: boolean } | null;
    /** The other sites on the server. */
    neighbours: number;
    /** Why nothing can change now. */
    problem?: string;
    /** Missing until the server said it once. */
    used?: PhpUsed;
    /** When the values of the web pages changed last. */
    changed_at?: Timestamp;
    /** What the last change replaced. */
    before?: { settings: PhpSettings; actor: string; at: Timestamp | null };
}

/** One package of PHP extensions. */
export interface PhpExtension {
    id: string;
    /** As Composer calls it. */
    called: string;
    /** What PHP calls its parts. */
    modules: string[];
    name: string;
    about: string;
    note: string;
    group: 'basics' | 'pictures' | 'documents' | 'databases' | 'cache' | 'queues' | 'services' | 'data' | 'errors';
    /** `needed`: every site has it. `temporary`: it ends by itself. `octane`: it comes with Laravel Octane. */
    kind: 'needed' | 'optional' | 'temporary' | 'octane';
    /** Others that a site gets with it. */
    needs: string[];
    on: boolean;
    /** Somebody turned it on for the whole server. */
    everywhere: boolean;
    /** False when the server cannot give it to the PHP version of the site. */
    available: boolean;
    /** The site has it, and PHP does not load it. */
    failing: boolean;
    /** The first few that need it, the app itself as `composer.json`. */
    needed_by: string[];
    needed_more: number;
    /** How many other sites on the server have it because somebody added it. */
    others: number;
}

/** What names an extension outside the PHP page. */
export type NamedExtension = Pick<PhpExtension, 'id' | 'called' | 'name' | 'group' | 'kind'>;

/** What the app needs and the site lacks. `id` is null when Sokmo does not offer it. */
export interface MissingExtension {
    id: string | null;
    name: string;
    by: string | null;
}

export interface PhpExtensions {
    list: PhpExtension[];
    /** What PHP brings itself. */
    built_in: string[];
    /** When the temporary ones end. */
    until?: Timestamp;
    /** Null while Sokmo did not read the app. `packages`: composer.lock told what they need. */
    app: { sha: string; live: boolean; packages: boolean; missing: MissingExtension[] } | null;
    /** Why nothing can change now. */
    problem?: string;
}

export interface FreeSpace {
    free_bytes: number;
    used_percent: number;
}

export interface LaravelSupport {
    /** The last day with security fixes, such as "2027-02-24". */
    until: string;
    /** `ending` within two months of that day. */
    state: 'supported' | 'ending' | 'ended';
    /** The version to update to, when there is a newer one. */
    newer: number | null;
}

export interface SiteDetail {
    /** Where it is built. */
    builds_on: BuildsOn | 'unknown';
    /** Its server builds the JavaScript too, with the values of its environment for the browser. */
    builds_frontend: boolean;
    /** For whom it answers besides its own visitors: people at the IP address, or at a domain without a site. */
    default_for: ('address' | 'domain')[];
    /** The program of its database, wherever that is. */
    database_kind: DatabaseKind | 'sqlite';
    project_id?: PublicId;
    release_id: number | null;
    repeated_releases: number[];
    release_unknown: boolean;
    /** The app still runs this release, although `release_sha` is in place. */
    running_sha?: string | null;
    /** When Sokmo last went back to an older copy of itself. Only beside `running_sha`. */
    restored_at?: Timestamp;
    environment_status?: 'pending' | 'saved' | 'applied' | 'failed';
    environment_restart: boolean;
    environment_claimed: boolean;
    environment_error?: string | null;
    /** The server had another APP_KEY than the one that was added here, and nobody decided yet. */
    app_key_kept: boolean;
    removing: boolean;
    removal_error?: string | null;
    finish_removal?: string;
    id: PublicId;
    name: string;
    slug: string;
    base_dir: string;
    domain: string;
    favicon_url?: string;
    runtime: Runtime;
    status: SiteStatus;
    repository: string;
    branch: string;
    binary_name: string;
    /** Only for Laravel PHP, such as `8.5`. */
    php_version?: string;
    /** The version of Laravel PHP in the live release, such as 12. */
    laravel_major?: number;
    /** How long it gets security fixes. Missing for a version that Sokmo does not know. */
    laravel_support?: LaravelSupport;
    /** Missing for Laravel PHP, which listens on a socket. */
    port?: number;
    health_path: string;
    server_id: PublicId;
    server_name: string;
    server_provider: ServerProvider;
    server_ip: string;
    server_unreachable: boolean;
    server_status: ServerStatus;
    /** The GitHub App may not read it any more. */
    repository_lost: boolean;
    release_sha?: string | null;
    /** What compiled the live release, such as `Go 1.27.1`, when its build said so. */
    built_with?: string | null;
    response_ms?: number | null;
    setup_status: SetupStatus;
    set_up: boolean;
    /** Why the last setup run failed. */
    setup_error?: string | null;
    setup_error_code?: string;
    /** Saved changes wait for a deploy or other work on the site to end. */
    setup_waiting: boolean;
    /** Other domains that serve the same app. */
    aliases: string[];
    /** Other domains that send visitors to `domain`. */
    redirects: string[];
    /** Whether the `www` counterpart of the domain redirects to it. */
    www_redirect: boolean;
    /** The host that redirects, such as `www.shop.example.com`, when `www_redirect` is on. */
    www_redirect_from?: string | null;
    /** Queue worker processes, 1 to 8. */
    workers: number;
    /** Queues in priority order; empty means the default queue. */
    queues: string[];
    /** Laravel Horizon in the place of these workers. */
    horizon: boolean;
    /** What somebody has to look at. The menu of the site marks the part that has it. */
    to_look_at: { deploy: boolean; backup: boolean; restore_test: boolean; worker: boolean; protection: boolean };
    /** Null when the server's agent is too old for it: then the site has no such page. */
    protection: ProtectionMode | null;
}

/** What a domain of a site does besides being the main one. */
export type DomainRole = 'serve' | 'redirect';

/** What Sokmo saw in front of a domain: visitors reach it before they reach the server. */
export type InFront = 'cloudflare' | 'other';

/** How the visitors of a site arrive, as somebody has set it. */
export type ArrivalWay = 'direct' | 'cloudflare' | 'proxies';

export interface SiteArrival {
    how: ArrivalWay;
    /** One's own proxies. Empty unless `how` is `proxies`. */
    proxies: Array<{ network: string; private: boolean }>;
    /** What Sokmo saw at its last look, the main domain first. `null` is also "not seen yet". */
    domains: Array<{ name: string; main: boolean; behind: InFront | null }>;
    suggested: 'cloudflare' | 'proxies' | null;
    /** Cloudflare is in front of some domains and another proxy in front of others. One setting serves one of them. */
    mixed: boolean;
    /** Why this server cannot do it, as a sentence to show. */
    blocked: string | null;
}

export type ProtectionMode = 'off' | 'watch' | 'on';
/** On the page of all sites: Off is only called so once the server took it. */
export type ProtectionListed = ProtectionMode | 'off_waits';

/** The two limits, which count one visitor at a time. */
export type ProtectionLimit = 'sign_in' | 'site';

/** The pages that only scanners ask for. */
export type ScannerCheck = 'wordpress' | 'secret_files' | 'database_tools';

/** The checks that tell the team when they refuse far more than usual. */
export type AlertCheck = ProtectionLimit | 'uploads';

export type ProtectionCheck = ScannerCheck | AlertCheck;

/** What Protection stopped in one hour, or would have. A check that is missing stopped nothing. */
export type ProtectionHour = Partial<Record<ProtectionCheck, number>> & {
    at: Timestamp;
    /** Requests that reached the app. Null when nobody counts them, as for Rust and Go. */
    through: number | null;
    /** Some of it may be from before the server refused anybody. */
    only_counted?: boolean;
    /** Files that the app got. Missing in an hour without any, and for Rust and Go. */
    files?: ProtectionFiles;
    /** A newer agent counted something that Sokmo did not know. It is in none of these numbers. */
    unknown?: boolean;
};

/** Files of visitors. The refused ones are the check `uploads`, so no file is in two of these numbers. */
export interface ProtectionFiles {
    reached: number;
    /** SVG, HTML and XML. They reached the app too. */
    scripts: number;
    /** The check failed, so they passed. */
    unchecked: number;
    /** There were more than the server can count. */
    at_least: boolean;
}

export interface VisitorLimit {
    on: boolean;
    per_minute: number;
    /** What − and + go through, smallest first. */
    steps: number[];
}

/** Somebody or something that a check lets through. */
export interface ProtectionAllowed {
    id: PublicId;
    what: 'address' | 'path' | 'pages';
    /** Null for the address of a visitor, when whoever looks may not see it. */
    value: string | null;
    check: ProtectionCheck;
    by: string | null;
    at: Timestamp;
}

/** A limit that refuses far more than usual. It stays on until the owner decides. */
export interface ProtectionAlert {
    check: AlertCheck;
    since: Timestamp;
    refused: number;
    addresses: number;
    /** What it was in the days before. */
    before: number;
    before_days: number;
}

export interface SiteProtection {
    mode: ProtectionMode;
    /** When this mode began. */
    since: Timestamp;
    web_server: 'nginx' | 'caddy';
    /** What the server lacks. Then only Off can be chosen. */
    needs_agent?: string;
    /** Off was chosen, and the server has not taken it yet. */
    off_waits?: boolean;
    /** Sokmo went back to an older copy of itself, so these wait until a person sends them. */
    held?: boolean;
    watch: { started_at: Timestamp; ends_at: Timestamp; over: boolean } | null;
    scanners: {
        on: boolean;
        /** The app has such pages itself, so these are not checked. */
        has: ScannerCheck[];
        /** Nobody has read the code of the app yet. Until then only secret files are refused. */
        unread?: boolean;
    };
    limits: {
        on: boolean;
        /** Why limits cannot work here. */
        needs: 'real_address' | 'nginx' | null;
        /** What stands in front, while the real address is missing. */
        behind: InFront | null;
        sign_in: VisitorLimit & {
            path: string;
            /** Turned on while the question about its visitors is open. */
            only_watches: boolean;
            /** Forms of this library may go to a path that the limit does not see. */
            unseen: 'livewire' | null;
        };
        site: VisitorLimit;
    };
    uploads: {
        on: boolean;
        /** Looks at each file before the app gets it, and why that cannot work here. */
        /** `file`: the server cannot write what checks them, and goes on trying. */
        arrive: { on: boolean; needs: 'php' | 'own_prepend' | 'file' | null };
        /** Files of visitors open without scripts. */
        open: { on: boolean };
    };
    /** The last 8 days, only hours with something in them. */
    hours: ProtectionHour[];
    counted_at: Timestamp | null;
    allowed: ProtectionAllowed[];
    alert: ProtectionAlert | null;
}

/** What somebody can allow. The body of the request, without a change. */
export type ProtectionAllow =
    | { what: 'address'; check: ProtectionLimit; addresses: string[] }
    /** Without a check it is about the limit of the whole site. */
    | { what: 'path'; check?: 'uploads'; path: string }
    | { what: 'pages'; check: 'wordpress' | 'database_tools' };

export interface ProtectionLine {
    check: ProtectionCheck;
    paths: string[];
    count: number;
    /** Some of them. `address_count` is all. */
    addresses: string[];
    address_count: number;
    last: Timestamp;
    /** The web server refuses it in every mode. */
    always: boolean;
    /** Pages among them that it refuses in every mode, while the others can be allowed. See `joinLines`. */
    still?: string[];
    allow: ProtectionAllow | null;
}

/** One refused file. Nobody knows its name. */
export interface RefusedFile {
    at: Timestamp;
    why: 'script' | 'code_in_picture' | 'no_picture' | 'server_file';
    /** The ending of its name: empty without one, `other` for one that Sokmo does not know. */
    says: string;
    size: number;
    path: string;
    address: string;
    /** True: the app got a failed upload. False: only counted. Null when the server did not note it. */
    refused: boolean | null;
    /** Files of this address since `since`, refused or only counted. */
    same_visitor: number;
    /** The visitor wrote the address in another way, such as `%2F` for `/`, and PHP allows no such page. */
    never: boolean;
    allow: ProtectionAllow | null;
}

/** One address that made over half of the hits of a limit, on three days or more. */
export interface ProtectionQuestion {
    check: ProtectionLimit;
    address: string;
    count: number;
    days: Array<{ day: string; count: number }>;
    /** The hours of the day when it came. */
    hours: number[];
    weekend: boolean;
}

/** What the server itself answers: who and where. The panel keeps nothing of it. */
export interface ProtectionSeen {
    asked_at: Timestamp;
    /** `since`, and the days and hours of the question, are in this zone. */
    zone: string;
    since: Timestamp;
    silence: 'no_answer' | null;
    /** The list was full, so the counts are "at least". */
    cut: boolean;
    /** A newer agent has a reason that Sokmo does not know, and it is in no line. */
    unknown: boolean;
    lines: ProtectionLine[];
    /** The newest 20, the newest first. */
    files: RefusedFile[];
    bars: { check: AlertCheck; minutes: number; from: Timestamp; counts: number[] } | null;
    /** The most requests of one address in one minute, for the check of `bars`. */
    busiest: Array<{ address: string; most: number }>;
    question: ProtectionQuestion | null;
}

/** The domains of a site, for its Settings tab. */
export interface SiteDomains {
    others: Array<{ name: string; role: DomainRole }>;
    /** Whether `APP_URL` has the main domain, another one, or is not set. */
    app_url: 'main' | 'other' | 'missing';
    needs_agent: boolean;
    /** The last change of the main domain. */
    change?: {
        from: string;
        to: string;
        state: 'queued' | 'running' | 'done' | 'failed' | 'unknown';
        undo: boolean;
        can_undo: boolean;
        app_url: boolean;
        error?: string;
        at: Timestamp;
    };
}

/** A DNS record that leads a name to the server. */
export interface RecordFor {
    record_type: 'A' | 'AAAA';
    value: string;
    /** The name works without it. */
    optional: boolean;
    /** The name has it already. */
    found: boolean;
}

/** What the DNS says about a name, and what it should say. */
export interface DnsFacts {
    name: string;
    addresses: string[];
    /** The records to add; every visitor needs the first. */
    records: RecordFor[];
    wrong: { record_type: 'A' | 'AAAA'; address: string }[];
    /** Which records to change, when some lead somewhere else. */
    advice: string | null;
}

/** Why a domain has no certificate yet, as far as its server knows it. */
export interface CertificateReason {
    /** Nothing went wrong so far: the server waits before it asks. */
    waits: boolean;
    /** There is one, but its last day is over. */
    expired: boolean;
    text: string;
    /** The words of the certificate authority, when Sokmo does not know the reason. */
    said: string | null;
    /** The authority makes none before. */
    until: Timestamp | null;
    tried: Timestamp | null;
    /** The server asks again at the latest then. */
    next: Timestamp | null;
}

/** What a visitor of one domain meets now, and the DNS records it needs. */
export interface DomainCheck extends DnsFacts {
    state: 'waiting' | 'elsewhere' | 'proxied' | 'circles' | 'certificate' | 'refused' | 'live' | 'unknown';
    behind?: InFront | null;
    /** It answers through Cloudflare, and nothing says that this server gave the answer. */
    hidden?: boolean;
    certificate?: CertificateReason | null;
}

/** A push to the repository of a site, and what came of it. */
export interface SitePush {
    /** The branch, or the tag when `decision` says so. */
    ref_name: string;
    /** A push that deletes a branch has none. */
    sha: string | null;
    received_at: string;
    decision: string;
    state: 'started' | 'waiting' | 'nothing';
    text: string;
}

export interface DeploymentRow {
    release_id?: number;
    id: PublicId;
    sha: string;
    message: string;
    trigger: DeploymentTrigger;
    actor: string;
    status: DeploymentStatus;
    /** `domain`: the release works and stays live, but visitors did not reach it. */
    cause: 'server' | 'app' | 'domain' | null;
    /** After `domain`: visitors reached the site since. */
    reached?: boolean;
    findings: { message: string; action: string }[] | null;
    restored_healthy: boolean | null;
    /** Somebody stopped its build, so nothing went wrong. */
    build_stopped?: boolean;
    /** The step of its command that failed after the release went live. */
    failed_after_live_step?: number;
    duration_ms?: number | null;
    /** When its release went live. Only on a deploy that worked. */
    live_at?: Timestamp;
    /** When the release from before was back. Only on a deploy that was rolled back. */
    went_back_at?: Timestamp;
    /** Only with an unknown status, which does not say whether the deploy is over. */
    finished_at?: Timestamp | null;
    created_at: Timestamp;
}

/** A deploy in the list of every site's deploys. */
export interface ListedDeployment {
    id: PublicId;
    site: {
        id: PublicId;
        name: string;
        domain: string;
        branch: string;
        runtime: Runtime;
        favicon_url?: string;
        repository?: string;
    };
    full_sha?: string;
    sha: string;
    message: string;
    trigger: DeploymentTrigger;
    actor: string;
    status: DeploymentStatus;
    restored_healthy: boolean | null;
    build_stopped?: boolean;
    failed_after_live_step?: number;
    /** The site serves this deploy's release now. */
    serving: boolean;
    started_at: Timestamp | null;
    duration_ms: number | null;
    created_at: Timestamp;
}

/** A build that failed on GitHub, so nothing was deployed. */
export interface FailedBuild {
    site: { id: PublicId; name: string; repository?: string };
    full_sha?: string;
    live_full_sha?: string | null;
    sha: string;
    message: string;
    reason: 'failed' | 'timed_out' | 'not_started';
    /** The run on github.com. */
    url: string;
    failed_at: Timestamp;
    live_sha: string | null;
    live_unknown: boolean;
}

export interface DeploymentDetail extends DeploymentRow {
    wait?: 'queue' | 'server' | 'no_sign' | 'unknown';
    full_sha: string;
    previous_release_id?: number | null;
    started_at?: Timestamp | null;
    finished_at?: Timestamp | null;
    /** What compiled the release, such as `Go 1.27.1`, when its build said so. */
    built_with?: string | null;
    /** The release a rollback restored, when there was one. */
    previous_sha?: string | null;
    /** The branch it was built from, when known. */
    branch?: string | null;
}

/** What was new in a deploy that went live. Names and messages come from other people: show them as text. */
export interface DeployChanges {
    /** `listed`, or why there is no list of commits. */
    source:
        | 'pending'
        | 'unknown'
        | 'listed'
        | 'first'
        | 'same'
        | 'rollback'
        | 'older'
        | 'rewritten'
        | 'unsure'
        | 'not_github'
        | 'not_found'
        | 'missing';
    /** The newest first, at most 250. */
    commits: { sha: string; title: string; author: string }[];
    total: number;
    /** `more`: GitHub counted only the first 300. */
    files: { total: number; app: number; pages: number; tests: number; database: number; more: boolean } | null;
    /** The names of environment keys, never a value. */
    keys: DeployKeyChange[];
    more_keys: number;
    php: { what: string; by: string; at: Timestamp }[];
    migrations: DeployMigrations;
    compare_url: string | null;
    before: { sha: string; message: string; deployment: PublicId | null; live_ms: number | null } | null;
    /** No release was live before it. Without `before` too, Sokmo does not know which one was. */
    nothing_before: boolean;
    live: boolean;
    live_from: Timestamp | null;
    live_until: Timestamp | null;
    /** The deploy that took its place. */
    next: { id: PublicId; sha: string; message: string } | null;
    health: { verdict: 'same' | 'slower' | 'failing'; before: HealthSide; now: HealthSide } | null;
}

export interface DeployKeyChange {
    name: string;
    /** `set`: from before Sokmo kept whether a key was new. */
    what: 'new' | 'changed' | 'removed' | 'set';
    by: string;
    agent: boolean;
    at: Timestamp;
}

export interface DeployMigrations {
    names: string[];
    count: number;
}

export interface HealthSide {
    minutes: number;
    checks: number;
    failed: number;
    ms: number | null;
}

/** What a rollback takes away, and what it leaves as it is. */
export interface GoingBack {
    /** `null` when Sokmo has no list of all of them. */
    commits: number | null;
    titles: string[];
    deploys: number;
    migrations: DeployMigrations;
    keys: string[];
    more_keys: number;
    php: string[];
}

export interface DeploymentStep {
    position: number;
    key?: string;
    label: string;
    command?: string | null;
    status: StepStatus;
    duration_ms?: number | null;
    started_at?: Timestamp | null;
    finished_at?: Timestamp | null;
    /** The median of this step's recent runs, for a running step's progress. */
    typical_duration_ms?: number | null;
}

export interface LogLine {
    t: string;
    msg: string;
    kind: LogKind;
    /** The line's number in the whole log, for #L links. */
    n?: number;
    step_key?: string | null;
}

export interface DeploymentCause {
    /** null when only the failed step is known. */
    error_line?: number | null;
    message?: string;
    summary: string;
    migration_failure?: string;
    detail?: string | null;
    /** The PHP extensions that the release needed and the site did not have. `on`: it has them by now. */
    extensions?: { id: string | null; name: string; on: boolean }[];
    /** The command before going live failed after migrations of this release ran. */
    migrated?: boolean;
}

export interface Daemon {
    kind: DaemonKind;
    unit_name: string;
    status: string;
    last_run_at: Timestamp | null;
    last_run_failed: boolean | null;
    checked_at: Timestamp | null;
    stopped_at: Timestamp | null;
}

export interface HealthCheck {
    status_code: number;
    response_ms?: number;
    checked_at: Timestamp;
}

/** What Sokmo did already for a site that was never deployed. */
export interface BeforeFirstDeploy {
    /** The keys that have the value from Sokmo. */
    filled: string[];
    /** The app has a key of its own. Without one the first deploy makes it. */
    app_key: boolean;
    /** The cache, the queue and the sessions that Sokmo chose are in the site's database. */
    in_database: boolean;
    /** What is in the Redis of the site instead. */
    in_redis?: RedisPlaces;
    /** Nothing of this team is live yet. */
    first_site: boolean;
}

export interface EnvKey {
    key: string;
    type: 'config' | 'secret';
}

export interface AccessToken {
    id: PublicId;
    name: string;
    scope: SavedScope;
    /** The domains the token is limited to; null when it reaches every site. */
    sites: string[] | null;
    expires_at?: Timestamp | null;
    last_used_at?: Timestamp | null;
    created_at: Timestamp;
    /** Calls per day for the last 14 days, oldest first (always 14 entries). */
    calls_per_day: Array<{ date: string; count: number }>;
}

export interface McpTool {
    name: string;
    scope: TokenScope;
    description: string;
}

/** What a denied or failed agent call recorded. */
export interface AuditMeta {
    /** The whole sentence after the name, written by the server. */
    words?: string;
    /** A link from the panel's server also removed the passkeys and the authenticator app. */
    second_factor?: boolean;
    /** Whether somebody looked at a database login or copied it. */
    how?: 'shown' | 'copied';
    /** Who or what a database login is for, and what it may do. */
    login?: string;
    access?: 'read' | 'write';
    /** Whom an invitation is for: only for owners and admins. */
    email?: string;
    role?: string;
    previous_role?: string;
    project?: string;
    /** What moved, when it was more than one. */
    names?: string[];
    previous_name?: string;
    /** A site’s main domain, branch, health path, PHP version or PHP extensions before and after a change. */
    from?: string;
    to?: string;
    /** Whether the sites of a server got the plan of its tuning, or their old addresses. */
    direction?: 'use' | 'back';
    /** PHP extensions that a site already had: tried again, with more time, or ended by themselves. */
    again?: string;
    longer?: string;
    ended?: string;
    /** The PHP settings that somebody changed, in words. */
    changed?: string[];
    /** The domain a site got, lost or uses in another way. */
    domain?: string;
    restart?: boolean;
    restarted?: boolean;
    database?: 'dropped' | 'gone' | 'kept' | 'left' | 'none';
    /** Only the panel’s records went, because the server did not answer. */
    panel_only?: boolean;
    /** The server had another site under the number of this one, and kept it. */
    number_taken?: boolean;
    sites?: number;
    /** The PHP version that was removed from a server, or the version of `program`. */
    version?: string;
    /** The database program that was installed on a server, such as `MySQL`. */
    program?: string;
    /** A backup schedule. */
    every?: BackupEvery;
    keep_days?: number;
    server?: string;
    method?: string;
    redirect_host?: string;
    grant_scope?: string;
    key?: string | null;
    /** The site a storage connection was attached to. */
    site?: string | null;
    token_name?: string | null;
    required_scope?: string | null;
    held_scope?: string | null;
    ip?: string | null;
    step?: string | null;
    reason?: string | null;
    /** What a server installed, and how its sites took it. */
    installed?: string | null;
    answered?: string | null;
}

export interface AuditEntry extends TargetRef {
    id: Id;
    actor_type: ActorType;
    actor_name: string;
    action: string;
    target: string;
    result: string;
    created_at: Timestamp;
    meta?: AuditMeta | null;
}

/** The fleet's counts, as the backend derives `fleet.overall` from them. */
export interface FleetCountsProp {
    sites_up: number;
    sites_down: number;
    sites_deploying: number;
    sites_waiting: number;
    sites_unchecked?: number;
    servers_total: number;
    servers_waiting: number;
    servers_failed: number;
    servers_provisioning: number;
    servers_unreachable: number;
}

export interface StorageConnection {
    id: string;
    name: string;
    endpoint: string;
    region: string;
    bucket: string;
    prefix: string | null;
    /** The end of the access key, such as "…WXYZ"; never the key. */
    key_hint: string | null;
    tested_at: Timestamp | null;
    /** Why the last test failed. */
    test_error: string | null;
    /** The backups kept there. While there are any, the endpoint and the bucket stay as they are. */
    backups: number;
    /** The good copies there. `panel` says that Sokmo's own are among them. */
    copies: { sites: number; bytes: number; newest: Timestamp | null; panel: boolean };
    /** The domains of the sites with this bucket in their .env. */
    sites: string[];
    /** The domains of the sites that have the key or the bucket of the backups in their .env. */
    sites_with_key: string[];
}

/** "expired": past its time; its file is being deleted. */
export type BackupStatus = 'queued' | 'running' | 'succeeded' | 'failed' | 'stopped' | 'expired' | 'unknown';

export interface Backup {
    id: string;
    /** Null once the site is removed; the names below stay. */
    site_id: string | null;
    site_name: string;
    domain: string;
    database: string;
    status: BackupStatus;
    /** Why it failed or stopped, or what is in its way right now. */
    error: string | null;
    actor: string;
    /** The size of the encrypted file; while it runs, what was sent so far. */
    bytes: number | null;
    postgres_version: number | null;
    program: DatabaseKind;
    /** The version of MySQL or MariaDB that made it, such as "9.7.4". */
    release: string | null;
    /** Tables that MySQL or MariaDB cannot hold still while the app writes. */
    unsteady: string[];
    /** Why Sokmo cannot restore it. */
    restore_off: string | null;
    /** The connection's name; null once the connection is removed. */
    storage: string | null;
    bucket: string | null;
    object_key: string | null;
    file_name: string;
    trigger: 'manual' | 'schedule' | 'unknown';
    /** The first one since the schedule was turned on, or a try for it. Its restore test follows at once. */
    first: boolean;
    /** The server read and sent everything, and storage puts it together. */
    sent: boolean;
    /** 2 for the second try of a scheduled backup. */
    attempt: number;
    /** Why the first one failed. Only on a second try. */
    first_try: Pick<Backup, 'error' | 'stopped_at'> | null;
    /** How often in a row a deploy stopped it. After two it waits for a quiet moment. */
    deploy_stops: number;
    /** It waits at least until then. */
    start_after: Timestamp | null;
    created_at: Timestamp;
    started_at: Timestamp | null;
    finished_at: Timestamp | null;
    /** When a restore of it last had every table. */
    tested_at: Timestamp | null;
    tested_tables: number | null;
    tested_rows: number | null;
    /** Where a failed one stopped; null when its reason does not tell. */
    stopped_at: 'server' | 'database' | 'bucket' | null;
    /** About how much disk a restore needs. Only on the site's own page. */
    room_needed: number | null;
    /** The name of the server that a restore needs, while it does not answer. */
    silent_server: string | null;
}

/** "due": later today. "unknown": nothing says whether there should be a copy. */
export type NightState = 'saved' | 'tested' | 'failed' | 'missed' | 'running' | 'due' | 'unknown';

/** The nightly copy of Sokmo itself. */
export interface PanelCopyState {
    /** Null until it is turned on, and when its storage was removed. */
    storage: { id: PublicId; name: string; endpoint: string; bucket: string } | null;
    /** `release` is the version that a new server starts with, such as "v0.2.0". */
    last_good: { at: string; bytes: number | null; release: string } | null;
    /** One is on its way, or waits for its second try. */
    active: boolean;
    /** The newest one has a state that only a newer version of Sokmo knows. */
    unknown: boolean;
    /** Why there is no new good copy. */
    problem: string | null;
    /** Nights in a row without a copy, up to now. */
    without: number;
    downloaded_at: string | null;
    /** Why the downloaded file does not bring this panel back: its keys changed, the place of the copies or
     *  the settings that somebody added to the panel. */
    file_outdated: 'keys' | 'place' | 'settings' | null;
    settings_unreadable: boolean;
    /** Oldest first. */
    nights: NightState[];
}

/** One calendar day of a site's backups, with its newest copy. */
export interface BackupNight {
    /** "2026-12-23", in the time zone of the schedule. */
    date: string;
    state: NightState;
    at: Timestamp | null;
    bytes: number | null;
    seconds: number | null;
    /** How many good copies there are, and how many tries failed. */
    copies: number;
    failed: number;
    reason: string | null;
    backup_id: string | null;
}

/** The disk of the site's database, from the last reading of its server. */
export interface BackupDisk {
    server: string;
    total: number;
    free: number;
    read_at: Timestamp;
    /** Too old to say how full the disk is now. */
    old: boolean;
}

export type BackupEvery = 'off' | 'daily' | 'six_hours';

/** How a site's backups are doing, by the same rule as the alerts. */
export type BackupCoverage = 'problem' | 'unplanned' | 'pending' | 'good';

/**
 * How far the first copy of a site is. "sent": it waits to be opened. "unopened": its test did not pass,
 * or there will be none.
 */
export type FirstCopy = 'waiting' | 'copying' | 'sent' | 'opening' | 'opened' | 'failed' | 'unopened';

/** A site with a database, on the Backups page. */
export interface BackupSite {
    runtime?: Runtime;
    id: PublicId;
    name: string;
    domain: string;
    server_id: PublicId;
    server: string;
    project_id: PublicId;
    project: string;
    state: BackupCoverage;
    every: BackupEvery;
    /** Null when the site never had a schedule. */
    keep_days: number | null;
    storage: string | null;
    next_run_at: Timestamp | null;
    last_good_at: Timestamp | null;
    /** The size of the last good one. */
    bytes: number | null;
    /** The database's server, while it is not on the Sokmo agent: no backup can run there. */
    needs_agent: OldServer | null;
    active: 'queued' | 'running' | null;
    /** Why the last one failed, while they fail, or that the app uses another database. */
    reason: string | null;
    /** The app uses another database than the one in the backups. */
    other_database?: true;
    /** Why the newest backup did not restore in its test, while that is so. */
    test_failed?: string;
    /** On the day its schedule was turned on: how far its first copy is. */
    first?: FirstCopy;
    /** When that was. The sites of one choice have the same moment. */
    first_since?: Timestamp;
    /** The server that makes it: the one of the database. */
    first_on?: { id: PublicId; name: string; provider: string };
    /** One letter for each night: s, t, f, m, r, d or u, as in `NightState`. */
    nights?: string;
    /** The place of a night, and of its reason in the page's list. A row that came later has the reason itself. */
    night_reasons?: Array<[number, number | string]>;
}

export interface TeamNights {
    /** The time zone of the calendar. */
    zone: string;
    dates: string[];
    reasons: string[];
}

export interface OldServer {
    id: PublicId;
    name: string;
    /** The switch to the agent is on its way. */
    switching: boolean;
    agent_phase?: ServerDetail['agent_phase'];
}

export interface BackupSummary {
    sites: number;
    /** With a good backup from the last 24 hours, whoever started it. */
    fresh: number;
    unplanned: number;
    next_run_at: Timestamp | null;
    /** What all good backups take. Null where nobody counted. */
    stored_bytes: number | null;
}

export type RestoreStatus =
    | 'queued'
    | 'restoring'
    | 'ready'
    | 'switching'
    | 'live'
    | 'returning'
    | 'removing'
    | 'removed'
    | 'failed'
    | 'stopped';

/** One calendar week of restore tests. */
export interface TestWeek {
    /** Its Monday, such as "2026-12-21". */
    from: string;
    state: 'passed' | 'failed' | 'skipped' | 'not_run' | 'none';
    at: Timestamp | null;
    reason: string | null;
}

export type RestoreHelp = 'by_hand' | { server: PublicId };

/** The weekly restore tests of a site. */
export interface RestoreTests {
    unknown_restore?: boolean;
    /** The last restore that had every table, by the schedule or by a person. */
    passed: {
        at: Timestamp;
        backup_at: Timestamp;
        seconds: number | null;
        tables: number | null;
        rows: number | null;
    } | null;
    /** The newest test, when it did not pass. Only `failed` says something about the backup. */
    last: {
        status: 'failed' | 'skipped' | 'not_run';
        at: Timestamp;
        backup_at: Timestamp;
        reason: string | null;
        help?: RestoreHelp;
    } | null;
    /** The newest test that did not restore, until the copies open again. `last` can be a later one that could not run. */
    failed:
        | (NonNullable<RestoreTests['last']> & {
              status: 'failed';
              /** It was a test of `last_good`. Else nobody opened that one yet, or what was tested is deleted. */
              of_last_good: boolean;
          })
        | null;
    running: {
        id: PublicId;
        /** The server has not got it yet. */
        waiting: boolean;
        step: RestoreStep | null;
        bytes: number | null;
        backup_bytes: number;
        note: string | null;
    } | null;
    next_at: Timestamp | null;
    /** Oldest first, from the week of the first test on. */
    weeks: TestWeek[];
    /** Three weeks went by without a test. */
    overdue: boolean;
    /** Why the server cannot test the newest backup. */
    refused: string | null;
}

export type RestoreStep = 'check' | 'read' | 'index' | 'count' | 'switch' | 'remove';

export interface RestoreLine {
    at: Timestamp;
    tone: 'step' | 'good' | 'bad';
    text: string;
    /** The part of the work that begins with this line. */
    step?: RestoreStep;
}

/** A backup restored beside the site's database. */
export interface Restore {
    can_preview: boolean;
    can_recover?: boolean;
    update_agent?: { name: string; ip: string; port: number; updates: ServerUpdates };
    without_previous?: boolean;
    id: PublicId;
    status: RestoreStatus;
    actor: string;
    /** Null once the backup is deleted. */
    backup_id: string | null;
    backup_at: Timestamp;
    backup_bytes: number;
    /** The name that the site uses, before and after a switch. */
    database: string;
    restored_name: string;
    /** The site's own database, while the site uses the restored one. */
    kept_name: string | null;
    log: RestoreLine[];
    /** How much of the backup was read. */
    bytes: number | null;
    tables: number | null;
    rows: number | null;
    restored_bytes: number | null;
    /** The site's own database when the restore began. */
    live_tables: number | null;
    live_bytes: number | null;
    error: string | null;
    help?: RestoreHelp;
    /** The server has not got the current job yet. */
    waiting: boolean;
    /** Nobody knows how the last job ended: which database the site uses, or whether the copy is whole. */
    unsure: boolean;
    /** When the site was deployed after the backup. */
    deploys: Timestamp[];
    /** The site went back to its own database, which has not had the migrations of the live release. */
    deploy_again: boolean;
    has_redis: boolean;
    created_at: Timestamp;
    switched_at: Timestamp | null;
    finished_at: Timestamp | null;
}

/** The database of a restore that stands beside the one that the site uses. */
export interface DatabaseCopy {
    /** Both names that it can have, when Sokmo does not know which one the site uses. */
    name: string;
    unsure: boolean;
    backup_at: Timestamp;
    /** Since when it is the site’s old one; null for a restored one that the site does not use. */
    switched_at: Timestamp | null;
    /** When Sokmo measured it. `OtherCopies.known` has the size of now. */
    bytes: number | null;
    /** What the dialog sends back. Whoever agrees to a name agrees to the database that this job made. */
    made: AgreedCopy[];
}

/** A copy that a person agrees to delete. Another one can get its name, and not its job. */
export interface AgreedCopy {
    name: string;
    job: string;
}

/** The databases beside a site’s own, as its server says them now. */
export interface OtherCopies {
    /** Those that no `DatabaseCopy` describes. Null when the server did not say it, or when there are too many. */
    copies: (AgreedCopy & { bytes: number | null })[] | null;
    /** The one of `DatabaseCopy`. Null when it is not there: what has its name now is in `copies`. */
    known: { bytes: number | null } | null;
    /** Two of them are the ones that the page names as one, because nobody knows how a switch ended. */
    both: boolean;
    /** More than one removal takes. */
    too_many: boolean;
}

/** The schedule that new sites get by themselves. */
export interface NewSitesPlan {
    every: BackupEvery;
    keep_days: number;
    storage: string | null;
}

/** A site's schedule, also when it is off. */
export interface BackupPlan {
    every: BackupEvery;
    keep_days: number;
    storage: string | null;
    storage_name: string | null;
    time_zone: string;
    next_run_at: Timestamp | null;
    turned_on_by: string | null;
    state: BackupCoverage;
    /** The last one failed twice. */
    failing: boolean;
    /** Why, in the place where the schedule sends its copies. A copy somewhere else says nothing about that. */
    failing_because: string | null;
    /** Nothing is deleted for now, because there is no recent good backup. */
    keeps_old: 'backup' | 'restore_test' | null;
}

/** The team's backup key. The private half is only in the file the owner downloads. */
export interface BackupKey {
    public_key: string;
    downloaded_at: Timestamp | null;
}

/** A connection as a choice for backups. */
export type StorageOption = Pick<StorageConnection, 'id' | 'name' | 'bucket' | 'prefix'> & {
    /** Only on the Backups page, for the logo of the service. */
    endpoint?: string;
};

/** A connection as a site's Environment tab offers it. */
export type SiteStorage = StorageOption & {
    /** Its key or its bucket is the one of the team's backups, so no site gets it. */
    for_backups: boolean;
};

/** What a status page says about a site. "no_data": Sokmo did not check, so it does not know. */
export type PublicState = 'operational' | 'degraded' | 'down' | 'no_data';

export type IncidentState = 'investigating' | 'identified' | 'monitoring' | 'resolved';

export interface StatusPageRow {
    id: string;
    name: string;
    url: string;
    published: boolean;
    state: PublicState;
    headline: string;
    sites: number;
}

/** A site of the team that a page can list. */
export interface StatusSiteOption {
    id: string;
    name: string;
    domain: string;
    project_id: string;
    project: string;
    /** For the picker only; visitors never see it. */
    server_id: string;
    server: string;
}

/** A site on a page as the form holds it, in the order visitors see. */
export interface StatusSiteChoice {
    id: string;
    name: string;
    show_domain: boolean;
    /** Sites with the same heading stand together. */
    group: string | null;
}

export type StatusPageLayout = 'classic' | 'compact' | 'cards';
export type StatusPageTheme = 'system' | 'light' | 'dark';
export type StatusPageImageKind = 'logo' | 'logo_dark' | 'icon';

export interface StatusPageLook {
    layout: StatusPageLayout;
    theme: StatusPageTheme;
    /** The main colour as "#0b5394". */
    accent: string | null;
    intro: string | null;
    links: { label: string; url: string }[];
    show_bars: boolean;
    show_uptime: boolean;
    show_past_incidents: boolean;
}

export interface StatusPageImage {
    kind: StatusPageImageKind;
    src: string;
    width: number;
    height: number;
    /** Whether the picture can be seen on a light and on a dark page. */
    clear_on_light: boolean;
    clear_on_dark: boolean;
}

/** What the panel saw at the last look: no record, another address, a proxy, or this panel. */
export type DomainState = 'waiting' | 'missing' | 'elsewhere' | 'proxied' | 'ready';

/** A page's own domain. */
export interface StatusPageDomain {
    name: string;
    state: DomainState;
    /** Where it pointed at the last look. */
    addresses: string[];
    checked_at: Timestamp | null;
    /** Since when the record is right and the page public. */
    https_since: Timestamp | null;
    /** The DNS did not answer at the last check. */
    unanswered: boolean;
    /** Visitors use it now. */
    live: boolean;
    certificate?: CertificateReason | null;
}

/** What a DNS record names to reach this panel. */
export interface DnsTarget {
    host: string | null;
    addresses: string[];
    /** Where the domain led at the last check that is not this panel. */
    wrong: string[];
}

export interface StatusPageDetail extends Omit<StatusPageRow, 'sites'> {
    json_url: string;
    badge_url: string;
    domain: StatusPageDomain | null;
    indexable: boolean;
    sites: (Omit<StatusSiteChoice, 'group'> & { domain: string; state: PublicState; uptime_percent: number | null })[];
}

export interface IncidentNote {
    id: string;
    state: IncidentState;
    body: string;
    /** Only in the panel. */
    author: string;
    created_at: Timestamp;
}

export interface SiteIncident {
    id: string;
    site_id: PublicId | null;
    site: string;
    title: string;
    /** Found by the checks, so its title and times cannot be changed. */
    automatic: boolean;
    state: IncidentState | 'ongoing';
    started_at: Timestamp;
    ended_at: Timestamp | null;
    duration: string;
    notes: IncidentNote[];
}

export type ChannelType = 'webhook' | 'slack' | 'discord' | 'telegram' | 'email';
/** `unknown` is one that only a newer version of Sokmo knows: nothing is sent to it. */
export type SavedChannelType = ChannelType | 'unknown';
/** `held` waits for the end of the quiet hours; `grouped` was then sent as part of one message. */
export type DeliveryStatus = 'pending' | 'sent' | 'retrying' | 'failed' | 'held' | 'grouped' | 'unknown';
/** How important a message must be to reach a channel. */
export type MinSeverity = 'all' | 'warning' | 'danger';
/** A form field a channel type needs. */
export type ChannelField = 'url' | 'bot_token' | 'chat_id' | 'email';
/** site_down, deploy_failed, …; `test` for a message sent from the Notifications page. */
export type NotificationEvent = string;

export interface ChannelLastDelivery {
    id: Id;
    event: NotificationEvent;
    status: DeliveryStatus;
    attempts: number;
    response_code?: number | null;
    error?: string | null;
    created_at: Timestamp;
}

/** What a channel hears and when. Times of day are `22:00` in `time_zone`; null is off. */
export interface ChannelRuleSettings {
    min_severity: MinSeverity;
    time_zone: string;
    quiet_from: string | null;
    quiet_until: string | null;
    /** Whether "a site is down" waits for the end of the quiet hours too. */
    quiet_holds_down: boolean;
    digest_at: string | null;
    /** Minutes something may be down without a reaction before this channel is told. */
    escalate_after: number | null;
}

/** A site, a server or a database program that is down now. */
export interface Outage {
    id: Id;
    kind: 'site' | 'server' | 'database';
    name: string;
    url: string;
    since: Timestamp;
    /** It answers again since then, and Sokmo makes sure that it stays. */
    answers_since?: Timestamp | null;
    /** Since that answer nobody checked for a while, so nobody knows how it is now. */
    unchecked?: boolean;
    /** How often it went away since it began. */
    times?: number;
    reacted_at: Timestamp | null;
    reacted_by: string | null;
}

/** One thing that changed before a site went down. */
export interface SiteChange {
    kind:
        | 'deploy'
        | 'rollback'
        | 'environment'
        | 'php'
        | 'domain'
        | 'settings'
        | 'database'
        | 'restart'
        | 'backup'
        | 'server'
        | 'packages';
    what: string;
    note: string | null;
    by: string | null;
    /** An AI agent did it. */
    agent: boolean;
    at: Timestamp;
    /** Every check passed for this long after a deploy. Null when it did not, or when nobody knows. */
    good_minutes: number | null;
    deployment: string | null;
    server: string | null;
}

/** What changed before a site went down, the nearest first. */
export interface WhatChanged {
    since: Timestamp;
    /** How far back Sokmo looked. */
    hours: number;
    changes: SiteChange[];
    /** Older ones that are not in the list. */
    more: number;
    /** Its servers note what they install by themselves. */
    sees_updates: boolean;
}

export type StopKind = 'visitors' | 'web_server' | 'app' | 'database';
export type StopState = 'ok' | 'bad' | 'unknown';

/** A part of the way from a visitor to the database, and the line that comes to it. */
export interface StopPart {
    kind: StopKind;
    state: StopState;
    /** Without the full stop. */
    fact: string;
    since: Timestamp | null;
    line: StopState;
    /** What stops on the line, in a few words. */
    cut: string | null;
}

/** The newest error in the app's own log, without secrets. */
export interface AppSaid {
    line: string;
    count: number;
    /** There are more than were counted. */
    more: boolean;
    /** Null when there can be older ones that were not read. */
    first: Timestamp | null;
    last: Timestamp;
}

/** Where a site that is down stops, as its server and the last check say. */
export interface WhereItStops {
    asked_at: Timestamp | null;
    /** Why the server gave no facts. */
    silence: 'old_agent' | 'no_answer' | null;
    web_server: string;
    parts: StopPart[];
    /** `repair` is what to do, when it is known. */
    reason: { part: StopKind; text: string; repair?: string } | null;
    server: { id: string; name: string };
    room: {
        cpu_percent: number | null;
        mem_used_percent: number | null;
        disk_used_percent: number | null;
        at: Timestamp;
    } | null;
    /** Set when the database lives on another server. */
    database_server: { id: string; name: string } | null;
    /** Sokmo did not make the database and does not know where it lives. */
    database_elsewhere: boolean;
    log_read: boolean;
    /** It was read back to the moment the site went down, and not only for the last 24 hours. */
    log_whole: boolean;
    /** The search stopped before it was through, so an older error can be missing. */
    log_cut?: boolean;
    said: AppSaid | null;
}

/** The panel's own sign of life. The address holds a token, so only its host is sent. */
export interface Heartbeat {
    host: string | null;
    last_ok_at: Timestamp | null;
    failing_since: Timestamp | null;
    error: string | null;
}

export interface NotificationChannel extends Partial<ChannelRuleSettings> {
    id: Id;
    type: SavedChannelType;
    name: string;
    /** A hint such as the webhook's host or the email address; never a token or a full URL. */
    target: string;
    events: NotificationEvent[];
    created_at: Timestamp;
    last_delivery?: ChannelLastDelivery | null;
}

export interface NotificationDelivery {
    id: Id;
    channel_id: Id;
    channel_name: string;
    channel_type: SavedChannelType;
    event: NotificationEvent;
    title: string;
    status: DeliveryStatus;
    attempts: number;
    response_code?: number | null;
    error?: string | null;
    sent_at?: Timestamp | null;
    created_at: Timestamp;
}

export interface EventTypeOption {
    value: NotificationEvent;
    label: string;
    description: string;
    /** Whether a new channel starts subscribed to it. */
    default: boolean;
    /** The highest level it can have. */
    level?: MinSeverity;
}

export interface ChannelTypeOption {
    value: ChannelType;
    label: string;
    fields: ChannelField[];
}

/** What Sokmo last measured on a server. Any value can be missing when the probe couldn't read it. */
export interface MetricsSnapshot {
    captured_at: Timestamp;
    cpu_percent?: number | null;
    disk_used_percent?: number | null;
    root_total_bytes?: number | null;
    root_used_bytes?: number | null;
    root_free_bytes?: number | null;
    root_used_percent?: number | null;
    root_inodes_used_percent?: number | null;
    home_same_fs?: boolean | null;
    home_total_bytes?: number | null;
    home_used_bytes?: number | null;
    home_free_bytes?: number | null;
    home_used_percent?: number | null;
    home_inodes_used_percent?: number | null;
    mem_total_bytes?: number | null;
    mem_used_bytes?: number | null;
    mem_available_bytes?: number | null;
    mem_used_percent?: number | null;
    swap_total_bytes?: number | null;
    swap_used_bytes?: number | null;
    swap_used_percent?: number | null;
    load_1m?: number | null;
    load_5m?: number | null;
    load_15m?: number | null;
    cpus?: number | null;
    reboot_required?: boolean | null;
    reboot_required_packages?: string[];
    kernel_running?: string | null;
    updates_pending?: number | null;
    security_updates_pending?: number | null;
    services_need_restart?: number | null;
    uptime_seconds?: number | null;
    /** What the probe couldn't read this time. */
    errors?: string[];
}

export interface MetricsPoint {
    captured_at: Timestamp;
    cpu_percent?: number | null;
    load_1m?: number | null;
    disk_used_percent?: number | null;
    mem_used_percent?: number | null;
    swap_used_percent?: number | null;
}

export interface ServerMetrics {
    latest: MetricsSnapshot;
    /** The last 24 hours, oldest first. */
    series: MetricsPoint[];
    /** When the series ends. It is later than the last reading while the server does not answer. */
    at: Timestamp;
    /** The oldest reading that is kept. */
    since: Timestamp;
}

/** The average and the highest value of an hour. */
type HourOf = [average: number, highest: number] | null;

/** The 7 days of readings that are kept, by the hour. */
export interface MetricsWeek {
    from: Timestamp;
    at: Timestamp;
    since: Timestamp | null;
    /** `null` when the server gave no reading in that hour. */
    hours: Array<{
        cpu_percent: HourOf;
        load_1m: HourOf;
        disk_used_percent: HourOf;
        mem_used_percent: HourOf;
    } | null>;
}

/** How fast a site answered its health checks, in equal steps of time. */
export interface SiteAnswerTimes {
    from: Timestamp;
    at: Timestamp;
    /** Seconds in one step. */
    every: number;
    /** The first hour with checks. */
    since: Timestamp | null;
    /** Oldest first. The times are in ms, of the checks that passed; `slowest` needs enough of them. */
    steps: Array<{ checks: number; failed: number; typical?: number; slowest?: number }>;
    /** The deploys of one step together: the newest, how many, and whether one went back. */
    deploys: Array<{ at: Timestamp; sha: string | null; count: number; went_back: boolean }>;
}
