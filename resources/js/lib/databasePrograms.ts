import { partName } from '@/components/icons/Chips';
import type { DatabaseKind, ProgramMemory, ServerMemory, ServerProgram } from '@/types/models';

import { formatGigabytes as gigabytes, formatList, pluralWord } from './format';

/** "PostgreSQL 18", "MySQL 9.7": what a server has. */
export const programNames = (programs: ServerProgram[] = []): string[] =>
    programs.filter(({ state }) => state === 'ready').map(({ kind, version }) => `${partName(kind)} ${version}`);

/** For the little room of a card. */
export const areDown = (stopped: DatabaseKind[]): string =>
    stopped.length > 1 ? 'Databases are down' : `${stopped.map(partName).join()} is down`;

/** "MySQL on db-1 does not answer". */
export const stoppedOn = (stopped: DatabaseKind[], server: string): string =>
    `${formatList(stopped.map(partName))} on ${server} ${pluralWord(stopped.length, 'does', 'do')} not answer`;

/** Whether it has MySQL or MariaDB, or is getting it. A server has at most one of the two. */
export const hasSecondProgram = (programs: ServerProgram[] = []): boolean =>
    programs.some(({ kind, state }) => kind !== 'postgresql' && state !== 'failed');

/** The databases of a server with the question open. */
export const addProgramHref = (id: string, kind: DatabaseKind) => `/servers/${id}/databases?add=${kind}`;

/** The memory of a server with one of the programs that can be added, or with none of them, and with a new Redis. */
export const memoryWith = (memory: ServerMemory, kind: string | null, redis = 0): ServerMemory => ({
    ...memory,
    redis,
    offered: memory.offered.filter((program) => program.kind === kind),
});

export interface MemoryLayer {
    key: 'kept' | 'panel' | 'free' | 'redis' | DatabaseKind;
    mb: number;
    /** How much of it is used now. */
    now?: number | null;
    label: string;
    amount?: string;
    note: string;
}

const nowAndMost = ({ now, most }: ProgramMemory): string =>
    now === null ? `at most ${gigabytes(most)}` : `${gigabytes(now)} now, at most ${gigabytes(most)}`;

/** Rounded as it is shown. */
const shown = (mb: number) => Math.round((mb / 1024) * 10);

/**
 * What stands in the memory of a server from its bottom up, and what is left when all of it is busy. `offered`
 * holds the chosen one only, see `memoryWith`.
 */
export function memoryLayers(memory: ServerMemory): { layers: MemoryLayer[]; free: number } {
    const programs = [...memory.programs, ...memory.offered];
    // Of the rounded numbers, so that the parts of the picture add up to the whole.
    const redis = memory.redis ?? 0;
    const panel = memory.panel ?? 0;
    const panelShown = panel ? Math.max(1, shown(panel)) : 0;
    // What is left of the rounded numbers, and never nothing for something.
    const keptAmount = gigabytes(((shown(memory.kept) - panelShown) / 10) * 1024 || memory.kept - panel);
    const taken = programs.reduce((sum, { most }) => sum + shown(most), shown(memory.kept) + shown(redis));
    const free = ((shown(memory.total) - taken) / 10) * 1024;
    return {
        free,
        layers: [
            {
                key: 'kept',
                mb: memory.kept - panel,
                label: memory.sites ? 'Ubuntu and sites' : 'Ubuntu',
                amount: keptAmount,
                note: `${keptAmount}, always kept`,
            },
            ...(panel
                ? [{ key: 'panel' as const, mb: panel, label: 'Sokmo panel', note: `${gigabytes(panel)} now` }]
                : []),
            ...programs.map((program) => ({
                key: program.kind,
                mb: program.most,
                now: program.now,
                label: partName(program.kind),
                note: nowAndMost(program),
            })),
            ...(redis
                ? [{ key: 'redis' as const, mb: redis, label: 'Redis', note: `at most ${gigabytes(redis)}` }]
                : []),
            ...(free > 0 ? [{ key: 'free' as const, mb: free, label: 'Free', note: gigabytes(free) }] : []),
        ],
    };
}
