import { expect, it } from 'vite-plus/test';
import type { ServerProgram } from '@/types/models';

import {
    chosenDatabase,
    databaseCard,
    databaseWarning,
    extraMemory,
    offeredDatabases,
    suggestedDatabase,
    usedBy,
} from './databaseChoice';
import type { AppDatabase, Project } from './findings';

const app = (value: AppDatabase | null, certainty: 'found' | 'guessed' = 'found') =>
    ({ database: { value, certainty, file: '.env.example' } }) as Project;

it('suggests what the app uses, and what most people use when that says nothing', () => {
    const kind = (...of: Parameters<typeof app>) => suggestedDatabase(app(...of), 'rust').kind;
    expect(kind('mysql')).toBe('mysql');
    expect(kind('mysql', 'guessed')).toBe('mysql');
    expect(kind('mariadb')).toBe('mariadb');
    expect(kind('postgresql')).toBe('postgresql');
    expect(kind('sqlite')).toBe('sqlite');
    // Every new Laravel app starts with it, so it is no choice of anybody.
    expect(kind('sqlite', 'guessed')).toBe('postgresql');
    expect(kind('sqlserver')).toBe('postgresql');
    expect(suggestedDatabase(null, 'go').kind).toBe('postgresql');
    expect(suggestedDatabase(null, null).kind).toBe('postgresql');

    const php = (...of: Parameters<typeof app>) => suggestedDatabase(app(...of), 'php').kind;
    expect(php('sqlite', 'guessed')).toBe('mysql');
    expect(php(null)).toBe('mysql');
    expect(php('mariadb')).toBe('mariadb');
    expect(php('postgresql')).toBe('postgresql');
    expect(php('postgresql', 'guessed')).toBe('postgresql');
    expect(php('sqlite')).toBe('sqlite');
});

it('offers a file only to an app that can open one', () => {
    expect(offeredDatabases(app('mysql'), 'php')).toContain('sqlite');
    expect(offeredDatabases(app('postgresql'), 'rust')).not.toContain('sqlite');
    expect(offeredDatabases(app('sqlite'), 'go')).toContain('sqlite');
    expect(offeredDatabases(null, null)).toEqual(['mysql', 'mariadb', 'postgresql']);
});

it('warns in one sentence when the app is made for another one', () => {
    expect(databaseWarning(app('mysql'), 'php', 'postgresql')).toBe(
        'Your app is made for MySQL. Run its tests on PostgreSQL first.',
    );
    expect(databaseWarning(app('mysql', 'guessed'), 'php', 'postgresql')).toContain('is probably made for');
    expect(databaseWarning(app('postgresql'), 'rust', 'mysql')).toContain('needs another database driver for MySQL');
    for (const [project, kind] of [
        [app('mysql'), 'mysql'],
        [app('mysql'), null],
        [app('sqlite', 'guessed'), 'postgresql'],
        [app(null), 'mysql'],
    ] as const)
        expect(databaseWarning(project, 'php', kind)).toBeNull();
    // One driver of Rust and Go talks to both.
    expect(databaseWarning(app('mysql'), 'rust', 'mariadb')).toBeNull();
    expect(databaseWarning(app('mariadb'), 'go', 'mysql')).toBeNull();
    expect(databaseWarning(app('mysql'), 'php', 'mariadb')).toContain('Run its tests on MariaDB first.');
});

