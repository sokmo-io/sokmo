import type { OyenMood } from '@/types/shared';
import type { ActorType, DeploymentStatus, ServerStatus, SiteStatus, StepStatus } from '@/types/models';

export type IconName =
    | 'agent'
    | 'audit'
    | 'backup'
    | 'badge-deploying'
    | 'badge-failed'
    | 'badge-rolledback'
    | 'badge-up'
    | 'database'
    | 'deploy'
    | 'env'
    | 'face-curious'
    | 'face-focused'
    | 'face-happy'
    | 'face-proud'
    | 'face-sad'
    | 'face-shocked'
    | 'face-sleepy'
    | 'face-smug'
    | 'firewall'
    | 'github'
    | 'health'
    | 'history'
    | 'home'
    | 'https'
    | 'logo-head'
    | 'logo-moon'
    | 'logo-server'
    | 'logs'
    | 'rollback'
    | 'server'
    | 'settings'
    | 'site'
    | 'ssh-key'
    | 'team'
    | 'toast-success'
    | 'toast-failed';

export function iconSrc(name: IconName): string {
    return `/images/oyen/icons/${name}.webp`;
}

export type SceneName =
    | '404'
    | 'agent'
    | 'all-up'
    | 'deploy-failed'
    | 'deploying'
    | 'empty-servers'
    | 'empty-sites'
    | 'provisioning'
    | 'rolled-back';

/** Each scene's file size, so the browser reserves its box before it loads. */
export const scenes: Record<SceneName, { width: number; height: number; alt: string }> = {
    '404': { width: 720, height: 720, alt: 'Oyen sitting innocently next to a network cable he knocked off a table' },
    agent: { width: 720, height: 419, alt: 'Oyen supervising a friendly robot next to a server' },
    'all-up': { width: 720, height: 364, alt: 'Oyen asleep on a stack of servers with green lights' },
    'deploy-failed': { width: 500, height: 720, alt: 'Oyen shocked, fur puffed, on a server with red lights' },
    deploying: { width: 720, height: 663, alt: 'Oyen typing on a laptop on top of a server while a package arrives' },
    'empty-servers': { width: 720, height: 643, alt: 'Oyen sitting hopefully in an empty cardboard box' },
    'empty-sites': { width: 720, height: 517, alt: 'Oyen holding an empty picture frame' },
    provisioning: { width: 720, height: 633, alt: 'Oyen in a hard hat building a server layer by layer' },
    'rolled-back': { width: 568, height: 720, alt: 'Oyen pressing a green rollback button with a smug face' },
};

export function sceneSrc(name: SceneName): string {
    return `/images/oyen/scenes/${name}.webp`;
}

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
    waiting: { label: 'Waiting for a deploy', tone: 'neutral', icon: 'face-curious' },
};

export const serverStatus: Record<ServerStatus, StatusLook> = {
    ready: { label: 'Ready', tone: 'ok', icon: 'badge-up' },
    provisioning: { label: 'Setting up', tone: 'warn', icon: 'badge-deploying' },
    failed: { label: 'Setup failed', tone: 'bad', icon: 'badge-failed' },
};

export const deploymentStatus: Record<DeploymentStatus, StatusLook> = {
    queued: { label: 'Queued', tone: 'neutral', icon: 'face-curious' },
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
    sokmo: 'logo-head',
};

export interface MoodLook {
    chip: string;
    chipTone: Tone;
    title: string;
    bubble: string;
    scene: SceneName;
    face: IconName;
}

export const moods: Record<OyenMood, MoodLook> = {
    sleepy: {
        chip: 'All good',
        chipTone: 'ok',
        title: 'Oyen is napping.',
        bubble: 'purrr…',
        scene: 'all-up',
        face: 'face-sleepy',
    },
    focused: {
        chip: 'Deploying',
        chipTone: 'warn',
        title: 'Oyen is on it.',
        bubble: 'on it, boss!',
        scene: 'deploying',
        face: 'face-focused',
    },
    shocked: {
        chip: 'Attention',
        chipTone: 'bad',
        title: 'Oyen spotted trouble!',
        bubble: 'MEOW?!',
        scene: 'deploy-failed',
        face: 'face-shocked',
    },
    smug: {
        chip: 'Rolled back',
        chipTone: 'done',
        title: 'Oyen rolled it back.',
        bubble: 'fixed it. you’re welcome.',
        scene: 'rolled-back',
        face: 'face-smug',
    },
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
    return look ?? { label: key ? key.replace(/_/g, ' ') : 'unknown', tone: 'neutral', icon: 'face-curious' };
}

/** The icon for an actor type, with a fallback for types this build does not know. */
export function actorIconFor(type: string | null | undefined): IconName {
    return (type && (actorIcon as Record<string, IconName | undefined>)[type]) || 'face-curious';
}

export const runtimeLabel: Record<string, string> = {
    rust: 'Rust',
    go: 'Go',
    php: 'PHP',
};
