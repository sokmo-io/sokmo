import { databaseNames, type AppDatabase, type Project } from '@/lib/findings';
import { formatGigabytes, formatList, plural } from '@/lib/format';
import type { DatabaseHost, DatabaseRefusals, HostProgram, Runtime, ServerMemory } from '@/types/models';
import type { NewProgram } from '@/types/pages';

import { memoryWith } from './databasePrograms';

/** What a new site can have its data in. */
export type NewDatabase = 'mysql' | 'mariadb' | 'postgresql' | 'sqlite';

export const newDatabaseNames: Record<NewDatabase, string> = {
    mysql: databaseNames.mysql,
    mariadb: databaseNames.mariadb,
    postgresql: databaseNames.postgresql,
    sqlite: databaseNames.sqlite,
};

export interface AppDatabaseWish {
    kind: NewDatabase;
    /** What a file of the app says, and one short reason for the suggestion. */
    file: string | null;
    says: AppDatabase | null;
    reason: string;
}

/**
 * What fits the app best. SQLite in `.env.example` is only what every new Laravel app starts with. When the
 * app does not say, prefer the panel's PostgreSQL or, before the first memory reading, a running program.
 */
export function suggestedDatabase(
    project: Project | null | undefined,
    runtime: Runtime | null,
    preferred: DatabaseCard[] = [],
): AppDatabaseWish {
    const kind = runtime === 'php' ? 'mysql' : 'postgresql';
    const usual = runtime === 'php' ? 'Most Laravel apps on PHP use MySQL' : '';
    const { value = null, certainty, file = null } = project?.database ?? {};
    const says = { file, says: value };
    if (value === 'mysql' || value === 'mariadb' || value === 'postgresql') {
        return { ...says, kind: value, reason: 'Your app uses it' };
    }
    if (value === 'sqlite' && certainty === 'found') return { ...says, kind: 'sqlite', reason: 'Your app uses it' };
    if (value && value !== 'sqlite') return { ...says, kind, reason: `Sokmo has no ${databaseNames[value]}` };
    const ready = preferred.filter((card) => card.state === 'ready' && !card.refusal);
    const running = ready.find((card) => card.kind === kind) ?? ready[0];
    if (running) {
        return {
            ...says,
            kind: running.kind,
            reason: `${newDatabaseNames[running.kind]} is on the server already`,
        };
    }
    if (value === 'sqlite') return { ...says, kind, reason: usual || 'Every new Laravel app starts with SQLite' };
    return { ...says, kind, reason: usual };
}

/**
 * The cards of the page. A Rust or Go app can open a SQLite file only when it is built with that driver,
 * and PHP on a server of Sokmo always can.
 */
export function offeredDatabases(project: Project | null | undefined, runtime: Runtime | null): NewDatabase[] {
    const sqlite = runtime === 'php' || project?.database.value === 'sqlite';
    return ['mysql', 'mariadb', 'postgresql', ...(sqlite ? ['sqlite' as const] : [])];
}

/**
 * The first of these that can be chosen: what the person took, what fits the app, what is closest to that,
 * and PostgreSQL.
 */
export function chosenDatabase(
    cards: DatabaseCard[],
    taken: NewDatabase | null,
    { kind }: AppDatabaseWish,
): NewDatabase | null {
    const closest = { mysql: 'mariadb', mariadb: 'mysql', postgresql: null, sqlite: null } as const;
    const possible = (one: NewDatabase | null) => cards.some((card) => card.kind === one && !card.refusal);
    return [taken, kind, closest[kind], 'postgresql' as const].find(possible) ?? null;
}

/** Laravel has a driver of its own for MariaDB from version 11, and Sokmo writes its name. */
function driverRefusal(kind: NewDatabase, project: Project | null | undefined): string | undefined {
    if (kind !== 'mariadb' || project?.kind.value !== 'laravel_php') return undefined;
    const major = project.laravel_major ?? 11;
    return major < 11
        ? `Laravel ${major} has no driver for MariaDB. Choose MySQL, or update the app first.`
        : undefined;
}