it('says how a program stands on the server', () => {
    const program = (state: ServerProgram['state']) => ({
        kind: 'mysql' as const,
        version: '9.7',
        state,
        until: null,
        sites: [],
        used_by: 0,
    });
    const host = (state?: ServerProgram['state'], refusals: { mysql?: string; mariadb?: string } = {}) => ({
        programs: state ? [program(state)] : [],
        memory: null,
        refusals,
    });
    expect(databaseCard('mysql', host('ready')).state).toBe('ready');
    expect(databaseCard('mysql', host('installing')).state).toBe('installing');
    const unknown = databaseCard('mysql', host('unknown'));
    expect(unknown.state).toBe('unknown');
    expect(unknown.refusal).toContain('Update Sokmo');
    // One that failed can be tried again, and nothing of it is there.
    expect(databaseCard('mysql', host('failed'))).toEqual({ kind: 'mysql', state: 'new', refusal: undefined });
    expect(databaseCard('mysql', host(undefined, { mysql: 'No room.' })).refusal).toBe('No room.');
    // The reason is about MySQL only.
    expect(databaseCard('mariadb', host(undefined, { mysql: 'No room.' })).refusal).toBeUndefined();
    expect(databaseCard('postgresql', host(undefined, { mysql: 'No room.' })).refusal).toBeUndefined();
    expect(databaseCard('postgresql', undefined).refusal).toContain('no database server');
    expect(databaseCard('sqlite', undefined)).toEqual({ kind: 'sqlite', state: 'file' });
});

it('takes the closest one when the server cannot have what fits the app', () => {
    const cards = (refusals: { mysql?: string; mariadb?: string }) =>
        offeredDatabases(null, 'php').map((kind) => databaseCard(kind, { programs: [], memory: null, refusals }));
    const wish = suggestedDatabase(app('mariadb'), 'php');
    expect(chosenDatabase(cards({}), null, wish)).toBe('mariadb');
    expect(chosenDatabase(cards({}), 'sqlite', wish)).toBe('sqlite');
    expect(chosenDatabase(cards({ mariadb: 'MySQL is here.' }), 'mariadb', wish)).toBe('mysql');
    expect(chosenDatabase(cards({ mysql: 'MariaDB is here.' }), null, suggestedDatabase(null, 'php'))).toBe('mariadb');
    expect(chosenDatabase(cards({ mysql: 'No room.', mariadb: 'No room.' }), null, wish)).toBe('postgresql');
});

it('offers MariaDB only to a Laravel that has a driver for it', () => {
    const laravel = (value: string | null, laravel_major: number | null) =>
        ({ kind: { value: 'laravel_php' }, laravel: { value }, laravel_major }) as Project;
    const refusal = (project: Project) =>
        databaseCard('mariadb', { programs: [], memory: null, refusals: {} }, project).refusal;
    expect(refusal(laravel('10.48.22', 10))).toBe(
        'Laravel 10 has no driver for MariaDB. Choose MySQL, or update the app first.',
    );
    expect(refusal(laravel('^11.0', 11))).toBeUndefined();
    // The files do not say which one it is.
    expect(refusal(laravel('<11.0', null))).toBeUndefined();
    expect(refusal(laravel(null, null))).toBeUndefined();
});

it('shows what a new program takes of the memory that is free', () => {
    const memory = {
        total: 4096,
        kept: 600,
        sites: true,
        programs: [{ kind: 'postgresql' as const, now: 200, most: 1000 }],
        offered: [
            { kind: 'mysql' as const, now: 205, most: 717 },
            { kind: 'mariadb' as const, now: 110, most: 688 },
        ],
    };
    const extra = extraMemory(memory, 'mysql')!;
    expect(extra.text).toBe('0.2 to 0.7\u00a0GB');
    expect(Math.round(extra.most)).toBe(29);
    expect(extraMemory(memory, 'mariadb')!.text).toBe('0.1 to 0.7\u00a0GB');
    expect(extraMemory({ ...memory, offered: [] }, 'mysql')).toBeNull();
    expect(extraMemory(null, 'mysql')).toBeNull();
    // A server with less room than it takes is full, and not more than that.
    expect(extraMemory({ ...memory, total: 1700 }, 'mysql')!.most).toBe(100);
});

it('names a few of the sites in a program', () => {
    expect(usedBy({ sites: ['api'], used_by: 1 })).toBe('api');
    expect(usedBy({ sites: ['api', 'blog'], used_by: 2 })).toBe('api and blog');
    expect(usedBy({ sites: ['api', 'blog', 'shop'], used_by: 3 })).toBe('api, blog and 1 other');
    expect(usedBy({ sites: ['api', 'blog', 'shop'], used_by: 14 })).toBe('api, blog and 12 others');
});
