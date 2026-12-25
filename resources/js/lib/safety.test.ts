import { expect, it } from 'vitest';

import type { Backup, BackupNight, BackupSite, FirstCopy, NightState } from '@/types/models';
import type { SiteBackups } from '@/types/pages';

import { firstDay, firstRunOf, firstRuns, minutesLeft, safetyOf } from './safety';

const NOW = Date.parse('2026-12-25T10:00:00Z');
const copy = (more: Partial<Backup>): Backup =>
    ({
        id: 'copy',
        status: 'succeeded',
        storage: 'Offsite',
        first: true,
        sent: true,
        start_after: null,
        first_try: null,
        tested_at: null,
        ...more,
    }) as Backup;

const running = { id: 'test', waiting: true, step: null, bytes: null, backup_bytes: 100, note: null };
const tests = {
    passed: null,
    last: null,
    failed: null,
    running: null,
    next_at: null,
    weeks: [],
    overdue: false,
    refused: null,
} satisfies SiteBackups['tests'];
const passed = { at: '2026-12-25T09:59:00Z', backup_at: '2026-12-25T09:55:00Z', seconds: 4, tables: 34, rows: 81_204 };

function tab(rows: Backup[], more: Partial<SiteBackups> = {}): SiteBackups {
    return {
        rows,
        last_good: rows.find(({ status }) => status === 'succeeded') ?? null,
        plan: { every: 'daily', failing: false, state: 'good' },
        nights: [],
        tests,
        backup_key: { public_key: 'age1', downloaded_at: '2026-12-25T09:00:00Z' },
        ...more,
    } as SiteBackups;
}
const nights = (...states: NightState[]) => states.map((state) => ({ state }) as BackupNight);

it('follows the first copy until it was opened, and not longer', () => {
    expect(firstRunOf(tab([]))).toBeNull();
    expect(firstRunOf(tab([copy({ status: 'queued' })]))).toMatchObject({ state: 'making', opens: true });
    expect(firstRunOf(tab([copy({ status: 'running' })]))?.state).toBe('making');
    // It is outside the server, and nobody opened it yet.
    expect(firstRunOf(tab([copy({})], { tests: { ...tests, running } }))?.state).toBe('making');
    expect(firstRunOf(tab([copy({ tested_at: passed.at })], { tests: { ...tests, passed } }))).toBeNull();
    // A person made this one, and there is no schedule: nothing opens it by itself.
    expect(firstRunOf(tab([copy({ status: 'running', first: false })], { plan: null }))?.opens).toBe(false);
    // With an older copy, the page says how that one is.
    const again = tab([copy({}), copy({ id: 'old', first: false })], { tests: { ...tests, running } });
    expect(firstRunOf(again)).toBeNull();
});

it('says that the first copy failed also while the second try waits', () => {
    const first_try = { error: 'The bucket refused the key.', stopped_at: 'bucket' } as const;
    const failed = copy({ id: 'failed', status: 'failed', ...first_try });
    const retry = copy({ id: 'retry', status: 'queued', start_after: '2026-12-25T10:10:00Z', first_try });
    expect(firstRunOf(tab([failed]))).toMatchObject({ state: 'failed', retry: null });
    const waits = {
        state: 'failed',
        copy: { status: 'failed', storage: 'Offsite', ...first_try },
        retry: { id: 'retry', status: 'queued' },
    };
    expect(firstRunOf(tab([retry, failed]))).toMatchObject(waits);
    // A person sent one to another bucket in between, and that says nothing about the schedule's own.
    const own = copy({ status: 'failed', storage: 'Elsewhere', error: 'Could not find it.', stopped_at: 'server' });
    expect(firstRunOf(tab([retry, own, failed]))).toMatchObject(waits);
    // Somebody removed the failed one from the list.
    expect(firstRunOf(tab([retry]))).toMatchObject(waits);
    // Somebody pressed Try again.
    expect(firstRunOf(tab([{ ...retry, start_after: null }, failed]))?.state).toBe('making');
    expect(firstRunOf(tab([copy({ status: 'stopped' })]))?.state).toBe('stopped');
});

