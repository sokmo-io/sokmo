/* What was new in a deploy that went live, in words. */

import { formatDuration, formatList, formatNumber, formatSpan, plural } from '@/lib/format';
import type { DeployChanges, DeploymentStep, GoingBack, HealthSide } from '@/types/models';

import type { IconName } from './status';

/** GitHub sends at most this many commits. */
const LISTED = 250;

export const people = (changes: Pick<DeployChanges, 'commits'>) =>
    new Set(changes.commits.map((commit) => commit.author).filter(Boolean)).size;

/** "6 commits by 2 people", "2,047 commits, the newest 250 are here". */
export function commitsTitle(changes: DeployChanges): string {
    const count = plural(changes.total, 'commit');
    if (changes.total > changes.commits.length) return `${count}, the newest ${changes.commits.length} are here`;
    const authors = people(changes);
    return authors > 1 ? `${count} by ${authors} people` : count;
}

/** Why there is no list of commits. `null` when there is one. */
export const noList: Record<DeployChanges['source'], { title: string; why: string; chip: string } | null> = {
    listed: null,
    pending: {
        title: 'The commits are on their way',
        why: 'Sokmo asks GitHub for them now. It takes a few seconds.',
        chip: 'Asking GitHub',
    },
    unknown: {
        title: 'There is no list of commits',
        why: 'This deploy is from before Sokmo kept one.',
        chip: 'No list of commits',
    },
    first: {
        title: 'The first deploy of this site',
        why: 'Nothing was live before it, so everything is new.',
        chip: 'Everything is new',
    },
    unsure: {
        title: 'There is no list of commits',
        why: 'Sokmo was not sure which release was live before this deploy.',
        chip: 'No list of commits',
    },
    same: {
        title: 'The same commit as before',
        why: 'It was deployed again, so no code is new.',
        chip: 'The same commit',
    },
    rollback: {
        title: 'An older release came back',
        why: 'This was a roll back, so no code is new.',
        chip: 'Roll back',
    },
    older: {
        title: 'An older commit than before',
        why: 'The release before it was newer, so no commits are new.',
        chip: 'An older commit',
    },
    rewritten: {
        title: 'There is no list of commits',
        why: 'The commit that was live before is not in the history of this one. That happens when a branch is rewritten, or when another branch is deployed.',
        chip: 'Another history',
    },
    not_github: {
        title: 'There is no list of commits',
        why: 'This release did not come through a GitHub App, so Sokmo cannot ask for its commits.',
        chip: 'No list of commits',
    },
    not_found: {
        title: 'There is no list of commits',
        why: 'GitHub does not have both commits in this repository any more.',
        chip: 'No list of commits',
    },
    missing: {
        title: 'The list of commits is missing',
        why: 'GitHub did not answer when Sokmo asked for it. The deploy itself went well.',
        chip: 'No list of commits',
    },
};

const phpTitle = (count: number) => (count > 1 ? `${count} changes of PHP` : 'PHP changed');

/** The marks on the line between the two releases. */
export function pathChips(changes: DeployChanges): Array<{ icon: IconName; text: string }> {
    const missing = noList[changes.source];
    const keys = changes.keys.length + changes.more_keys;
    const chips: Array<{ icon: IconName; text: string } | false> = [
        missing
            ? { icon: changes.source === 'rollback' ? 'rollback' : 'git-branch', text: missing.chip }
            : { icon: 'git-branch', text: plural(changes.total, 'commit') },
        changes.migrations.count > 0 && { icon: 'database', text: plural(changes.migrations.count, 'migration') },
        keys > 0 && { icon: 'env', text: plural(keys, 'key') },
        changes.php.length > 0 && { icon: 'php', text: phpTitle(changes.php.length) },
    ];
    return chips.filter((chip) => chip !== false);
}

/** "6 commits and 1 migration went live. 2 environment keys changed since the release before." */
export function togetherSentence(changes: DeployChanges): string {
    const missing = noList[changes.source];
    const keys = changes.keys.length + changes.more_keys;
    const went = [
        changes.source === 'listed' && plural(changes.total, 'commit'),
        changes.migrations.count > 0 && plural(changes.migrations.count, 'migration'),
    ].filter((part) => part !== false);
    const since = [keys > 0 && plural(keys, 'environment key'), changes.php.length > 0 && 'PHP'].filter(
        (part) => part !== false,
    );
    return [
        missing && changes.source !== 'listed' && `${missing.title}.`,
        went.length > 0 && `${formatList(went)} went live with it.`,
        since.length > 0 && `${formatList(since)} changed since the release before.`,
    ]
        .filter(Boolean)
        .join(' ');
}

/** What did not change, so an empty place is not a question. */
export function unchanged(changes: DeployChanges): string | null {
    const nothing = [
        changes.migrations.count === 0 && 'no migration ran',
        changes.source !== 'unknown' &&
            changes.source !== 'pending' &&
            changes.source !== 'first' &&
            changes.keys.length === 0 &&
            'no environment key changed',
    ].filter((part) => part !== false);
    if (nothing.length === 0) return null;
    const text = formatList(nothing);
    return `${text[0].toUpperCase()}${text.slice(1)}.`;
}

export interface LiveNews {
    tone: 'ok' | 'bad' | 'warn' | 'quiet';
    title: string;
}

