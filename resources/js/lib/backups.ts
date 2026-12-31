import type {
    Backup,
    BackupNight,
    BackupSite,
    DatabaseKind,
    NightState,
    StorageOption,
    TeamNights,
} from '@/types/models';
import type { SiteBackups } from '@/types/pages';

import { databaseNames } from './findings';
import { formatNumber, plural } from './format';
import type { Tone } from './status';

export const nightWords: Record<NightState, { label: string; tone: Tone }> = {
    saved: { label: 'saved', tone: 'ok' },
    tested: { label: 'saved and tested', tone: 'ok' },
    failed: { label: 'failed', tone: 'bad' },
    missed: { label: 'missed', tone: 'warn' },
    running: { label: 'running', tone: 'info' },
    due: { label: 'to come', tone: 'neutral' },
    unknown: { label: 'not known', tone: 'neutral' },
};

/** The order of a legend: what wants a look comes first. */
export const nightStates: NightState[] = ['failed', 'missed', 'running', 'saved', 'tested', 'due', 'unknown'];

const codes: Record<string, NightState> = {
    s: 'saved',
    t: 'tested',
    f: 'failed',
    m: 'missed',
    r: 'running',
    d: 'due',
    u: 'unknown',
};

export const nightsOf = (site: BackupSite): NightState[] =>
    Array.from(site.nights ?? '', (code) => {
        // Its server makes one first copy at a time, so for many sites nothing runs yet.
        if (code === 'r' && site.first === 'waiting') return 'due';
        return codes[code] ?? 'unknown';
    });

export const covered = (state: NightState | undefined) => state === 'saved' || state === 'tested';
const happened = (state: NightState) => state !== 'unknown' && state !== 'due';

/** Fewer than this are a number, not a picture. */
export const FEW_NIGHTS = 3;
export const enoughNights = (states: NightState[]) => states.filter(happened).length >= FEW_NIGHTS;

/** The place of the newest night whose copy should be there by now, or -1. */
export function lastNight(states: NightState[]): number {
    for (let index = states.length - 1; index >= 0; index -= 1) {
        if (states[index] !== 'due' && states[index] !== 'running') return index;
    }
    return -1;
}

/** How many of the newest nights in a row have no copy. */
export function nightsWithout(states: NightState[]): number {
    let count = 0;
    for (let index = lastNight(states); index >= 0 && ['failed', 'missed'].includes(states[index]); index -= 1) {
        count += 1;
    }
    return count;
}

/** What more there is to say about a night than its state. */
export function nightNote(night: BackupNight): string | null {
    if (night.copies > 0 && night.failed > 0) return `${plural(night.failed, 'other try', 'other tries')} failed`;
    if (night.copies > 1) return `${plural(night.copies, 'copy', 'copies')}, this is the newest`;
    if (night.failed > 1) return `${formatNumber(night.failed)} tries. ${night.reason ?? ''}`.trim();
    return night.reason ?? (night.state === 'missed' ? 'The schedule was on, but no copy was made.' : null);
}

/** The good copies up to this one, oldest first. */
export function sizesUpTo(backup: Backup, all: Backup[], most: number): Backup[] {
    const good = all
        .filter((other) => other.site_id === backup.site_id && other.status === 'succeeded' && other.bytes !== null)
        .filter((other) => other.created_at <= backup.created_at)
        .sort((a, b) => a.created_at.localeCompare(b.created_at));
    return good.slice(-most);
}

/** "2.1 times the size of the one before", or null when the size did not change clearly. */
export function sizeChange(now: number, before: number): string | null {
    const ratio = before > 0 ? now / before : 1;
    if (ratio >= 1.95) return `${formatNumber(ratio, 1)} times the size of the one before`;
    const percent = Math.round(Math.abs(ratio - 1) * 100);
    return percent < 20 ? null : `${formatNumber(percent)}% ${ratio > 1 ? 'larger' : 'smaller'} than the one before`;
}

/** The newest saved copy of the same site that is older than this one, and can be restored. */
export function olderCopy(than: Backup, all: Backup[]): Backup | undefined {
    return all
        .filter(
            (other) =>
                other.site_id === than.site_id &&
                other.status === 'succeeded' &&
                other.storage !== null &&
                other.created_at < than.created_at,
        )
        .sort((a, b) => b.created_at.localeCompare(a.created_at))[0];
}

