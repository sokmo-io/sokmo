import type {
    BackupCoverage,
    DeploymentRow,
    DeploymentStep,
    BackupStatus,
    RestoreStatus,
    ActorType,
    DeploymentStatus,
    DeploymentTrigger,
    ServerStatus,
    SiteStatus,
    StepStatus,
} from '@/types/models';

export type IconName =
    | 'agent'
    | 'alert'
    | 'arrow-left'
    | 'audit'
    | 'backup'
    | 'badge-deploying'
    | 'badge-failed'
    | 'badge-rolledback'
    | 'badge-up'
    | 'bell'
    | 'bell-off'
    | 'bolt'
    | 'book'
    | 'bot'
    | 'certificate'
    | 'clock'
    | 'command'
    | 'cpu'
    | 'database'
    | 'deploy'
    | 'diary'
    | 'disk'
    | 'domain'
    | 'env'
    | 'environment'
    | 'filter'
    | 'firewall'
    | 'folder'
    | 'gauge'
    | 'git-branch'
    | 'github'
    | 'grid'
    | 'health'
    | 'help'
    | 'history'
    | 'home'
    | 'https'
    | 'layers'
    | 'link'
    | 'logs'
    | 'mcp'
    | 'memory'
    | 'more'
    | 'network'
    | 'overview'
    | 'palette'
    | 'pause'
    | 'pending'
    | 'php'
    | 'redis'
    | 'price'
    | 'refresh'
    | 'build'
    | 'package'
    | 'release'
    | 'restart'
    | 'rocket'
    | 'rollback'
    | 'scheduler'
    | 'search'
    | 'security'
    | 'server'
    | 'settings'
    | 'sidebar'
    | 'site'
    | 'sokmo'
    | 'sort'
    | 'ssh-key'
    | 'system'
    | 'team'
    | 'terminal'
    | 'token'
    | 'user'
    | 'variables'
    | 'warning'
    | 'worker';

export type Tone = 'ok' | 'warn' | 'bad' | 'done' | 'neutral' | 'info';

/** Outlined label classes for a status tone, as Primer's Label (text passes 4.5:1 on the fill). */
export const toneClasses: Record<Tone, string> = {
    ok: 'border-success-line bg-success-muted text-success-fg',
    warn: 'border-attention-line bg-attention-muted text-attention-fg',
    bad: 'border-danger-line bg-danger-muted text-danger-fg',
    done: 'border-done-line bg-done-muted text-done-fg',
    neutral: 'border-line bg-transparent text-fg-muted',
    info: 'border-info-line bg-info-muted text-info-fg',
};

/** Filled classes for a tone, as Primer's StateLabel (white text on the emphasis colour). */
export const toneFilled: Record<Tone, string> = {
    ok: 'bg-success-emphasis text-fg-on-emphasis',
    warn: 'bg-attention-emphasis text-fg-on-emphasis',
    bad: 'bg-danger-emphasis text-fg-on-emphasis',
    done: 'bg-done-emphasis text-fg-on-emphasis',
    neutral: 'bg-neutral-emphasis text-fg-on-emphasis',
    info: 'bg-info-emphasis text-fg-on-emphasis',
};

/** Just the text colour for a tone, for icons and inline status words. */
export const toneText: Record<Tone, string> = {
    ok: 'text-success-fg',
    warn: 'text-attention-fg',
    bad: 'text-danger-fg',
    done: 'text-done-fg',
    neutral: 'text-fg-muted',
    info: 'text-info-fg',
};

/** A solid dot colour for a tone. */
export const toneDot: Record<Tone, string> = {
    ok: 'bg-success-emphasis',
    warn: 'bg-attention-emphasis',
    bad: 'bg-danger-emphasis',
    done: 'bg-done-emphasis',
    neutral: 'bg-fg-subtle',
    info: 'bg-info-emphasis',
};

export interface StatusLook {
    label: string;
    tone: Tone;
    icon: IconName;
}

/*
 * The status vocabulary. Every state maps to one tone, and every tone to one
 * glyph (StatusMark): healthy ● muted green, moving ◐ blue (turns while
 * live), failing ◆ red, rolled back or slow (split disc) amber, finished
 * (split disc) graphite, idle ○ subtle.
 * Each table below gives the one word an entity's state is called by,
 * everywhere it appears: lists, headers, ⌘K, the sidebar.
 */