/** The one sentence of the page: how long it is live, and whether the site is as well as before. */
export function liveNews(changes: DeployChanges, now: number, down: boolean, unknown = false): LiveNews {
    const from = changes.live_from ? Date.parse(changes.live_from) : NaN;
    const span = (until: number) => (Number.isFinite(from) ? formatSpan(Math.max(0, until - from)) : null);
    if (unknown && !changes.live_until) {
        return { tone: 'quiet', title: 'Sokmo does not know which release is live now.' };
    }
    if (!changes.live) {
        const long = changes.live_until ? span(Date.parse(changes.live_until)) : null;
        return { tone: 'quiet', title: long ? `It was live for ${long}.` : 'It is not live any more.' };
    }
    const long = span(now);
    const live = long ? `Live for ${long}` : 'Live now';
    if (down) return { tone: 'bad', title: `${live}, and the site is down now.` };
    switch (changes.health?.verdict) {
        case 'same':
            return { tone: 'ok', title: `${live}, and as healthy as before.` };
        case 'slower':
            return { tone: 'quiet', title: `${live}. The site answers slower than before.` };
        case 'failing':
            return { tone: 'warn', title: `${live}. More checks fail than before.` };
        default:
            return { tone: 'ok', title: `${live}.` };
    }
}

/** "None before, none now", "None before, 3 of 47 now". */
export function failedChecks(before: HealthSide, now: HealthSide, live: boolean): string {
    const part = (side: HealthSide) =>
        side.failed === 0 ? 'none' : `${formatNumber(side.failed)} of ${formatNumber(side.checks)}`;
    const text = `${part(before)} before, ${part(now)} ${live ? 'now' : 'then'}`;
    return text[0].toUpperCase() + text.slice(1);
}

export const sideSpan = (side: HealthSide) => formatDuration(side.minutes * 60_000);

/** How many steps are named, and how much of the whole time a step needs for that. */
const NAMED = 4;
const SHARE = 0.08;

export interface StepLengths {
    /** The steps that ran, in their order. */
    ran: DeploymentStep[];
    /** The long ones, the longest first, and one that failed. */
    long: DeploymentStep[];
    short: DeploymentStep[];
    shortMs: number;
    /** What the whole deploy usually takes. `null` when a step has too few runs. */
    usual: number | null;
    /** Left out of a deploy that went well. The log says why. */
    skipped: DeploymentStep[];
}

/** A way back that nobody needed is no step that was left out. */
export const leftOut = (step: DeploymentStep) => step.status === 'skipped' && step.key !== 'rollback';

export function stepLengths(steps: DeploymentStep[]): StepLengths {
    const ran = steps.filter((step) => step.status !== 'skipped' && step.duration_ms != null);
    const ms = (step: DeploymentStep) => step.duration_ms ?? 0;
    const whole = ran.reduce((sum, step) => sum + ms(step), 0);
    const sorted = [...ran].sort((a, b) => ms(b) - ms(a));
    let long = sorted.filter((step, index) => step.status === 'failed' || (index < NAMED && ms(step) >= whole * SHARE));
    // One short step is as easy to name as to count.
    if (sorted.length - long.length === 1) long = sorted;
    const short = sorted.filter((step) => !long.includes(step));
    const usual = ran.every((step) => step.typical_duration_ms != null)
        ? ran.reduce((sum, step) => sum + (step.typical_duration_ms ?? 0), 0)
        : null;
    return {
        ran,
        long,
        short,
        shortMs: short.reduce((sum, step) => sum + ms(step), 0),
        usual: usual || null,
        skipped: steps.filter(leftOut),
    };
}

/** A step that took clearly longer than it usually does. Under 3 seconds more, nobody waits for it. */
export function slowerThanUsual(step: DeploymentStep): boolean {
    const usual = step.typical_duration_ms;
    return (
        usual != null && step.duration_ms != null && step.duration_ms > usual * 1.5 && step.duration_ms > usual + 3000
    );
}

/** What goes away with a rollback, and what stays as it is. */
export function goesAndStays(back: GoingBack): { goes: string; titles: string[]; stays: string[] } {
    const keys = back.keys.length + back.more_keys;
    const names = (list: string[], count: number) => (count <= 2 && list.length === count ? list.join(' and ') : null);
    // The date in front of a name says nothing here and takes half the line.
    const migrations = names(
        back.migrations.names.map((name) => name.replace(/^\d{4}_\d{2}_\d{2}_\d{6}_/, '')),
        back.migrations.count,
    );
    const named = names(back.keys, keys);
    return {
        goes:
            back.commits !== null
                ? plural(back.commits, 'commit')
                : back.deploys > 1
                  ? `The code of ${plural(back.deploys, 'deploy')}`
                  : 'The code of the release that is live',
        titles: back.commits !== null && back.commits <= LISTED ? back.titles : [],
        stays: [
            back.migrations.count > 0
                ? `${plural(back.migrations.count, 'migration')}${migrations ? `: ${migrations}` : ''}`
                : '',
            keys > 0 ? `${plural(keys, 'environment key')}${named ? `: ${named}` : ''}` : '',
            ...back.php.slice(0, 2),
        ].filter(Boolean),
    };
}

/**
 * Where the health and the steps stand, so that no card ends in an empty half: in a `column` beside a list
 * of about their height, else in a row under it (`stack`).
 */
export function changesLayout(changes: DeployChanges): 'column' | 'stack' {
    const rows = (count: number, height = 28) => (count > 5 ? 5 : count) * height;
    const groups = [
        changes.migrations.count > 0 ? rows(changes.migrations.names.length) : null,
        changes.keys.length > 0 ? rows(changes.keys.length) : null,
        changes.php.length > 0 ? rows(changes.php.length) : null,
        changes.source === 'listed' ? rows(changes.commits.length) : 20,
        changes.files && changes.files.total > 0 ? 40 : null,
    ].filter((height) => height !== null);
    const height = groups.reduce((sum, own) => sum + own + 57, 45);
    const [least, most] = changes.health ? [470, 660] : [240, 430];
    return height >= least && height <= most ? 'column' : 'stack';
}