/** One sentence when the app is not made for the chosen one. */
export function databaseWarning(
    project: Project | null | undefined,
    runtime: Runtime | null,
    kind: NewDatabase | null,
): string | null {
    const { value, certainty } = project?.database ?? {};
    if (!value || !kind || value === kind || (value === 'sqlite' && certainty !== 'found')) return null;
    // One driver of Rust and Go talks to both.
    const alike = [value, kind].every((one) => one === 'mysql' || one === 'mariadb');
    if (runtime !== 'php' && alike) return null;
    const [made, chosen] = [databaseNames[value], newDatabaseNames[kind]];
    const madeFor = certainty === 'found' ? `is made for ${made}` : `is probably made for ${made}`;
    // Its driver is chosen when it is built, not in the environment.
    if (runtime !== 'php') return `Your app ${madeFor}, and needs another database driver for ${chosen}.`;
    return `Your app ${madeFor}. Run its tests on ${chosen} first.`;
}

export type CardState = 'ready' | 'installing' | 'unknown' | 'new' | 'file';

export interface DatabaseCard {
    kind: NewDatabase;
    state: CardState;
    program?: HostProgram;
    /** Why it cannot be chosen. */
    refusal?: string;
}

/**
 * How a database stands on the server that is to have it. Without a server only a file is possible. `guest`
 * is why the server of the site cannot use one on another server, and `none` why there is no server.
 */
export function databaseCard(
    kind: NewDatabase,
    host: DatabaseHost | undefined,
    project?: Project | null,
    guest?: DatabaseRefusals,
    none = 'This project has no database server that is ready.',
): DatabaseCard {
    if (kind === 'sqlite') return { kind, state: 'file' };
    if (!host) return { kind, state: 'new', refusal: none };
    const program = host.programs.find((program) => program.kind === kind && program.state !== 'failed');
    if (program?.state === 'unknown') {
        return {
            kind,
            state: 'unknown',
            refusal: host.refusals[kind] ?? 'Unknown database program state. Update Sokmo to continue.',
        };
    }
    const refusal = driverRefusal(kind, project) ?? guest?.[kind] ?? host.refusals[kind];
    if (program) return { kind, state: program.state === 'ready' ? 'ready' : 'installing', program, refusal };
    return { kind, state: 'new', refusal };
}

/** What Sokmo can add to a server. One that is kept for a version gets no other. */
export function programsFor(programs: NewProgram[] | undefined, host: DatabaseHost | undefined) {
    const reserved = host?.reserved;
    return programs?.map((program) => {
        const versions = program.versions.filter(({ version }) => version === reserved?.version);
        const only = program.kind === reserved?.kind && versions.length > 0;
        return only ? { ...program, suggested: reserved.version, versions } : program;
    });
}

export const TABLE_LOCKED = 'A table is in use, for example by a migration. Try again in a minute.';

/** Sokmo says this before a person decides, and on the pages of the site. */
export const NO_BACKUPS = 'Sokmo does not back up SQLite yet.';

/** What a new program takes of the memory that is free when the others are busy. */
export function extraMemory(memory: ServerMemory | null | undefined, kind: NewDatabase) {
    const offered = memory && memoryWith(memory, kind).offered[0];
    if (!offered) return null;
    const { now, most } = offered;
    const taken = memory.programs.reduce((sum, program) => sum + program.most, memory.kept);
    const free = Math.max(memory.total - taken, most);
    const [from, to] = [formatGigabytes(now ?? 0), formatGigabytes(most)];
    // "0.2 GB" and "0.7 GB" are shorter as "0.2 to 0.7 GB".
    const [amount, unit] = [from.split(/\s/), to.split(/\s/)[1]];
    return {
        text: amount[1] === unit ? `${amount[0]} to ${to}` : `${from} to ${to}`,
        now: ((now ?? 0) / free) * 100,
        most: (most / free) * 100,
    };
}

/** "blog and api", "blog, api and 12 others". */
export function usedBy({ sites, used_by }: Pick<HostProgram, 'sites' | 'used_by'>): string {
    if (used_by <= 2) return formatList(sites.slice(0, 2));
    return `${sites.slice(0, 2).join(', ')} and ${plural(used_by - 2, 'other')}`;
}
