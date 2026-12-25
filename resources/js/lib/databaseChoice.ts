import { databaseNames, type AppDatabase, type Project } from '@/lib/findings';
import { formatGigabytes, formatList, plural } from '@/lib/format';
import type { DatabaseHost, HostProgram, Runtime } from '@/types/models';
import type { ServerMemory } from '@/types/pages';

/** What a new site can have its data in. */
export type NewDatabase = 'mysql' | 'postgresql' | 'sqlite';

export const newDatabaseNames: Record<NewDatabase, string> = {
    mysql: databaseNames.mysql,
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
 * app does not say, it is what most people use: MySQL for PHP, PostgreSQL for Rust and Go.
 */
export function suggestedDatabase(project: Project | null | undefined, runtime: Runtime | null): AppDatabaseWish {
    const kind = runtime === 'php' ? 'mysql' : 'postgresql';
    const usual = runtime === 'php' ? 'Most Laravel apps on PHP use MySQL' : '';
    const { value = null, certainty, file = null } = project?.database ?? {};
    const says = { file, says: value };
    if (value === 'mysql') return { ...says, kind: 'mysql', reason: 'Your app uses it' };
    if (value === 'mariadb') return { ...says, kind: 'mysql', reason: 'MySQL is the closest to MariaDB' };
    if (value === 'postgresql') return { ...says, kind: 'postgresql', reason: 'Your app uses it' };
    if (value === 'sqlite' && certainty === 'found') return { ...says, kind: 'sqlite', reason: 'Your app uses it' };
    if (value === 'sqlite') return { ...says, kind, reason: usual || 'Every new Laravel app starts with SQLite' };
    if (value) return { ...says, kind, reason: `Sokmo has no ${databaseNames[value]}` };
    return { ...says, kind, reason: usual };
}

/**
 * The cards of the page. A Rust or Go app can open a SQLite file only when it is built with that driver,
 * and PHP on a server of Sokmo always can.
 */
export function offeredDatabases(project: Project | null | undefined, runtime: Runtime | null): NewDatabase[] {
    const sqlite = runtime === 'php' || project?.database.value === 'sqlite';
    return sqlite ? ['mysql', 'postgresql', 'sqlite'] : ['mysql', 'postgresql'];
}

/** One sentence when the app is not made for the chosen one. */
export function databaseWarning(
    project: Project | null | undefined,
    runtime: Runtime | null,
    kind: NewDatabase | null,
): string | null {
    const { value, certainty } = project?.database ?? {};
    if (!value || !kind || value === kind || (value === 'sqlite' && certainty !== 'found')) return null;
    const [made, chosen] = [databaseNames[value], newDatabaseNames[kind]];
    const madeFor = certainty === 'found' ? `is made for ${made}` : `is probably made for ${made}`;
    // Its driver is chosen when it is built, not in the environment.
    if (runtime !== 'php') return `Your app ${madeFor}, and needs another database driver for ${chosen}.`;
    return `Your app ${madeFor}. Run its tests on ${chosen} first.`;
}

export type CardState = 'ready' | 'installing' | 'new' | 'file';

export interface DatabaseCard {
    kind: NewDatabase;
    state: CardState;
    program?: HostProgram;
    /** Why it cannot be chosen. */
    refusal?: string;
}

/** How a database stands on the server that is to have it. Without a server only a file is possible. */
export function databaseCard(kind: NewDatabase, host: DatabaseHost | undefined): DatabaseCard {
    if (kind === 'sqlite') return { kind, state: 'file' };
    if (!host) return { kind, state: 'new', refusal: 'This project has no database server that is ready.' };
    const program = host.programs.find((program) => program.kind === kind && program.state !== 'failed');
    if (program) return { kind, state: program.state === 'ready' ? 'ready' : 'installing', program };
    return { kind, state: 'new', refusal: (kind === 'mysql' && host.refusal) || undefined };
}

export const TABLE_LOCKED = 'A table is in use, for example by a migration. Try again in a minute.';

/** Sokmo says this before a person decides, and on the pages of the site. */
export const NO_BACKUPS = 'Sokmo does not back up SQLite yet.';

/** What the new program takes of the memory that is free when the others are busy. */
export function extraMemory(memory: ServerMemory | null | undefined) {
    if (!memory?.offered) return null;
    const { now, most } = memory.offered;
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