/** Whether a name on the server carries a time. The server writes it in UTC, the panel does not. */
export const carriesTime = (name: string) => /\d{8}[-_]\d{6}(?!\d)/.test(name);

/** How a site stands after last night. Every number on the team's page counts these. */
export type SiteGroup = 'other' | 'failed' | 'missed' | 'agent' | 'unplanned' | 'first' | 'covered';

/** What wants a look comes first. */
export const siteGroups: SiteGroup[] = ['other', 'failed', 'missed', 'agent', 'unplanned', 'first', 'covered'];

/** The mark of a group is the one its last night has. */
export const groupMark: Record<SiteGroup, NightState> = {
    other: 'failed',
    failed: 'failed',
    missed: 'missed',
    agent: 'unknown',
    unplanned: 'unknown',
    first: 'due',
    covered: 'saved',
};

export function groupOf(site: BackupSite): SiteGroup {
    // Its copies are fine, but they are not of the database that the app uses.
    if (site.other_database) return 'other';
    const states = nightsOf(site);
    const last = states[lastNight(states)];
    if (covered(last)) return 'covered';
    if (last === 'failed' || last === 'missed') return last;
    if (site.needs_agent) return 'agent';
    return site.every === 'off' ? 'unplanned' : 'first';
}

export function countGroups(sites: BackupSite[]): Record<SiteGroup, number> {
    const counts = { other: 0, failed: 0, missed: 0, agent: 0, unplanned: 0, first: 0, covered: 0 };
    sites.forEach((site) => (counts[groupOf(site)] += 1));
    return counts;
}

/** How many of these have no copy although one was due. */
export const troubled = (states: NightState[]) =>
    states.filter((state) => state === 'failed' || state === 'missed').length;

/** `test`: there is a copy, but it does not restore. */
type CauseKey = Exclude<SiteGroup, 'covered'> | 'test';

const causeOrder: CauseKey[] = ['other', 'failed', 'test', 'missed', 'agent', 'unplanned', 'first'];

export interface Cause {
    key: string;
    kind: CauseKey;
    /** Why, in the words of the server, when it said anything. */
    reason: string | null;
    sites: BackupSite[];
}

/** The sites without a copy from last night, together with others that have the same cause. */
export function causesOf(sites: BackupSite[], nights: TeamNights): Cause[] {
    const causes = new Map<string, Cause>();
    const add = (kind: CauseKey, reason: string | null, site: BackupSite) => {
        const key = reason === null ? kind : `${kind}:${reason}`;
        const cause = causes.get(key) ?? { key, kind, reason, sites: [] };
        cause.sites.push(site);
        causes.set(key, cause);
    };
    for (const site of sites) {
        if (site.test_failed) add('test', site.test_failed, site);
        const kind = groupOf(site);
        if (kind === 'covered') continue;
        const bad = kind === 'failed' || kind === 'missed';
        const reason = bad
            ? (reasonOf(site, lastNight(nightsOf(site)), nights) ??
              (site.needs_agent ? `${site.needs_agent.name} needs the Sokmo agent first.` : null))
            : null;
        add(kind, reason, site);
    }
    return [...causes.values()].sort(
        (a, b) => causeOrder.indexOf(a.kind) - causeOrder.indexOf(b.kind) || b.sites.length - a.sites.length,
    );
}

export function reasonOf(site: BackupSite, night: number, nights: TeamNights): string | null {
    const found = site.night_reasons?.find(([index]) => index === night);
    if (!found) return null;
    return typeof found[1] === 'string' ? found[1] : (nights.reasons[found[1]] ?? null);
}

/** The worst of many states, for one mark that stands for several sites. */
export function worst(states: NightState[]): NightState {
    for (const state of ['failed', 'missed', 'running', 'saved', 'tested', 'due'] as const) {
        if (states.includes(state)) return state;
    }
    return 'unknown';
}

/** "MySQL 9.7.4": the program that made a copy, as far as the server said. */
export const madeBy = ({ program, postgres_version, release }: Backup): string =>
    [databaseNames[program], postgres_version ?? release].filter(Boolean).join(' ');

/** "MySQL 9.7": the oldest version that reads a copy. */
export const readBy = (backup: Backup): string =>
    madeBy({ ...backup, release: backup.release?.split('.').slice(0, 2).join('.') ?? null });

