import type { Tone } from '@/lib/status';
import type { TunedState, TuningReport, TuningRun, TuningSite, TuningStay } from '@/types/tuning';

import { formatList, plural, pluralWord } from './format';

/** Up to so many names are said in a sentence. */
export const FEW_NAMES = 3;

export const stayWords: Record<TuningStay, string> = {
    own_address: 'Keeps its own address',
    own_settings: 'Uses DB_HOST or another DB_ setting',
    derived: 'Another setting is made from its address',
    other_server: 'Database on another server',
    mysql: 'MySQL',
    mariadb: 'MariaDB',
    sqlite: 'SQLite',
    not_deployed: 'Not deployed yet',
    down: 'Does not answer now',
    unknown: 'Its status is unknown',
    unknown_language: 'Its language is unknown. Update Sokmo to change this site.',
    old_release: 'Still runs an older release',
    unsaved: 'Has settings that are not in use yet',
    busy: 'A deploy or another change is running',
};

/** With another database there is no shorter way that Sokmo leaves out. */
const noOtherWay: TuningStay[] = ['other_server', 'mysql', 'mariadb', 'sqlite'];

const states: Record<TunedState, { use: string; back: string; tone: Tone }> = {
    waiting: { use: 'Waiting', back: 'Waiting', tone: 'neutral' },
    checking: { use: 'Checking', back: 'Checking', tone: 'info' },
    undoing: { use: 'Going back', back: 'Going back', tone: 'info' },
    done: { use: 'Direct', back: 'Over the network', tone: 'ok' },
    kept: { use: 'Old address is back', back: 'Stays direct', tone: 'warn' },
    left: { use: 'Left out', back: 'Left out', tone: 'neutral' },
    unknown: { use: 'Unknown', back: 'Unknown', tone: 'neutral' },
    untouched: { use: 'Not touched', back: 'Not touched', tone: 'neutral' },
};

/** Nothing moves in a run that only a newer version can read. */
const moves: TunedState[] = ['waiting', 'checking', 'undoing'];

export function tunedLook(state: TunedState, run: TuningRun) {
    if (run.direction === 'unknown' || (moves.includes(state) && unknownRun(run))) {
        return { label: 'Unknown', tone: 'neutral' as const };
    }
    return { label: states[state][run.direction], tone: states[state].tone };
}

export function unknownRun(run: TuningRun) {
    return run.state === 'unknown' || run.direction === 'unknown' || run.sites.some((site) => site.state === 'unknown');
}

export const restarts = (site: TuningSite) => site.runtime !== 'php';

/** "shop and admin", or "40 sites" when the names would be too many. */
export const namesOf = (sites: Array<{ name: string }>, one = 'site') =>
    sites.length > FEW_NAMES ? plural(sites.length, one) : formatList(sites.map((site) => site.name));

/** What the visitors of the sites notice, one line for each kind of site. */
export function visitorsNotice(sites: TuningSite[]): string[] {
    const reload = sites.filter((site) => !restarts(site));
    const restart = sites.filter(restarts);
    return [
        ...(reload.length > 0
            ? [
                  `${namesOf(reload, 'PHP site')} ${pluralWord(reload.length, 'reloads', 'reload')}, and visitors wait a moment at most`,
              ]
            : []),
        ...(restart.length > 0
            ? [
                  `${namesOf(restart)} ${pluralWord(restart.length, 'restarts, and its', 'restart, and their')} visitors wait for some seconds`,
              ]
            : []),
    ];
}

/** Which site it is at, counted from 1. */
export function runStep(run: TuningRun): { nth: number; of: number; name?: string } {
    const at = run.sites.findIndex((site) => ['checking', 'undoing', 'waiting'].includes(site.state));
    return { nth: at < 0 ? run.sites.length : at + 1, of: run.sites.length, name: run.sites[at]?.name };
}

export interface TuningSay {
    tone: Tone;
    strong: string;
    rest?: string;
}

/** The one sentence at the top. */
export function sayTuning(report: TuningReport): TuningSay {
    const { run } = report;
    if (run && unknownRun(run)) {
        return { tone: 'neutral', strong: 'Unknown.', rest: 'Update Sokmo to see how this change went.' };
    }
    if (run?.state === 'running') {
        const { nth, of, name } = runStep(run);
        const what =
            run.direction === 'use'
                ? 'Sokmo is changing the way to the database:'
                : 'Sokmo is bringing the old way back:';
        const where = `site ${nth} of ${of}${name ? `, ${name}` : ''}.`;
        return run.error
            ? { tone: 'warn', strong: run.error, rest: `It is at ${where}` }
            : { tone: 'info', strong: what, rest: where };
    }
    if (run?.state === 'stopped') {
        const at = run.sites.find((site) => site.state === 'kept');
        return at
            ? { tone: 'warn', strong: `Stopped at ${at.name}.` }
            : { tone: 'warn', strong: 'Stopped.', rest: run.error ?? undefined };
    }
    return sayPlan(report);
}

function sayPlan({ plan, stay, direct, problem, postgres, values }: TuningReport): TuningSay {
    if (plan.length > 0) {
        return { tone: 'ok', strong: 'One value can be better:', rest: 'the way to the database.' };
    }
    if (!postgres && problem) return { tone: 'neutral', strong: problem };
    if (direct > 0) {
        return {
            tone: 'ok',
            strong: `${plural(direct, 'site')} ${pluralWord(direct, 'reaches its', 'reach their')} database directly.`,
        };
    }
    if (Object.values(values).every((value) => value === null)) {
        return { tone: 'neutral', strong: problem ?? 'Sokmo has not measured this server yet.' };
    }
    // PostgreSQL waits for a restart, so its own values are not in use yet.
    const waits = postgres && values.database_memory === null;
    if (waits || stay.some(({ why }) => !noOtherWay.includes(why))) {
        return { tone: 'neutral', strong: 'Nothing to change now.' };
    }
    return { tone: 'ok', strong: 'Everything fits this server.' };
}
