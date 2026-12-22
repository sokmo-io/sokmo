import type { Backup, BackupNight, BackupSite, NightState, TeamNights } from '@/types/models';

import { formatNumber, plural } from './format';
import type { Tone } from './status';

export const nightWords: Record<NightState, { label: string; tone: Tone }> = {
    saved: { label: 'saved', tone: 'ok' },
    tested: { label: 'saved and tested', tone: 'ok' },
    failed: { label: 'failed', tone: 'bad' },
    missed: { label: 'missed', tone: 'warn' },
    running: { label: 'running', tone: 'info' },
    due: { label: 'to come', tone: 'neutral' },
    unknown: { label: 'not known', tone: 'neutral' },
};

/** The order of a legend: what wants a look comes first. */
export const nightStates: NightState[] = ['failed', 'missed', 'running', 'saved', 'tested', 'due', 'unknown'];

const codes: Record<string, NightState> = {
    s: 'saved',
    t: 'tested',
    f: 'failed',
    m: 'missed',
    r: 'running',
    d: 'due',
    u: 'unknown',
};

export const nightsOf = (site: BackupSite): NightState[] =>
    Array.from(site.nights ?? '', (code) => codes[code] ?? 'unknown');

export const covered = (state: NightState | undefined) => state === 'saved' || state === 'tested';
const happened = (state: NightState) => state !== 'unknown' && state !== 'due';

/** Fewer than this are a number, not a picture. */
export const FEW_NIGHTS = 3;
export const enoughNights = (states: NightState[]) => states.filter(happened).length >= FEW_NIGHTS;

/** The place of the newest night whose copy should be there by now, or -1. */
export function lastNight(states: NightState[]): number {
    for (let index = states.length - 1; index >= 0; index -= 1) {
        if (states[index] !== 'due' && states[index] !== 'running') return index;
    }
    return -1;
}

/** How many of the newest nights in a row have no copy. */
export function nightsWithout(states: NightState[]): number {
    let count = 0;
    for (let index = lastNight(states); index >= 0 && ['failed', 'missed'].includes(states[index]); index -= 1) {
        count += 1;
    }
    return count;
}

/** What more there is to say about a night than its state. */
export function nightNote(night: BackupNight): string | null {
    if (night.copies > 0 && night.failed > 0) return `${plural(night.failed, 'other try', 'other tries')} failed`;
    if (night.copies > 1) return `${plural(night.copies, 'copy', 'copies')}, this is the newest`;
    if (night.failed > 1) return `${formatNumber(night.failed)} tries. ${night.reason ?? ''}`.trim();
    return night.reason ?? (night.state === 'missed' ? 'The schedule was on, but no copy was made.' : null);
}

/** The good copies up to this one, oldest first. */
export function sizesUpTo(backup: Backup, all: Backup[], most: number): Backup[] {
    const good = all
        .filter((other) => other.site_id === backup.site_id && other.status === 'succeeded' && other.bytes !== null)
        .filter((other) => other.created_at <= backup.created_at)
        .sort((a, b) => a.created_at.localeCompare(b.created_at));
    return good.slice(-most);
}

/** "2.1 times the one before", "about the same as the one before". */
export function sizeChange(now: number, before: number): string {
    const ratio = before > 0 ? now / before : 1;
    if (ratio >= 1.95) return `${formatNumber(ratio, 1)} times the size of the one before`;
    const percent = Math.round(Math.abs(ratio - 1) * 100);
    if (percent < 2) return 'about the same size as the one before';
    return `${formatNumber(percent)}% ${ratio > 1 ? 'larger' : 'smaller'} than the one before`;
}

export type CauseKey = 'agent' | 'failed' | 'missed' | 'unplanned' | 'first';

export interface Cause {
    key: string;
    kind: CauseKey;
    /** Why, in the words of the server, when it said anything. */
    reason: string | null;
    sites: BackupSite[];
}

const causeOrder: CauseKey[] = ['agent', 'failed', 'missed', 'unplanned', 'first'];

/** The sites without a copy from last night, together with others that have the same cause. */
export function causesOf(sites: BackupSite[], nights: TeamNights): Cause[] {
    const causes = new Map<string, Cause>();
    for (const site of sites) {
        const states = nightsOf(site);
        const last = lastNight(states);
        if (covered(states[last])) continue;
        const reason = reasonOf(site, last, nights);
        const kind: CauseKey = site.needs_agent
            ? 'agent'
            : site.every === 'off'
              ? 'unplanned'
              : states[last] === 'failed'
                ? 'failed'
                : states[last] === 'missed'
                  ? 'missed'
                  : 'first';
        const key = kind === 'failed' || kind === 'missed' ? `${kind}:${reason ?? ''}` : kind;
        const cause = causes.get(key) ?? { key, kind, reason: kind === 'agent' ? null : reason, sites: [] };
        cause.sites.push(site);
        causes.set(key, cause);
    }
    return [...causes.values()].sort(
        (a, b) => causeOrder.indexOf(a.kind) - causeOrder.indexOf(b.kind) || b.sites.length - a.sites.length,
    );
}

export function reasonOf(site: BackupSite, night: number, nights: TeamNights): string | null {
    const found = site.night_reasons?.find(([index]) => index === night);
    return found ? (nights.reasons[found[1]] ?? null) : null;
}

/** The worst of many states, for one mark that stands for several sites. */
export function worst(states: NightState[]): NightState {
    for (const state of ['failed', 'missed', 'running', 'saved', 'tested', 'due'] as const) {
        if (states.includes(state)) return state;
    }
    return 'unknown';
}
