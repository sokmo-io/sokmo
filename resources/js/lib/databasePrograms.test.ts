import { expect, it } from 'vite-plus/test';

import type { ServerMemory, ServerProgram } from '@/types/models';

import { hasSecondProgram, memoryLayers, memoryWith, programNames } from './databasePrograms';

const postgres: ServerProgram = { kind: 'postgresql', version: '18', state: 'ready' };
const mysql = (state: ServerProgram['state']): ServerProgram => ({ kind: 'mysql', version: '9.7', state });
const plain = (text: string) => text.replaceAll('\u00a0', ' ');

it('names only what can be used', () => {
    expect(programNames([postgres, mysql('ready')])).toEqual(['PostgreSQL 18', 'MySQL 9.7']);
    expect(programNames([postgres, mysql('installing')])).toEqual(['PostgreSQL 18']);
    expect(programNames()).toEqual([]);
    expect(hasSecondProgram([postgres])).toBe(false);
    expect(hasSecondProgram([postgres, mysql('installing')])).toBe(true);
    expect(hasSecondProgram([postgres, mysql('failed')])).toBe(false);
});

const memory: ServerMemory = {
    total: 3891,
    kept: 614,
    sites: true,
    programs: [{ kind: 'postgresql', now: 210, most: 900 }],
    offered: [{ kind: 'mysql', now: 220, most: 992 }],
};

it('stacks the memory from the bottom up, in numbers that add up', () => {
    const { layers, free } = memoryLayers(memory);
    expect(layers.map(({ key, note }) => [key, plain(note)])).toEqual([
        ['kept', '0.6 GB, always kept'],
        ['postgresql', '0.2 GB now, at most 0.9 GB'],
        ['mysql', '0.2 GB now, at most 1 GB'],
        ['free', '1.3 GB'],
    ]);
    // 3.8 is 0.6 and 0.9 and 1 and 1.3.
    expect(free / 1024).toBeCloseTo(1.3);
});

it('counts only the one of the offered programs that somebody chose', () => {
    const offered = [...memory.offered, { kind: 'mariadb' as const, now: 110, most: 688 }];
    const names = (kind: string | null) =>
        memoryLayers(memoryWith({ ...memory, offered }, kind)).layers.map(({ key }) => key);
    expect(names('mariadb')).toEqual(['kept', 'postgresql', 'mariadb', 'free']);
    expect(names(null)).toEqual(['kept', 'postgresql', 'free']);
});

it('has no free part when the programs may take more than there is', () => {
    const { layers, free } = memoryLayers({ ...memory, total: 2048, sites: false });
    expect(free).toBeLessThan(0);
    expect(layers.map(({ label }) => label)).toEqual(['Ubuntu', 'PostgreSQL', 'MySQL']);
});

it('does not say what a program uses before the server was read', () => {
    const { layers } = memoryLayers({ ...memory, programs: [{ kind: 'postgresql', now: null, most: 900 }] });
    expect(plain(layers[1].note)).toBe('at most 0.9 GB');
});

it('counts the Redis that a new site gets', () => {
    const { layers, free } = memoryLayers(memoryWith(memory, 'mysql', 134));
    expect(layers.map(({ key, note }) => [key, plain(note)]).slice(-2)).toEqual([
        ['redis', 'at most 0.1 GB'],
        ['free', '1.2 GB'],
    ]);
    expect(free / 1024).toBeCloseTo(1.2);
    expect(memoryLayers(memoryWith(memory, 'mysql')).layers.map(({ key }) => key)).not.toContain('redis');
});

it('shows the panel once inside the same reserve, only with a reading', () => {
    const { layers, free } = memoryLayers({ ...memory, panel: 104 });
    expect(layers.slice(0, 2).map(({ label, mb }) => [label, mb])).toEqual([
        ['Ubuntu and sites', 510],
        ['Sokmo panel', 104],
    ]);
    expect(free).toBe(memoryLayers(memory).free);
    for (const panel of [null, 0]) {
        expect(memoryLayers({ ...memory, panel })).toEqual(memoryLayers(memory));
    }
});

it('splits the displayed reserve without changing the rounded total', () => {
    const { layers } = memoryLayers({ ...memory, kept: 620, panel: 154 });
    expect(layers.slice(0, 2).map(({ note }) => plain(note))).toEqual(['0.4 GB, always kept', '0.2 GB now']);
    const small = memoryLayers({ ...memory, kept: 660, panel: 570 }).layers;
    expect(small.slice(0, 2).map(({ note }) => plain(note))).toEqual(['0.1 GB, always kept', '0.6 GB now']);
});
