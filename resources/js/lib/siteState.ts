import type { SiteUnit } from '@/types/models';

import { SLOW_MS, type Tone } from './status';

/** `failed` is a site that works, on an older release: its last deploy failed. */
export type SiteCellState = 'ok' | 'warn' | 'failed' | 'bad' | 'info' | 'unchecked' | 'unknown' | 'off';

/** The one state a site is shown and counted in, the worst that is true. */
export function siteCellState(site: Pick<SiteUnit, 'status' | 'response_ms' | 'deploy_failed'>): SiteCellState {
    if (site.status === 'down') return 'bad';
    if (site.status === 'deploying') return 'info';
    if (site.status === 'up' && typeof site.response_ms === 'number' && site.response_ms >= SLOW_MS) return 'warn';
    if (site.deploy_failed) return 'failed';
    if (site.status === 'unchecked' || site.status === 'unknown') return site.status;
    return site.status === 'waiting' ? 'off' : 'ok';
}

const order: SiteCellState[] = ['bad', 'warn', 'failed', 'info', 'unchecked', 'unknown', 'off', 'ok'];

/** Problems first: down, slow, a failed deploy, then what is under way, and what works last. */
export const siteRank = (site: SiteUnit) => order.indexOf(siteCellState(site));

export const cellLabel: Record<SiteCellState, string> = {
    ok: 'Healthy',
    warn: 'Slow',
    failed: 'Deploy failed',
    info: 'Deploying',
    bad: 'Down',
    unchecked: 'Not checked',
    unknown: 'Unknown',
    off: 'No data',
};

/** The tone of each cell state, for dots and words beside a cell. */
export const cellTone = {
    ok: 'ok',
    warn: 'warn',
    failed: 'warn',
    info: 'info',
    bad: 'bad',
    unchecked: 'neutral',
    unknown: 'neutral',
    off: 'neutral',
} satisfies Record<SiteCellState, Tone>;

/** Every site is in one part of the bar, so a bar that is green all the way means that all of them work. */
export const siteSegments = (states: SiteCellState[]) =>
    (['bad', 'warn', 'failed', 'info', 'ok', 'unchecked', 'unknown', 'off'] as const).map((state) => ({
        key: state,
        label: cellLabel[state],
        value: states.filter((one) => one === state).length,
        tone: cellTone[state] === 'neutral' ? ('off' as const) : cellTone[state],
    }));