// Database programs, logins and templates reserved in sokmo-engine/src/target.rs.
const reserved = new Set([
    'root',
    'sokmo',
    'sokmo-panel',
    'postgres',
    'mysql',
    'mariadb',
    'redis',
    'valkey',
    'template0',
    'template1',
    'public',
    'none',
    'all',
    'user',
    'current_user',
    'session_user',
    'current_role',
]);

/** A name as Sokmo gives it to the database of a site. With `_restored` it still fits the 63 letters of PostgreSQL. */
export const isDatabaseName = (name: string) =>
    /^[a-z_][a-z0-9_-]{0,53}$/.test(name) && !name.startsWith('pg_') && !reserved.has(name);

const plain = /^[\w.-]+$/;

/** One word of a shell command. */
export const word = (value: string) => (plain.test(value) ? value : `'${value.replaceAll("'", `'\\''`)}'`);

const openCopy = (file: string, to: string) => `age --decrypt -i sokmo-backup-key.txt -o ${to} ${word(file)}`;

/*
 * The commands that restore a copy without Sokmo. To make the database and to read into it is one command, joined
 * with `&&`: a dump of MySQL drops the tables that it brings, so it may only reach a database that was made a moment
 * ago. docs/backups.md has the same commands, and a test compares them.
 */

const postgresDump = (name: string) => `${name}.dump`;

export const openPostgresCopy = (file: string, name: string) =>
    plain.test(name) ? openCopy(file, postgresDump(name)) : null;

/** PostgreSQL, for the database `name` of a site. Its login has the same name and has to own all of it. */
export function postgresByHand(file: string, name: string) {
    const [restored, before] = [`${name}_restored`, `${name}_before`];
    const dump = postgresDump(name);
    const make = 'createdb -T template0 -E UTF8';
    const read = '--no-owner --no-privileges --exit-on-error';
    const psql = 'sudo -u postgres psql -X';
    const login = `-c 'ALTER ROLE "${name}" LOGIN'`;
    /**
     * The login comes back in any case, also after an error. Without closing it, a worker connects again at once and
     * PostgreSQL refuses the new names. The names change together or not at all.
     */
    const swap = (away: string, back: string, after = '') =>
        [
            `${psql} -c 'ALTER ROLE "${name}" NOLOGIN'`,
            `-c "SELECT count(pg_terminate_backend(pid, 5000)) AS closed FROM pg_stat_activity WHERE datname IN ('${name}', '${back}')"`,
            `-c 'SET LOCAL lock_timeout = 10000; ALTER DATABASE "${name}" RENAME TO "${away}"; ALTER DATABASE "${back}" RENAME TO "${name}"${after}'`,
            login,
        ].join(' ');
    return {
        restored,
        before,
        dump,
        open: openCopy(file, dump),
        // A server can make its databases in another encoding, which this text would not fit.
        restore: `sudo -u postgres ${make} -O ${name} ${restored} && sudo -u postgres pg_restore --role=${name} ${read} -d ${restored} < ${dump} && echo RESTORED`,
        removeUnfinished: `sudo -u postgres dropdb ${restored}`,
        look: `sudo -u postgres psql -P pager=off -d ${restored} -c '\\dt+'`,
        switchOver: swap(before, restored, `; REVOKE ALL ON DATABASE "${name}" FROM PUBLIC`),
        owners: `${psql} -c '\\l'`,
        login: `${psql} ${login}`,
        goBack: swap(restored, before),
        remove: `sudo -u postgres dropdb ${before}`,
        /** On a computer without Sokmo, where the login of the site does not exist. */
        elsewhere: `${make} ${restored} && pg_restore ${read} -d ${restored} ${dump} && echo RESTORED`,
    };
}

export function mysqlByHand(program: Exclude<DatabaseKind, 'postgresql'>, file: string, name: string) {
    const restored = word(`${name}_restored`);
    return {
        open: openCopy(file, 'restore.sql.gz'),
        // SQL needs marks of its own around a name with a dash.
        restore: `${program} -e 'CREATE DATABASE \`${restored}\` CHARACTER SET utf8mb4' && gunzip -c restore.sql.gz | ${program} --binary-mode ${restored}`,
    };
}

/** Where a new schedule sends its copies: the place of the last one, or else the first connection. */
export const planPlace = ({ plan, storage }: Pick<SiteBackups, 'plan' | 'storage'>): StorageOption | undefined =>
    storage.find(({ id }) => id === plan?.storage) ?? storage[0];

export const placeName = ({ name, bucket }: StorageOption) => `${name} (${bucket})`;
