import { partName } from '@/components/icons/Chips';
import type {
    DiskOutlook,
    ServerDetail,
    ServerMarks,
    ServerProgram,
    ServerReading,
    ServerStatus,
    SiteUnit,
} from '@/types/models';

import type { ServerShowPageProps, StoppedDatabase } from '@/types/pages';

import { formatDate, formatList, formatNumber, formatPercent, plural, pluralWord } from './format';
import { siteCellState, type SiteCellState } from './siteState';
import type { StatusLook, Tone } from './status';

export type ServerTrouble =
    | 'silent'
    | 'database'
    | 'address'
    | 'disk'
    | 'down'
    | 'alerts'
    | 'slow'
    | 'failed'
    | 'mixed'
    | 'stale';

/** What decides it. A page counts its own sites; a list gets the numbers. */
interface Facts {
    silent: boolean;
    open_alerts?: string[];
    marks?: ServerMarks;
}

/** A server is measured every five minutes. After this, something is in the way. */
export const STALE_MS = 20 * 60_000;

export const isStale = (at: string) => Date.now() - Date.parse(at) > STALE_MS;

/**
 * What is wrong with a server that is set up, the worst first. Every page and list asks here. Updates that wait are
 * no trouble: the server installs them by itself.
 */
export function serverTrouble({ silent, open_alerts, marks }: Facts): ServerTrouble | null {
    if (silent) return 'silent';
    if (marks?.stopped?.length) return 'database';
    if (marks?.unreachable?.length) return 'address';
    if (marks?.disk_almost_full) return 'disk';
    if (marks?.down) return 'down';
    if (open_alerts?.length) return 'alerts';
    if (marks?.slow) return marks.failed ? 'mixed' : 'slow';
    if (marks?.failed) return 'failed';
    return marks?.measured_at && isStale(marks.measured_at) ? 'stale' : null;
}

export const troubleTone = (trouble: ServerTrouble) =>
    ['silent', 'database', 'address', 'disk', 'down'].includes(trouble) ? 'bad' : 'warn';

/** A server in a list is in one state: what its own page says, in fewer words. */
export type ListedState =
    | 'unknown'
    | 'unreachable'
    | 'failed'
    | 'database'
    | 'address'
    | 'disk'
    | 'down'
    | 'alerts'
    | 'look'
    | 'stale'
    | 'provisioning'
    | 'waiting'
    | 'ready';

const listed: Record<ServerTrouble, ListedState> = {
    silent: 'unreachable',
    database: 'database',
    address: 'address',
    disk: 'disk',
    down: 'down',
    alerts: 'alerts',
    slow: 'look',
    failed: 'look',
    mixed: 'look',
    stale: 'stale',
};

/** Problems first. */
export const listedLooks: Array<{ value: ListedState; label: string; tone: Tone }> = [
    { value: 'unreachable', label: 'Does not answer', tone: 'bad' },
    { value: 'failed', label: 'Setup failed', tone: 'bad' },
    { value: 'database', label: 'Database stopped', tone: 'bad' },
    { value: 'address', label: 'Database not reachable', tone: 'bad' },
    { value: 'disk', label: 'Disk almost full', tone: 'bad' },
    { value: 'down', label: 'Sites down', tone: 'bad' },
    { value: 'alerts', label: 'Open alerts', tone: 'warn' },
    { value: 'look', label: 'Sites need a look', tone: 'warn' },
    { value: 'stale', label: 'No new readings', tone: 'warn' },
    { value: 'provisioning', label: 'Setting up', tone: 'info' },
    { value: 'waiting', label: 'Waiting', tone: 'neutral' },
    { value: 'unknown', label: 'Unknown', tone: 'neutral' },
    { value: 'ready', label: 'Works', tone: 'ok' },
];

type Listed = Omit<Facts, 'silent'> & {
    status?: ServerStatus;
    /** A page has the time, the search only that it is so. */
    unreachable_since?: string | null;
    unreachable?: boolean;
};

export function listedOf(server: Listed): ListedState {
    const silent = Boolean(server.unreachable_since) || server.unreachable === true;
    if (!silent && server.status && server.status !== 'ready') return server.status;
    const trouble = serverTrouble({ ...server, silent });
    return trouble ? listed[trouble] : 'ready';
}

export const listedLook = (server: Listed) => listedLooks.find(({ value }) => value === listedOf(server))!;

/** How many of these sites have which trouble. */
export function countSites(sites: SiteUnit[]): Pick<ServerMarks, 'down' | 'slow' | 'failed'> {
    const states = sites.map(siteCellState);
    const count = (state: SiteCellState) => states.filter((each) => each === state).length;
    return { down: count('bad'), slow: count('warn'), failed: count('failed') };
}

export interface ServerAnswer {
    trouble: ServerTrouble | null;
    /** The few words beside the name, the same on every tab. */
    look: StatusLook;
    /** The sentence that starts the overview. */
    sentence: string;
    /** The sites it speaks of. */
    sites: SiteUnit[];
}

const DAY = 86_400;

/** A server that answers has a reading every five minutes. After an older one it may have started again. */
const UPTIME_MS = 6 * 60_000;

const lower = (name: string) => name.replace(/^(Memory|Disk)/, (word) => word.toLowerCase());

/** Such as "MySQL does not listen on 10.0.0.5". */
export const notListening = ({ kind, unreachable_on: on = [] }: Pick<ServerProgram, 'kind' | 'unreachable_on'>) =>
    `${partName(kind)} does not listen on ${formatList(on)}`;

/** The server answers, and one of the two does not take the key of the other. */
export const refusesSokmo = ({ connection_problem: problem }: Pick<ServerDetail, 'connection_problem'>) =>
    problem === 'host_key' || problem === 'key_refused';