export const siteStatus: Record<SiteStatus, StatusLook> = {
    up: { label: 'Up', tone: 'ok', icon: 'badge-up' },
    deploying: { label: 'Deploying', tone: 'info', icon: 'badge-deploying' },
    down: { label: 'Down', tone: 'bad', icon: 'badge-failed' },
    waiting: { label: 'Waiting', tone: 'neutral', icon: 'pending' },
    unchecked: { label: 'Not checked', tone: 'neutral', icon: 'clock' },
    unknown: { label: 'Unknown', tone: 'neutral', icon: 'pending' },
};

export const serverStatus: Record<ServerStatus, StatusLook> = {
    unknown: { label: 'Unknown', tone: 'neutral', icon: 'pending' },
    waiting: { label: 'Waiting for setup', tone: 'neutral', icon: 'ssh-key' },
    ready: { label: 'Ready', tone: 'ok', icon: 'badge-up' },
    provisioning: { label: 'Setting up', tone: 'info', icon: 'badge-deploying' },
    failed: { label: 'Setup failed', tone: 'bad', icon: 'badge-failed' },
};

export const deploymentStatus: Record<DeploymentStatus, StatusLook> = {
    queued: { label: 'Queued', tone: 'neutral', icon: 'pending' },
    running: { label: 'Deploying', tone: 'info', icon: 'badge-deploying' },
    succeeded: { label: 'Shipped', tone: 'ok', icon: 'badge-up' },
    failed: { label: 'Failed', tone: 'bad', icon: 'badge-failed' },
    rolled_back: { label: 'Rolled back', tone: 'warn', icon: 'badge-rolledback' },
    unknown: { label: 'Unknown', tone: 'neutral', icon: 'pending' },
};

export const backupStatus: Record<BackupStatus, StatusLook> = {
    queued: { label: 'Waiting', tone: 'neutral', icon: 'pending' },
    running: { label: 'Backing up', tone: 'info', icon: 'badge-deploying' },
    succeeded: { label: 'Saved', tone: 'ok', icon: 'badge-up' },
    failed: { label: 'Failed', tone: 'bad', icon: 'badge-failed' },
    stopped: { label: 'Stopped', tone: 'neutral', icon: 'pause' },
    expired: { label: 'Deleting', tone: 'neutral', icon: 'pending' },
    unknown: { label: 'Unknown', tone: 'neutral', icon: 'pending' },
};

export const restoreStatus: Record<RestoreStatus, StatusLook> = {
    queued: { label: 'Waiting', tone: 'neutral', icon: 'pending' },
    restoring: { label: 'Restoring', tone: 'info', icon: 'badge-deploying' },
    ready: { label: 'Ready to switch', tone: 'ok', icon: 'badge-up' },
    switching: { label: 'Switching', tone: 'info', icon: 'badge-deploying' },
    live: { label: 'In use', tone: 'ok', icon: 'badge-up' },
    returning: { label: 'Going back', tone: 'info', icon: 'badge-deploying' },
    removing: { label: 'Removing', tone: 'info', icon: 'badge-deploying' },
    removed: { label: 'Removed', tone: 'neutral', icon: 'pending' },
    failed: { label: 'Failed', tone: 'bad', icon: 'badge-failed' },
    stopped: { label: 'Stopped', tone: 'neutral', icon: 'pause' },
};

/** A problem has two kinds: `failing` tells them apart. */
export const coverageLabel = (state: BackupCoverage, failing: boolean) =>
    failing ? 'Backups fail' : backupCoverage[state].label;

export const backupCoverage: Record<BackupCoverage, StatusLook> = {
    problem: { label: 'No recent backup', tone: 'bad', icon: 'badge-failed' },
    unplanned: { label: 'No schedule', tone: 'warn', icon: 'pause' },
    pending: { label: 'First one to come', tone: 'neutral', icon: 'pending' },
    good: { label: 'Backed up', tone: 'ok', icon: 'badge-up' },
};

/** One with an unknown status counts until it has ended. */
export const underWay = ({ status, finished_at }: { status: DeploymentStatus; finished_at?: string | null }) =>
    status === 'queued' || status === 'running' || (status === 'unknown' && !finished_at);

/** Its release worked and went live, also when visitors did not reach it. */
export const wentLive = ({ status, cause }: Pick<DeploymentRow, 'status' | 'cause'>) =>
    status === 'succeeded' || cause === 'domain';

/**
 * A deployment's look. A rollback that brought back a release whose check fails too is not a
 * calm amber "Rolled back": the site is still down, so it says so in red.
 */
