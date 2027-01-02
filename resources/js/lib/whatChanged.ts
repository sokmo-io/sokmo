/* What changed before a site went down: where each change leads, how long before it was, and the strip above the list. */

import type { BarDatum } from '@/components/charts';
import { formatDuration, formatLatency, formatTime, plural } from '@/lib/format';
import { median, passed } from '@/lib/health';
import type { HealthCheck, SiteAnswerTimes, SiteChange, WhatChanged } from '@/types/models';

import { tabHref } from './serverParts';
import { siteTabHref } from './siteParts';
import type { IconName } from './status';

/** So near that the banner names it, as the alert does. */
const NEAR_MINUTES = 30;

export const changeIcon: Record<SiteChange['kind'], IconName> = {
    deploy: 'release',
    rollback: 'rollback',
    environment: 'env',
    php: 'php',
    domain: 'domain',
    settings: 'settings',
    database: 'database',
    restart: 'restart',
    backup: 'backup',
    server: 'server',
    packages: 'package',
};

const tabs = {
    environment: 'environment',
    php: 'php',
    domain: 'settings',
    settings: 'settings',
    database: 'database',
    restart: 'logs',
    backup: 'backups',
} as const;

export function changeHref(siteId: string, change: SiteChange): string | null {
    switch (change.kind) {
        case 'deploy':
        case 'rollback':
            return change.deployment ? `/deployments/${change.deployment}` : null;
        case 'server':
            return change.server ? `/servers/${change.server}` : null;
        case 'packages':
            return change.server ? tabHref(change.server, 'updates') : null;
        default:
            return siteTabHref(siteId, tabs[change.kind]);
    }
}

const minutesBefore = (change: SiteChange, since: string) =>
    Math.max(0, Math.round((Date.parse(since) - Date.parse(change.at)) / 60_000));

/** "1 min before", "3 h 20 min before". */
export function beforeIt(change: SiteChange, since: string): string {
    const minutes = minutesBefore(change, since);
    return minutes === 0 ? 'Just before' : `${formatDuration(minutes * 60_000)} before`;
}

export function nearestChange(changed?: WhatChanged | null): SiteChange | null {
    const [first] = changed?.changes ?? [];
    return changed && first && minutesBefore(first, changed.since) <= NEAR_MINUTES ? first : null;
}

/** "1 minute before that: DB_PASSWORD was changed." */
export function changeSentence(change: SiteChange, since: string): string {
    const minutes = minutesBefore(change, since);
    return `${minutes === 0 ? 'Just before that' : `${plural(minutes, 'minute')} before that`}: ${change.what}.`;
}

/** Who did it and what else is known, in one line. */
export function changeDetail(change: SiteChange): string {
    const by = change.by && `${change.by}${change.agent ? ', an AI agent' : ''}`;
    const good =
        change.good_minutes !== null && `The site answered well for ${plural(change.good_minutes, 'minute')} after it.`;
    const rest = [change.note, good].filter(Boolean).join(' ');
    return [by, rest].filter(Boolean).join('. ');
}

export interface ChangeStrip {
    bars: BarDatum[];
    marks: Array<{ change: SiteChange; /** 0 to 1, from the left. */ at: number }>;
    range: string;
    /** The time of the first and the last bar. */
    ends: [string, string];
}

const HOUR = 3_600_000;

/** One very slow answer must not press all the others flat, so a bar ends at four usual ones. */
const highest = (times: number[]) => 4 * (median(times) ?? 0) || Infinity;

/**
 * The checks around the moment it went down. Sokmo keeps each check of the last hour and one number for every hour
 * before, so a site that is down for longer shows hours. After most of a day there is nothing left to compare.
 */
export function changeStrip(changed: WhatChanged, pulse: HealthCheck[], day: SiteAnswerTimes): ChangeStrip | null {
    const since = Date.parse(changed.since);
    const place = (find: (at: number) => number) =>
        changed.changes.flatMap((change) => {
            const at = find(Date.parse(change.at));
            return at < 0 ? [] : [{ change, at: Math.min(at, 1) }];
        });
    const times = pulse.map((check) => Date.parse(check.checked_at));
    const top = highest(pulse.flatMap((check) => (passed(check) ? (check.response_ms ?? []) : [])));
    if (pulse.some((check, i) => times[i] < since && passed(check))) {
        return {
            range: 'last hour',
            ends: [pulse[0].checked_at, pulse[pulse.length - 1].checked_at],
            marks: place((at) => {
                if (at < times[0]) return -1;
                const next = times.findIndex((time) => time >= at);
                return next < 0 ? 1 : next / times.length;
            }),
            bars: pulse.map((check) => ({
                id: check.checked_at,
                label: String(check.status_code),
                detail: `${check.status_code || 'No answer'} · ${formatTime(check.checked_at)}`,
                fullHeight: !passed(check),
                parts: [
                    {
                        value: Math.min(check.response_ms ?? 0, top),
                        tone: passed(check) ? 'ok' : 'bad',
                        name: passed(check) ? 'OK' : 'Failed',
                        display: check.response_ms == null ? 'time not known' : formatLatency(check.response_ms),
                    },
                ],
            })),
        };
    }
    const from = Date.parse(day.from);
    const every = day.every * 1000;
    if (since - from < 2 * HOUR || !day.steps.some((step) => step.typical !== undefined)) return null;
    const until = from + every * day.steps.length;
    const typical = highest(day.steps.flatMap((step) => step.typical ?? []));
    return {
        range: 'last 24 hours',
        ends: [day.from, day.at],
        marks: place((at) => (at < from ? -1 : (at - from) / (until - from))),
        bars: day.steps.map((step, i) => {
            const at = new Date(from + every * i).toISOString();
            const down = step.checks > 0 && step.failed === step.checks;
            return {
                id: at,
                label: formatTime(at),
                detail: `From ${formatTime(at)} · ${step.checks === 0 ? 'no checks' : `${step.failed} of ${plural(step.checks, 'check')} failed`}`,
                fullHeight: down,
                parts: [
                    {
                        value: Math.min(step.typical ?? 0, typical),
                        tone: step.failed > 0 ? 'bad' : 'ok',
                        name: down ? 'Failed' : 'Typical answer',
                        display: step.typical === undefined ? 'none' : formatLatency(step.typical),
                    },
                ],
            };
        }),
    };
}

/** Marks that would lie on each other: the one nearest to the trouble stays, and the list has them all. */
export function apart(marks: ChangeStrip['marks'], least: number): ChangeStrip['marks'] {
    const kept: ChangeStrip['marks'] = [];
    for (const mark of marks) {
        if (kept.every(({ at }) => Math.abs(at - mark.at) >= least)) kept.push(mark);
    }
    return kept;
}