/** How a server is, in words. */
export function serverAnswer(
    server: Pick<ServerDetail, 'name' | 'unreachable_since' | 'connection_problem' | 'open_alerts' | 'programs'>,
    sites: SiteUnit[],
    disk?: DiskOutlook | null,
    reading?: ServerReading | null,
    stopped: Pick<StoppedDatabase, 'kind' | 'runs'>[] = [],
): ServerAnswer {
    const of = (state: SiteCellState) => sites.filter((site) => siteCellState(site) === state);
    const [down, slow, failed] = [of('bad'), of('warn'), of('failed')];
    const alerts = server.open_alerts ?? [];
    const away = (server.programs ?? []).filter((program) => program.unreachable_on?.length);
    const trouble = serverTrouble({
        silent: Boolean(server.unreachable_since),
        open_alerts: alerts,
        marks: {
            ...countSites(sites),
            disk_almost_full: disk?.almost_full ?? false,
            stopped: stopped.map(({ kind }) => kind),
            unreachable: away.map(({ kind }) => kind),
            measured_at: reading?.at,
        },
    });
    const say = (label: string, sentence: string, about: SiteUnit[] = []): ServerAnswer => {
        const tone = trouble ? troubleTone(trouble) : 'ok';
        const icon = tone === 'ok' ? 'badge-up' : tone === 'bad' ? 'badge-failed' : 'badge-rolledback';
        return { trouble, look: { label, tone, icon }, sentence, sites: about };
    };

    switch (trouble) {
        case 'silent':
            return refusesSokmo(server)
                ? say('Cannot sign in', `Sokmo cannot sign in to ${server.name}`, down)
                : say('Does not answer', `${server.name} does not answer`, down);
        case 'database': {
            const names = formatList(stopped.map(({ kind }) => partName(kind)));
            const verb = pluralWord(stopped.length, 'does', 'do');
            const silent = stopped.some(({ runs }) => runs);
            return say(
                stopped.length > 1 ? 'Databases are down' : silent ? `${names} does not answer` : `${names} stopped`,
                `${names} ${verb} not ${silent ? 'answer' : 'run'}`,
                down,
            );
        }
        case 'address':
            return say('Database not reachable', formatList(away.map(notListening)), down);
        case 'disk':
            return say(
                'Disk almost full',
                disk?.full_at
                    ? `The disk is full around ${formatDate(disk.full_at)}`
                    : `The disk is ${formatPercent(disk?.used_percent)} full`,
                down,
            );
        case 'down': {
            const all = down.length === sites.length;
            const words = `${plural(down.length, 'site')} ${pluralWord(down.length, 'is', 'are')} down`;
            return say(
                all && down.length > 1 ? `All ${words}` : words,
                all
                    ? down.length === 1
                        ? `${down[0].name} is down`
                        : `All ${words}`
                    : `${formatNumber(down.length)} of ${plural(sites.length, 'site')} ${pluralWord(down.length, 'is', 'are')} down`,
                down,
            );
        }
        case 'alerts': {
            const verb = alerts.length === 1 ? 'needs' : 'need';
            return say(
                // Beside a name, on a phone too: a list of them is too long there.
                alerts.length === 1
                    ? `Works, ${lower(alerts[0])} needs a look`
                    : `Works, ${formatNumber(alerts.length)} readings are high`,
                `${formatList(alerts.map((name, i) => (i ? lower(name) : name)))} ${verb} a look`,
            );
        }
        case 'mixed': {
            const words = `${plural(slow.length + failed.length, 'site')} need a look`;
            return say(`Works, ${words}`, words, [...slow, ...failed]);
        }
        case 'slow': {
            const words = `${plural(slow.length, 'site')} ${pluralWord(slow.length, 'is', 'are')} slow`;
            return say(`Works, ${words}`, slow.length === 1 ? `${slow[0].name} is slow` : words, slow);
        }
        case 'failed':
            return say(
                `Works, ${plural(failed.length, 'deploy')} failed`,
                failed.length === 1
                    ? `The last deploy of ${failed[0].name} failed`
                    : `The last deploys of ${plural(failed.length, 'site')} failed`,
                failed,
            );
        case 'stale': {
            const minutes = Math.floor((Date.now() - Date.parse(reading!.at)) / 60_000);
            const time =
                minutes < 60
                    ? plural(minutes, 'minute')
                    : minutes < 48 * 60
                      ? plural(Math.floor(minutes / 60), 'hour')
                      : plural(Math.floor(minutes / 1440), 'day');
            return say('No new readings', `No readings for ${time}`);
        }
    }
    if (!reading) return say('Ready', 'Set up, and waiting for its first readings');
    const known = Date.now() - Date.parse(reading.at) < UPTIME_MS;
    const days = known ? Math.floor((reading.uptime_seconds ?? 0) / DAY) : 0;
    return say('Works', days > 0 ? `Works well, for ${plural(days, 'day')} without a restart` : 'Works well');
}

/** A failed check never takes the place of a known problem. */
export function overviewAnswer(page: ServerShowPageProps): ServerAnswer {
    const { server, sites, disk, reading, stopped, unchecked_databases: missed = [] } = page;
    const answer = serverAnswer(server, sites, disk, reading, stopped);
    if (answer.trouble || !missed.length) return answer;
    return {
        ...answer,
        look: { label: 'Database check failed', tone: 'warn', icon: 'badge-rolledback' },
        sentence: checkTitle(
            missed.map(({ kind }) => kind),
            server.name,
        ),
    };
}

export const checkTitle = (kinds: StoppedDatabase['kind'][], server: string) =>
    `Sokmo cannot check ${formatList(kinds.map((kind) => partName(kind)))} on ${server}`;
