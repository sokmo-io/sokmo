import type { Backup, BackupSite, FirstCopy } from '@/types/models';
import type { SiteBackups } from '@/types/pages';

import { nightsWithout } from './backups';

const active = (backup: Backup) => backup.status === 'queued' || backup.status === 'running';

/** The first copy of a site while there is no other one to rely on. */
export interface FirstRun {
    /** `making`: it is copied or opened now. */
    state: 'making' | 'failed' | 'stopped';
    copy: Backup;
    /** The schedule has a second try in line. It waits at least until then. */
    retry: Backup | null;
    /** Sokmo opens it too. A copy without a schedule waits for a person to ask for that. */
    opens: boolean;
}

export function firstRunOf({ rows, last_good, tests }: SiteBackups): FirstRun | null {
    const [newest] = rows;
    if (!newest) return null;
    const opens = newest.first;
    if (last_good === null) {
        if (newest.status === 'queued' && newest.start_after !== null && newest.first_try !== null) {
            // It goes the same way as the first one, and knows why that failed. Another row can be in between.
            const failed: Backup = { ...newest, ...newest.first_try, status: 'failed' };
            return { state: 'failed', copy: failed, retry: newest, opens };
        }
        if (active(newest)) return { state: 'making', copy: newest, retry: null, opens };
        if (newest.status === 'failed') return { state: 'failed', copy: newest, retry: null, opens };
        if (newest.status === 'stopped') return { state: 'stopped', copy: newest, retry: null, opens };
        return null;
    }
    const opening = opens && last_good.id === newest.id && newest.tested_at === null && tests.running !== null;
    // With an older copy beside it, the page shows how that one is.
    const only = rows.filter(({ status }) => status === 'succeeded').length === 1;
    return opening && only ? { state: 'making', copy: newest, retry: null, opens } : null;
}

/**
 * What the page says first. Safe needs three facts: the copy is outside the server, one was opened with
 * every table in it, and the key that opens it was downloaded. When one is missing, it is named.
 */
export type Safety =
    | 'none'
    | 'other'
    /** One did not restore, and none did since. A test that could not run changes nothing. */
    | 'broken'
    /** Nights without a copy, or no good one for days. */
    | 'missing'
    | 'outside'
    | 'key'
    | 'unopened'
    /** No copy was opened for three weeks. */
    | 'overdue'
    /** New copies do not come by themselves. */
    | 'unplanned'
    | 'safe';

export function safetyOf(backups: SiteBackups): Safety {
    const { last_good, tests, plan, nights, backup_key } = backups;
    if (backups.other_database) return 'other';
    const states = nights.map((night) => night.state);
    if (last_good === null) return 'none';
    // First, because then perhaps no copy works. The page names a night without one beside it.
    if (tests.failed) return 'broken';
    if (nightsWithout(states) > 0 || plan?.failing || plan?.state === 'problem') return 'missing';
    if (last_good.storage === null) return 'outside';
    if (!backup_key?.downloaded_at) return 'key';
    if (tests.passed === null) return 'unopened';
    if (tests.overdue) return 'overdue';
    if (plan === null || plan.every === 'off') return 'unplanned';
    return 'safe';
}

/** Whether every copy is from today, so that nothing can be said about last night. */
export function firstDay(nights: ReadonlyArray<ReadonlyArray<string>>): boolean {
    return nights.every((states) => states.slice(0, -1).every((state) => state === 'unknown' || state === 'due'));
}

const working: FirstCopy[] = ['copying', 'opening'];
const unfinished: FirstCopy[] = ['waiting', 'copying', 'sent', 'opening'];
export const firstUnfinished = (site: BackupSite) => site.first !== undefined && unfinished.includes(site.first);

/** The order of the marks of one server: what is done, what it works on, what waits. */
const order: FirstCopy[] = ['opened', 'unopened', 'failed', 'sent', 'opening', 'copying', 'waiting'];

export interface ServerRun {
    id: string;
    name: string;
    provider: string;
    sites: BackupSite[];
    opened: number;
    waiting: number;
    now: BackupSite | null;
}

/** The first copies that are being made, by server. All sites of one choice belong to it, also those that are done. */
export function firstRuns(sites: BackupSite[]): ServerRun[] {
    const moments = new Set(sites.filter(firstUnfinished).map((site) => site.first_since));
    const servers = new Map<string, BackupSite[]>();
    for (const site of sites) {
        if (!site.first || !moments.has(site.first_since)) continue;
        const id = site.first_on?.id ?? site.server_id;
        const of = servers.get(id);
        if (of) of.push(site);
        else servers.set(id, [site]);
    }
    return [...servers]
        .map(([id, of]) => ({
            id,
            name: of[0].first_on?.name ?? of[0].server,
            provider: of[0].first_on?.provider ?? 'custom',
            sites: of.toSorted((a, b) => order.indexOf(a.first!) - order.indexOf(b.first!)),
            opened: of.filter(({ first }) => first === 'opened').length,
            waiting: of.filter(({ first }) => first === 'waiting').length,
            now: of.find(({ first }) => working.includes(first!)) ?? null,
        }))
        .sort(
            (a, b) =>
                // A server that is done does not hide one that works.
                Number(b.sites.some(firstUnfinished)) - Number(a.sites.some(firstUnfinished)) ||
                a.name.localeCompare(b.name, undefined, { numeric: true }),
        );
}

/**
 * About how many minutes are left, by what each server did so far, or null while that says too little. The
 * servers work beside each other, so the slowest one decides.
 */
export function minutesLeft(servers: ServerRun[], now: number): number | null {
    let most = 0;
    for (const { sites } of servers) {
        const left = sites.filter(firstUnfinished).length;
        const done = sites.length - left;
        if (left === 0) continue;
        const since = Math.min(...sites.map((site) => Date.parse(site.first_since ?? '')));
        const took = now - since;
        if (done === 0 || !(took > 0)) return null;
        most = Math.max(most, (took / done) * left);
    }
    return Math.max(1, Math.round(most / 60_000));
}
