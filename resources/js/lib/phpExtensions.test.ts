import { expect, it } from 'vite-plus/test';

import type { PhpExtension, PhpExtensions } from '@/types/models';

import { extensionSections, keeper, neededBy, searchNote, toAdd, withNeeds } from './phpExtensions';

const one = (id: string, more: Partial<PhpExtension> = {}): PhpExtension => ({
    id,
    called: id,
    modules: [id],
    name: id.toUpperCase(),
    about: `What ${id} is for.`,
    note: '',
    group: 'data',
    kind: 'optional',
    needs: [],
    on: false,
    everywhere: false,
    available: true,
    failing: false,
    needed_by: [],
    needed_more: 0,
    others: 0,
    ...more,
});
const all: PhpExtensions = {
    list: [
        one('xml', { kind: 'needed', on: true, group: 'basics', modules: ['dom', 'xml'] }),
        one('imagick', { group: 'pictures', about: 'Changes pictures.' }),
        one('memcached', { group: 'cache', on: true, needs: ['msgpack'] }),
        one('msgpack', { group: 'cache', on: true }),
        one('gmp', { on: true, needed_by: ['web-token/jwt-library'], needed_more: 1 }),
        one('xdebug', { kind: 'temporary', group: 'errors', on: true, needed_by: ['composer.json'] }),
        one('swoole', { kind: 'octane', group: 'basics' }),
    ],
    built_in: ['pcntl', 'pcre', 'sodium'],
    app: {
        sha: 'a1b2c3d',
        live: true,
        packages: true,
        missing: [
            { id: 'imagick', name: 'imagick', by: 'acme/images' },
            { id: null, name: 'acme', by: null },
        ],
    },
};
const titles = (query = '') => extensionSections(all, query).map(({ title, rows }) => [title, rows.length]);

it('puts what needs somebody first and what every site has last', () => {
    expect(titles()).toEqual([
        ['Needs a look', 1],
        ['Cache and smaller data', 2],
        ['Numbers, texts and codes', 1],
        ['Finding errors', 1],
        ['Laravel Octane', 1],
        ['On every site', 1],
    ]);
    expect(toAdd(all)).toEqual(['imagick']);
    expect(toAdd({ ...all, app: null })).toEqual([]);
});

it('finds an extension by its parts, by what it does and by what it is for', () => {
    expect(titles('dom')).toEqual([['On every site', 1]]);
    expect(titles('changes pictures')).toEqual([['Needs a look', 1]]);
    expect(titles('nothing like it')).toEqual([]);
});

it('says why some names are not in the list', () => {
    expect(searchNote(all, 'sqlsrv')).toContain('a licence of its own');
    expect(searchNote(all, 'ext-pcntl')).toBe('pcntl is part of PHP, so every site has it.');
    expect(searchNote(all, 'imagick')).toBeNull();
    expect(searchNote(all, 'pc')).toBeNull();
});

it('knows who keeps an extension', () => {
    expect(neededBy(all.list[4]!)).toBe('web-token/jwt-library and 1 more');
    expect(keeper(all, 'gmp')).toBe('web-token/jwt-library and 1 more');
    expect(keeper(all, 'msgpack')).toBe('memcached');
    expect(keeper(all, 'memcached')).toBeNull();
    // It ends by itself anyway.
    expect(keeper(all, 'xdebug')).toBeNull();
    // The app runs without it already.
    const broken = { ...all, list: all.list.map((row) => ({ ...row, failing: row.id === 'gmp' })) };
    expect(keeper(broken, 'gmp')).toBeNull();
});

it('brings what an extension needs, unless the site has it', () => {
    const bare = { ...all, list: all.list.map((row) => ({ ...row, on: row.kind === 'needed' })) };
    expect(withNeeds(bare, ['memcached']).map(({ id }) => id)).toEqual(['memcached', 'msgpack']);
    expect(withNeeds(all, ['memcached'])).toEqual([]);
});
