import type { FleetOverall } from '@/types/shared';
import type { ActorType, DeploymentStatus, ServerStatus, SiteStatus, StepStatus } from '@/types/models';

export type IconName =
    | 'agent'
    | 'audit'
    | 'backup'
    | 'badge-deploying'
    | 'badge-failed'
    | 'badge-rolledback'
    | 'badge-up'
    | 'bell'
    | 'bell-off'
    | 'database'
    | 'deploy'
    | 'env'
    | 'firewall'
    | 'github'
    | 'health'
    | 'history'
    | 'home'
    | 'https'
    | 'logs'
    | 'pending'
    | 'rollback'
    | 'search'
    | 'server'
    | 'settings'
    | 'site'
    | 'ssh-key'
    | 'system'
    | 'team';

export type Tone = 'ok' | 'warn' | 'bad' | 'done' | 'neutral' | 'info';

/** Outlined label classes for a status tone, as Primer's Label (text passes 4.5:1 on the fill). */
export const toneClasses: Record<Tone, string> = {
    ok: 'border-success-line bg-success-muted text-success-fg',
    warn: 'border-attention-line bg-attention-muted text-attention-fg',
    bad: 'border-danger-line bg-danger-muted text-danger-fg',
    done: 'border-done-line bg-done-muted text-done-fg',
    neutral: 'border-line bg-transparent text-fg-muted',
    info: 'border-accent-line bg-accent-muted text-accent-fg',
};

/** Filled classes for a tone, as Primer's StateLabel (white text on the emphasis colour). */
export const toneFilled: Record<Tone, string> = {
    ok: 'bg-success-emphasis text-fg-on-emphasis',
    warn: 'bg-attention-emphasis text-fg-on-emphasis',
    bad: 'bg-danger-emphasis text-fg-on-emphasis',
    done: 'bg-done-emphasis text-fg-on-emphasis',
    neutral: 'bg-neutral-emphasis text-fg-on-emphasis',
    info: 'bg-accent text-fg-on-emphasis',
};

/** Just the text colour for a tone, for icons and inline status words. */
export const toneText: Record<Tone, string> = {
    ok: 'text-success-fg',
    warn: 'text-attention-fg',
    bad: 'text-danger-fg',
    done: 'text-done-fg',
    neutral: 'text-fg-muted',
    info: 'text-accent-fg',
};

/** A solid dot colour for a tone. */
export const toneDot: Record<Tone, string> = {
    ok: 'bg-success-emphasis',
    warn: 'bg-attention-emphasis',
    bad: 'bg-danger-emphasis',
    done: 'bg-done-emphasis',
    neutral: 'bg-fg-subtle',
    info: 'bg-accent',
};

export interface StatusLook {
    label: string;
    tone: Tone;
    icon: IconName;
}

export const siteStatus: Record<SiteStatus, StatusLook> = {
    up: { label: 'Up', tone: 'ok', icon: 'badge-up' },
    deploying: { label: 'Deploying', tone: 'warn', icon: 'badge-deploying' },
    down: { label: 'Down', tone: 'bad', icon: 'badge-failed' },
    waiting: { label: 'Waiting for a deploy', tone: 'neutral', icon: 'pending' },
};

export const serverStatus: Record<ServerStatus, StatusLook> = {
    ready: { label: 'Ready', tone: 'ok', icon: 'badge-up' },
    provisioning: { label: 'Setting up', tone: 'warn', icon: 'badge-deploying' },
    failed: { label: 'Setup failed', tone: 'bad', icon: 'badge-failed' },
};

export const deploymentStatus: Record<DeploymentStatus, StatusLook> = {
    queued: { label: 'Queued', tone: 'neutral', icon: 'pending' },
    running: { label: 'Deploying', tone: 'warn', icon: 'badge-deploying' },
    succeeded: { label: 'Shipped', tone: 'ok', icon: 'badge-up' },
    failed: { label: 'Failed', tone: 'bad', icon: 'badge-failed' },
    rolled_back: { label: 'Rolled back', tone: 'done', icon: 'badge-rolledback' },
};

export const stepStatusLabel: Record<StepStatus, string> = {
    pending: 'not started',
    running: 'running',
    ok: 'done',
    failed: 'failed',
    skipped: 'skipped',
};

export const actorIcon: Record<ActorType, IconName> = {
    user: 'team',
    agent: 'agent',
    github: 'github',
    sokmo: 'system',
};

export interface FleetLook {
    /** The short state label, as Primer's StateLabel. */
    label: string;
    tone: Tone;
    icon: IconName;
    /** The overview headline. */
    title: string;
}

export const fleetLooks: Record<FleetOverall, FleetLook> = {
    ok: { label: 'Operational', tone: 'ok', icon: 'badge-up', title: 'All systems operational' },
    deploying: { label: 'Deploying', tone: 'warn', icon: 'badge-deploying', title: 'Deploy in progress' },
    failing: { label: 'Degraded', tone: 'bad', icon: 'badge-failed', title: 'Needs attention' },
    recovered: { label: 'Rolled back', tone: 'done', icon: 'badge-rolledback', title: 'Recovered by a rollback' },
};

export const provisionLabels = [
    'Connect over SSH',
    'Install packages',
    'Create the sokmo user',
    'Allow SSH keys only',
    'Install PostgreSQL 17',
    'Set up the firewall',
    'Install Caddy',
] as const;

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