it('is safe only with all three facts, and names the one that is missing', () => {
    const good = [copy({})];
    const opened = { tests: { ...tests, passed } };
    expect(safetyOf(tab(good, opened))).toBe('safe');
    expect(safetyOf(tab([]))).toBe('none');
    expect(safetyOf(tab(good))).toBe('unopened');
    expect(safetyOf(tab([copy({ storage: null })], opened))).toBe('outside');
    expect(safetyOf(tab(good, { ...opened, backup_key: null }))).toBe('key');
    const missed = { at: passed.at, backup_at: passed.backup_at, reason: null };
    const failed = { ...missed, status: 'failed', of_last_good: false } as const;
    const last = { ...missed, status: 'not_run' } as const;
    expect(safetyOf(tab(good, { tests: { ...tests, passed, last: failed, failed } }))).toBe('broken');
    // A later test that could not run does not take that back. One that passed does.
    expect(safetyOf(tab(good, { tests: { ...tests, passed, last, failed } }))).toBe('broken');
    expect(safetyOf(tab(good, { tests: { ...tests, passed, last } }))).toBe('safe');
    // A test that found no room says nothing about the copy: it is still not opened.
    expect(safetyOf(tab(good, { tests: { ...tests, last: { ...last, status: 'skipped' } } }))).toBe('unopened');
    expect(safetyOf(tab(good, { tests: { ...tests, passed, overdue: true } }))).toBe('overdue');
    expect(safetyOf(tab(good, { ...opened, plan: null }))).toBe('unplanned');
    expect(safetyOf(tab(good, { ...opened, nights: nights('saved', 'failed') }))).toBe('missing');
    expect(safetyOf(tab(good, { ...opened, nights: nights('unknown', 'saved') }))).toBe('safe');
    // Perhaps no copy works then, and that is worse than one night without a new one.
    const both = { tests: { ...tests, last: failed, failed }, nights: nights('saved', 'missed') };
    expect(safetyOf(tab(good, both))).toBe('broken');
    expect(safetyOf(tab(good, { ...opened, other_database: 'The app uses another one.' }))).toBe('other');
});

it('knows the first day by its nights', () => {
    expect(
        firstDay([
            ['unknown', 'unknown', 'saved'],
            ['unknown', 'unknown', 'failed'],
        ]),
    ).toBe(true);
    expect(
        firstDay([
            ['unknown', 'unknown', 'saved'],
            ['unknown', 'missed', 'saved'],
        ]),
    ).toBe(false);
});

const since = '2026-12-25T09:50:00Z';
function site(first: FirstCopy | undefined, server: string, more: Partial<BackupSite> = {}): BackupSite {
    const id = `${server}-${Math.random()}`;
    return {
        id,
        server_id: 'web',
        server: 'web-1',
        first,
        first_since: first && since,
        first_on: first && { id: server, name: server, provider: 'hetzner' },
        ...more,
    } as BackupSite;
}

it('shows who works by the server of the database, with those that are done at the end', () => {
    const sites = [
        site('waiting', 'db-10'),
        site('opened', 'db-10'),
        site('copying', 'db-10'),
        site('opened', 'db-1'),
        site('waiting', 'db-2'),
        site(undefined, 'db-3'),
        // Turned on this morning and done long ago.
        site('opened', 'db-4', { first_since: '2026-12-25T07:00:00Z' }),
    ];
    const runs = firstRuns(sites);
    expect(runs.map(({ name }) => name)).toEqual(['db-2', 'db-10', 'db-1']);
    expect(runs[1].sites.map(({ first }) => first)).toEqual(['opened', 'copying', 'waiting']);
    expect(runs[1]).toMatchObject({ opened: 1, waiting: 1, now: { first: 'copying' } });
    // One that did not open, or failed, has nothing more to come: then the card goes.
    expect(firstRuns([site('opened', 'a'), site('unopened', 'a'), site('failed', 'a')])).toEqual([]);
});

it('says how long it takes once every server has shown it', () => {
    // Two of four in ten minutes: ten more.
    const half = firstRuns([site('opened', 'a'), site('opened', 'a'), site('opening', 'a'), site('waiting', 'a')]);
    expect(minutesLeft(half, NOW)).toBe(10);
    const slower = firstRuns([...half[0].sites, site('opened', 'b'), site('waiting', 'b'), site('waiting', 'b')]);
    expect(minutesLeft(slower, NOW)).toBe(20);
    expect(minutesLeft(firstRuns([site('copying', 'a')]), NOW)).toBeNull();
});