export function deploymentLook(deployment: {
    status: DeploymentStatus;
    restored_healthy?: boolean | null;
    build_stopped?: boolean;
}): StatusLook {
    if (deployment.build_stopped) return { label: 'Stopped', tone: 'neutral', icon: 'pause' };
    if (deployment.restored_healthy === false) {
        return { label: 'Rolled back · still down', tone: 'bad', icon: 'badge-failed' };
    }
    return lookFor(deploymentStatus, deployment.status);
}

const triggerLabel: Record<DeploymentTrigger, string> = {
    push: 'push',
    manual: 'by hand',
    mcp: 'over MCP',
    unknown: '',
};

/** Who or what started a deploy, in words. */
export function byWhom(trigger: DeploymentTrigger, actor: string): string {
    const label = triggerLabel[trigger];
    return label ? `${actor}, ${label}` : actor;
}

/** A systemd unit's state, from `systemctl is-active`. */
export const processStatus: Record<string, StatusLook> = {
    unknown: { label: 'Unknown', tone: 'neutral', icon: 'pending' },
    active: { label: 'Running', tone: 'ok', icon: 'badge-up' },
    running: { label: 'Running', tone: 'ok', icon: 'badge-up' },
    activating: { label: 'Starting', tone: 'info', icon: 'badge-deploying' },
    reloading: { label: 'Reloading', tone: 'info', icon: 'badge-deploying' },
    deactivating: { label: 'Stopping', tone: 'info', icon: 'badge-deploying' },
    failed: { label: 'Failed', tone: 'bad', icon: 'badge-failed' },
    inactive: { label: 'Stopped', tone: 'neutral', icon: 'pending' },
};

export const stepStatusLabel: Record<StepStatus, string> = {
    pending: 'not started',
    running: 'running',
    ok: 'done',
    failed: 'failed',
    skipped: 'skipped',
    unknown: 'unknown',
};

export const actorIcon: Record<ActorType, IconName> = {
    user: 'team',
    agent: 'agent',
    github: 'github',
    sokmo: 'system',
};

export const provisionLabels = [
    'Connect over SSH',
    'Install packages',
    'Create the sokmo user',
    'Allow SSH keys only',
    'Install PostgreSQL',
    'Set up the firewall',
    'Install the web server',
    'Switch to the Sokmo agent',
] as const;

const localSetupLabels = ['Check this server', 'Install the agent', 'Sign in'] as const;

/** The steps of a server's setup. The panel's own server needs only three. */
export const setupLabels = (server: { runs_panel?: boolean }): readonly string[] =>
    server.runs_panel ? localSetupLabels : provisionLabels;

/**
 * Looks a status up in one of the tables above. A value the backend adds
 * later (or a typo) gets a neutral look instead of crashing the page.
 */
export function lookFor<K extends string>(table: Record<K, StatusLook>, key: string | null | undefined): StatusLook {
    const look = key ? (table as Record<string, StatusLook | undefined>)[key] : undefined;
    return look ?? { label: key ? key.replace(/_/g, ' ') : 'unknown', tone: 'neutral', icon: 'pending' };
}

/** The icon for an actor type, with a fallback for types this build does not know. */
export function actorIconFor(type: string | null | undefined): IconName {
    return (type && (actorIcon as Record<string, IconName | undefined>)[type]) || 'pending';
}

export const runtimeLabel: Record<string, string> = {
    rust: 'Rust',
    go: 'Go',
    php: 'PHP',
};

/** A backend note that starts with a runtime ("rust · b7e21d0") gets the runtime's proper name ("Rust · b7e21d0"). */
export function tidyNote(note: string): string {
    return note.replace(/^(rust|go|php)\b/, (runtime) => runtimeLabel[runtime] ?? runtime);
}

const stepNames: Record<string, string> = {
    build_code: 'Code',
    build_packages: 'Packages',
    build_prepare: 'Prepare',
    build_node: 'JavaScript',
    build_frontend: 'Frontend',
    build_pack: 'Pack',
    download: 'Download',
    link_shared: 'Link',
    migrate: 'Migrate',
    before_live: 'Before live',
    try_release: 'Trial',
    switch: 'Switch',
    restart: 'Restart',
    schedule_interrupt: 'Scheduler',
    health_check: 'Health check',
    after_live: 'After live',
    rollback: 'Rollback',
};

/** The short name of a step, the same in the track and in every sentence. */
export const stepName = (step: Pick<DeploymentStep, 'key' | 'label'>) => stepNames[step.key ?? ''] ?? step.label;

/** A site answering slower than this is "slow" (amber). */
export const SLOW_MS = 500;
