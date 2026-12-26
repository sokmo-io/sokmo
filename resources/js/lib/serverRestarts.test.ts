import { expect, it } from 'vite-plus/test';

import type { OldFiles, ServerUpdates } from '@/types/models';

import { restartsNeeded, updatesToDo } from './serverRestarts';

const server = { reboot_window: false, postgres_restart_pending: false, ssh_user: 'sokmo' as const };
const updates: ServerUpdates = {
    state: 'up_to_date',
    sources: [],
    waiting: [],
    old_files: [],
    skipped: 0,
    agent_needed: '0.13.0',
    reloads_started: true,
};
const old = (kind: OldFiles['kind']): OldFiles => ({ kind, name: kind, php: false });
const at = '2026-12-23T04:00:00Z';

const kernel = { kind: 'kernel', packages: 3, fix: true, installer: 'server' } as const;

it('counts what a person must do, and not what the server does by itself', () => {
    const restart = { at, reboot_required: true };
    expect(updatesToDo({ server, updates: { ...updates, state: 'behind', waiting: [kernel] } })).toBe(0);
    expect(updatesToDo({ server, updates, reading: restart })).toBe(1);
    expect(updatesToDo({ server: { ...server, reboot_window: true }, updates, reading: restart })).toBe(0);
    // All that is not the server itself is one visit to the page.
    const files = { ...updates, old_files: [old('php_site'), old('service'), old('postgresql'), old('server')] };
    expect(updatesToDo({ server, updates: files, reading: restart })).toBe(2);
    expect(updatesToDo({ server, updates: { ...updates, old_files: [old('server')] } })).toBe(0);
    expect(updatesToDo({ server, updates: { ...updates, state: 'unknown', reason: 'source' } })).toBe(1);
});

it('counts an update that nobody installs and a key that ends', () => {
    const caddy = { kind: 'caddy', packages: 1, fix: true, installer: 'person' } as const;
    expect(updatesToDo({ server, updates: { ...updates, state: 'behind', waiting: [caddy] } })).toBe(1);
    // Ordinary packages are never news.
    const other = { kind: 'other', packages: 4, fix: false, installer: 'person' } as const;
    expect(updatesToDo({ server, updates: { ...updates, waiting: [other] } })).toBe(0);
    const nginx = {
        kind: 'nginx',
        name: 'nginx.org',
        read_at: at,
        problem: null,
        current: true,
        agent_renews_key: true,
    } as const;
    expect(updatesToDo({ server, updates: { ...updates, sources: [{ ...nginx, key_ends_at: at }] } })).toBe(1);
    // apt was busy, and the look before still counts.
    expect(updatesToDo({ server, updates: { ...updates, sources: [{ ...nginx, problem: 'busy' }] } })).toBe(0);
});

it('asks nobody about a server that does not answer or an agent that comes by itself', () => {
    const silent = { ...server, unreachable_since: at, postgres_restart_pending: true };
    const unknown = { ...updates, state: 'unknown' as const };
    expect(updatesToDo({ server: silent, updates: unknown, reading: { at, reboot_required: true } })).toBe(0);
    expect(updatesToDo({ server, updates: { ...unknown, reason: 'no_answer' } })).toBe(0);
    expect(updatesToDo({ server, updates: { ...unknown, reason: 'agent' } })).toBe(0);
    expect(updatesToDo({ server: { ...server, ssh_user: 'root' }, updates: { ...unknown, reason: 'agent' } })).toBe(1);
});

it('names each database program that waits, with why', () => {
    const mysql = { kind: 'mysql', version: '9.7', state: 'ready' } as const;
    const waits = (programs: (typeof server & { programs?: unknown })['programs'], files: OldFiles[] = []) =>
        restartsNeeded({
            server: { ...server, programs: programs as never },
            updates: { ...updates, old_files: files },
        }).databases;
    expect(waits([mysql])).toEqual([]);
    expect(waits([{ ...mysql, restart_pending: true }], [old('mysql')])).toEqual([{ kind: 'mysql', why: 'settings' }]);
    expect(waits([mysql], [old('postgresql'), old('mysql')])).toEqual([
        { kind: 'postgresql', why: 'files' },
        { kind: 'mysql', why: 'files' },
    ]);
    expect(waits([{ ...mysql, restart_pending: true, unreachable_on: ['10.0.0.5'] }])).toEqual([
        { kind: 'mysql', why: 'address', addresses: ['10.0.0.5'] },
    ]);
    // It is not one of the services that the button for services restarts.
    expect(restartsNeeded({ server, updates: { ...updates, old_files: [old('mysql')] } }).services).toEqual([]);
});

it('offers no restart of a database that Sokmo does not manage, and still names it', () => {
    const mysql = { kind: 'mysql', version: '9.7', state: 'ready' } as const;
    const foreign: OldFiles = { kind: 'mysql', name: 'mariadb.service', php: false };
    const own: OldFiles = { kind: 'mysql', name: 'mysql.service', php: false };
    const of = (programs: unknown, old_files: OldFiles[]) => {
        const facts = { server: { ...server, programs: programs as never }, updates: { ...updates, old_files } };
        const { databases, services, foreign } = restartsNeeded(facts);
        return { databases, services, foreign, todo: updatesToDo(facts) };
    };
    for (const programs of [undefined, [mysql]]) {
        expect(of(programs, [foreign])).toEqual({ databases: [], services: [], foreign: [foreign], todo: 1 });
    }
    expect(of([mysql], [own]).databases).toEqual([{ kind: 'mysql', why: 'files' }]);
    expect(of([mysql], [own]).foreign).toEqual([]);
    // The one of Sokmo has the same word, and its own name.
    const mariadb = { kind: 'mariadb', version: '12.3', state: 'ready' };
    expect(of([mariadb], [foreign])).toMatchObject({
        databases: [{ kind: 'mariadb', why: 'files' }],
        services: [],
        foreign: [],
    });
    // One that Sokmo has not finished is not a stranger.
    expect(of([{ ...mysql, state: 'failed' }], [own])).toEqual({ databases: [], services: [], foreign: [], todo: 0 });
});
