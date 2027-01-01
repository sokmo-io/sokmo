import type { StepState } from '@/components/Steps';
import { partName } from '@/components/icons/Chips';
import type { SiteDetail } from '@/types/models';
import type {
    RedisChange,
    RedisNow,
    RedisPlace,
    RedisPlaces,
    RedisSetting,
    RedisUncounted,
    RedisWaiting,
    RedisWhy,
    RedisWrote,
    SiteRedis,
} from '@/types/redis';

import { formatList, plural } from './format';

export type RedisSite = Pick<
    SiteDetail,
    | 'id'
    | 'name'
    | 'runtime'
    | 'favicon_url'
    | 'server_name'
    | 'server_ip'
    | 'database_kind'
    | 'queues'
    | 'horizon'
    | 'setup_status'
>;

export const PLACES: RedisPlace[] = ['cache', 'queue', 'sessions'];
export const placeLabel: Record<RedisPlace, string> = { cache: 'Cache', queue: 'Queue', sessions: 'Sign-ins' };

/** From here on the page asks for more room. */
export const HIGH = 0.8;
/** How long a change that is over still says something. */
const TELLS_DAYS = 3;

export type KnownChange = { [K in keyof RedisChange]: Exclude<RedisChange[K], 'unknown'> };

export const knownChange = (change?: RedisChange | null): change is KnownChange =>
    !!change && change.kind !== 'unknown' && change.step !== 'unknown' && change.state !== 'unknown';

export const isOpen = (change?: RedisChange | null) =>
    knownChange(change) && (change.state === 'queued' || change.state === 'running');

/** One that only a newer version can read, and that has not ended. After its end, what the server says counts. */
export const isForeign = (change?: RedisChange | null) => !!change && !change.finished_at && !knownChange(change);

/** The last change, while its end is news. */
export function newsOf(change: RedisChange | null | undefined, now: number): KnownChange | null {
    if (!knownChange(change) || !change.finished_at || !(change.error || change.note)) return null;
    return now - Date.parse(change.finished_at) < TELLS_DAYS * 86_400_000 ? change : null;
}

/** What stands on the page for a value that nobody may read there. */
export const secretWord = (key: string) => (key === 'REDIS_PASSWORD' ? 'A password' : 'A secret');

/** The limit as the server says it. The panel's own one can be older, after a change without an answer. */
export function limitOf(page: SiteRedis, now?: RedisNow | null): number {
    const bytes = now?.status?.limit_bytes;
    return bytes ? Math.round(bytes / 1_048_576) : (page.redis?.limit_mb ?? 0);
}

export interface Keeper {
    name: string;
    /** The mark of a product, when it has one. */
    part?: string;
}

/** The name of a place, by the value of its setting. Without one, Laravel uses the database. */
export function keeper(value: string | null | undefined, site: Pick<RedisSite, 'database_kind'>): Keeper {
    const database = site.database_kind ?? 'postgresql';
    switch (value ?? 'database') {
        case 'database':
            return { name: partName(database), part: database };
        case 'redis':
            return { name: 'Redis', part: 'redis' };
        case 'file':
            return { name: 'Files on the server' };
        case 'cookie':
            return { name: 'Cookies' };
        case 'sync':
            return { name: 'No queue' };
        case 'array':
            return { name: 'Nowhere' };
        default:
            return { name: String(value) };
    }
}

const SECRET_PLACE = 'Marked secret';

/** Where the site keeps this now, and where it would be on the other side of the choice. */
export function sidesOf(page: SiteRedis, place: RedisPlace, site: Pick<RedisSite, 'database_kind'>) {
    const key = { cache: 'CACHE_STORE', queue: 'QUEUE_CONNECTION', sessions: 'SESSION_DRIVER' }[place];
    const line = page.settings[place].find((setting) => setting.key === key);
    const redis = keeper('redis', site);
    if (page.places[place]) return { now: redis, other: keeper(line?.new, site) };
    // Somebody marked this setting as Secret, so its value is not on the page.
    return { now: line?.hidden ? { name: SECRET_PLACE } : keeper(line?.now, site), other: redis };
}

/** What somebody chose for an addition that did not come to its end. */
export const chosenBefore = (page: SiteRedis, change?: RedisChange | null) =>
    page.redis !== null && change?.kind === 'add' && (change.state === 'failed' || change.state === 'unknown')
        ? change.places
        : undefined;

/**
 * What "Add Redis" does: the cache moves at once, and the rest stays where it is. When the last addition did not come to
 * its end, it is what somebody chose then. A queue that cannot move now, or whose jobs nobody would take, stays too.
 */
export function placesOnAdd(page: SiteRedis, change?: RedisChange | null, now?: RedisNow | null): RedisPlaces {
    const chosen = chosenBefore(page, change) ?? { cache: true, queue: false, sessions: false };
    const moves =
        !page.queue_elsewhere &&
        !page.queue_blocked &&
        page.unwatched === null &&
        (!now || now.waiting.state === 'none');
    return {
        cache: page.places.cache || chosen.cache,
        queue: page.places.queue || (chosen.queue && moves),
        sessions: page.places.sessions || chosen.sessions,
    };
}

/** The places that are others than now. A request names only these. */
export const changedPlaces = (page: SiteRedis, to: RedisPlaces): Partial<RedisPlaces> =>
    Object.fromEntries(PLACES.filter((place) => page.places[place] !== to[place]).map((place) => [place, to[place]]));

/** The lines that a change of these places writes. */
export function linesFor(page: SiteRedis, to: RedisPlaces): RedisSetting[] {
    return [
        ...page.settings.connection,
        ...PLACES.filter((place) => page.places[place] !== to[place]).flatMap((place) => page.settings[place]),
    ];
}

/** The settings that a person chose and that get another value. Somebody has to agree first. */
export const yourLines = (lines: RedisSetting[]) => lines.filter((line) => line.why === 'your_value');

export interface Kept {
    keeper: Keeper;
    places: RedisPlace[];
}

/** The three by the place that keeps them. */
export function keptBy(page: SiteRedis, site: Pick<RedisSite, 'database_kind'>, to?: RedisPlaces): Kept[] {
    const groups: Kept[] = to ? [{ keeper: keeper('redis', site), places: [] }] : [];
    for (const place of PLACES) {
        const { now } = sidesOf(page, place, site);
        const at = to?.[place] ? keeper('redis', site) : now;
        const group = groups.find(({ keeper: known }) => known.name === at.name);
        if (group) group.places.push(place);
        else groups.push({ keeper: at, places: [place] });
    }
    return groups;
}

export const listPlaces = (places: RedisPlace[]) => {
    const words = formatList(places.map((place) => placeLabel[place].toLowerCase()));
    return words.charAt(0).toUpperCase() + words.slice(1);
};

export const whyWords: Record<RedisWhy, string> = {
    example_address: 'It was the example address from Laravel. Nothing of your site is there.',
    example_login: 'It belonged to the old address. This Redis needs no password.',
    fixed_prefix: 'It stays the same when your app gets another name, so the app finds its data again.',
    long_jobs: 'Long jobs keep the time that you gave them.',
    same_queue: 'The queue keeps its name, so your workers find the jobs.',
    your_value: 'You set this yourself. Redis needs another value here.',
};

/** Before and after are one list for the page, whether Sokmo wrote the lines already or not. */
export const asLines = (lines: Array<RedisSetting | RedisWrote>) =>
    lines.map((line) => ({
        key: line.key,
        hidden: line.hidden,
        why: line.why,
        was: 'was' in line ? line.was : line.now,
        value: 'was' in line ? line.value : line.new,
        valueHidden: 'was' in line ? line.value_hidden : line.new_hidden,
    }));

/** Who does the jobs of an app with Horizon in it, while nobody chose that. */
export const horizonWords = (site: Pick<RedisSite, 'queues'>, news = false) =>
    `The usual workers do the jobs${news ? ' at first' : ''}, and look only at the queue ${formatList(
        site.queues?.length ? site.queues : ['default'],
    )}. ${
        news
            ? 'If your app uses more, name them under Advanced. Once the site runs, you can choose Horizon in Settings.'
            : 'In Settings you can name more, or choose Horizon.'
    }`;

/** Horizon needs the queue where it is. */
export const HORIZON_HOLDS = 'Horizon does the jobs, and it needs them in Redis.';

const uncountedWords: Record<RedisUncounted, string> = {
    other_redis: 'Its jobs may be in a Redis that Sokmo did not make, so Sokmo cannot count them.',
    other_queue: 'Your site uses a queue of its own, and Sokmo cannot count its jobs.',
    sqlite_file: 'The jobs are in the SQLite file, and Sokmo cannot count them there.',
    other_database: 'The jobs may be in another database, so Sokmo cannot count them.',
    no_answer: 'The server does not say now how many jobs wait.',
    redis_stopped: 'Redis does not run, so nobody can count its jobs.',
    too_many: 'Redis holds so much that the server could not count the jobs in time.',
};

/** Whether the queue can move now, and what to say below its name. Undefined while the server is asked. */
export function queueNews(waiting: RedisWaiting | undefined, now: Keeper): { moves: boolean; words?: string } {
    if (!waiting) return { moves: false };
    switch (waiting.state) {
        case 'none':
            return {
                moves: true,
                words:
                    now.name === 'No queue'
                        ? 'Jobs run at once, while the visitor waits.'
                        : now.name === SECRET_PLACE
                          ? 'No jobs are waiting.'
                          : `No jobs are waiting in ${now.name}.`,
            };
        case 'some':
            return {
                moves: false,
                words: `${plural(waiting.jobs, 'job')}${now.name === SECRET_PLACE ? '' : ` in ${now.name}`} ${waiting.jobs === 1 ? 'is' : 'are'} not done yet. ${
                    now.name === 'Redis'
                        ? `Redis keeps ${waiting.jobs === 1 ? 'it' : 'them'} even when full.`
                        : `Move the queue once ${waiting.jobs === 1 ? 'it is' : 'they are'}.`
                }`,
            };
        case 'unknown':
            return { moves: false, words: uncountedWords[waiting.why] };
    }
}

export interface Answer {
    tone: 'ok' | 'warn' | 'bad' | 'neutral' | 'busy';
    title: string;
    text: string;
}

export interface Seen {
    page: SiteRedis;
    change?: RedisChange | null;
    /** Undefined while the server is asked, null when it did not answer. */
    now?: RedisNow | null;
    site: Pick<RedisSite, 'name' | 'server_name' | 'setup_status'>;
    /** The current time in milliseconds. */
    clock: number;
}

/** Whether Redis is filled so far that new data soon has no room. */
export function isHigh(now?: RedisNow | null): boolean {
    const { used_bytes: used, limit_bytes: limit } = now?.status ?? {};
    return Boolean(used && limit && used >= limit * HIGH);
}

/**
 * Its first setup was cut off before it ran. The same request again ends that work. One that runs now only did not answer
 * at that moment, and Sokmo notes its version within a minute.
 */
export const isHalfAdded = (page: SiteRedis, now?: RedisNow | null) =>
    page.redis !== null && !page.redis.unsure && page.redis.version === null && !now?.status?.running;

/** Before the queue moves to a place where nobody would take its new jobs. */
export const unwatchedWords = (queue: string, site: Pick<RedisSite, 'queues'>) => {
    const workers = `your workers look only at ${formatList(site.queues ?? [])}`;
    // Its name is a secret, or only the app can read it.
    return ['DB_QUEUE', 'REDIS_QUEUE'].includes(queue)
        ? `${queue} on the page Environment says where your app puts new jobs, but Sokmo cannot show that name here, and ${workers}. In another queue those jobs would wait. Compare the two names first.`
        : `Your app puts new jobs in the queue ${queue}, and ${workers}. Those jobs would wait. Name that queue in Settings first.`;
};

/** Why the queue has no way to Redis. */
export const ELSEWHERE =
    'REDIS_QUEUE_CONNECTION names a connection of your app, and Sokmo cannot tell which Redis it leads to. To move the queue to Redis, take that line out on the page Environment.';

/** Why the server cannot have this Redis, whatever the site is. */
export const cannot = (page: SiteRedis) =>
    page.agent ? 'agent' : (page.unfit ?? (page.highest === null ? 'room' : null));

/** What the server left half done, and who finishes it. */
function halfDone({ page, change, now, site, clock }: Seen): Answer | null {
    const server = site.server_name ?? 'The server';
    if (now?.status?.removing)
        return {
            tone: 'warn',
            title: 'Redis is not deleted yet.',
            text: `${server} was cut off while it deleted it. Sokmo finishes this by itself, and until then Redis keeps its room there.`,
        };
    if (isHalfAdded(page, now))
        return {
            tone: 'warn',
            title: 'The setup of Redis is not finished.',
            text:
                newsOf(change, clock)?.error ??
                `${server} was cut off before Redis ran. Finish the setup, or remove Redis.`,
        };
    return null;
}

/** One that gives no answer may only be busy. The server knows whether it runs. */
const silent = ({ stopped }: NonNullable<RedisNow['status']>, site: Pick<RedisSite, 'name'>): Answer =>
    stopped
        ? {
              tone: 'bad',
              title: 'Redis does not run.',
              text: `The server tries to start it again every second. Until it runs, ${site.name} cannot reach what it keeps there.`,
          }
        : {
              tone: 'warn',
              title: 'Redis does not answer.',
              text: 'It may only be busy. Sokmo asks again by itself.',
          };

function works({ page, change, now, site, clock }: Seen): Answer {
    if (page.redis?.unsure)
        return {
            tone: 'warn',
            title: 'Sokmo does not know yet what the server has.',
            text:
                newsOf(change, clock)?.error ??
                'It did not say how the last change ended. Sokmo asks it every minute, and until then nothing here can change.',
        };
    if (now === undefined) return { tone: 'neutral', title: 'Reading Redis…', text: '' };
    if (!now?.status)
        return {
            tone: 'warn',
            title: 'Sokmo cannot read Redis now.',
            text: 'The server did not answer. Your site uses its Redis without Sokmo, so this alone breaks nothing.',
        };
    if (!now.status.running) return silent(now.status, site);
    if (!page.connected)
        return {
            tone: 'warn',
            title: `Redis runs, but ${site.name} does not use it.`,
            text: newsOf(change, clock)?.error ?? 'The settings of the site do not lead to it.',
        };
    if (isHigh(now)) {
        const jobs = page.places.queue ? (now.status.jobs ?? 0) : 0;
        return {
            tone: 'warn',
            title: 'Redis is almost full.',
            text: `${jobs ? `${plural(jobs, 'job')} ${jobs === 1 ? 'is' : 'are'} not done yet. ` : ''}Raise the limit to make room for new ${jobs ? 'jobs' : 'data'}.`,
        };
    }
    const uses = { cache: 'saved answers', queue: 'background jobs', sessions: 'sign-ins' };
    const kept = PLACES.filter((place) => page.places[place]).map((place) => uses[place]);
    return {
        tone: 'ok',
        title: 'Redis is running.',
        text: kept.length
            ? `${site.name} keeps ${formatList(kept)} there${page.places.cache ? ', so pages load faster' : ''}.`
            : 'Your code can keep anything there.',
    };
}

function missing({ page, change, site, clock }: Seen): Answer {
    const server = site.server_name ?? 'The server';
    switch (cannot(page)) {
        case 'agent':
            return {
                tone: 'warn',
                title: `${server} needs an update first.`,
                text: page.agent?.has
                    ? `Redis needs sokmo-agent ${page.agent.needs}, and this server has ${page.agent.has}. It installs the new one by itself, within about a day.`
                    : 'Redis needs the Sokmo agent, and Sokmo still signs in to this server as root.',
            };
        case 'own_redis':
            return {
                tone: 'ok',
                title: `${site.name} uses a Redis of its own.`,
                text: 'Sokmo did not make it, and leaves it alone.',
            };
        case 'one_database':
            return {
                tone: 'warn',
                title: 'Two settings have to change first.',
                text: 'REDIS_DB and REDIS_CACHE_DB lead to the same place, so clearing the cache would delete jobs and sign-ins too. Give them two different numbers, and leave a number out of REDIS_URL.',
            };
        case 'one_connection':
            return {
                tone: 'warn',
                title: 'The cache needs a connection of its own.',
                text: 'It would use the same connection of Redis as the queue or the sign-ins, so clearing the cache would delete them too.',
            };
        case 'not_built_with_redis':
            return {
                tone: 'warn',
                title: 'This app is built without Redis.',
                text: 'Add the feature “redis” to laravel-rust in Cargo.toml and deploy, then come back.',
            };
        case 'room':
            return {
                tone: 'warn',
                title: `${server} has no room for one more Redis.`,
                text: `Every Redis there together may have ${page.room.most ?? 0} MB, so that the sites keep enough memory. The other sites have ${page.room.others} MB of it, and one needs at least ${page.least} MB.`,
            };
    }
    const failed = newsOf(change, clock);
    if (failed?.kind === 'add' && failed.state === 'failed')
        return { tone: 'bad', title: 'Redis was not added.', text: failed.error ?? '' };
    return {
        tone: 'neutral',
        title: 'Your site works without Redis.',
        text: 'Add it if your code uses it, for faster pages, background jobs or data of its own.',
    };
}

const busyWords: Record<KnownChange['kind'], (name: string, limit: number | null) => [string, string]> = {
    add: (name) => ['Redis is being added.', `${name} goes on working. You can leave this page.`],
    limit: (_, limit) => [`The limit is changing to ${limit} MB.`, 'Redis keeps what is in it.'],
    move: (name) => [`${name} is moving its data.`, 'The app restarts for a moment.'],
    remove: (name) => ['Redis is being removed.', `First ${name} stops using it, then the server deletes it.`],
};

/** The one sentence at the top of the page. */
export function answerOf(seen: Seen): Answer {
    const { page, change, site } = seen;
    if (isForeign(change))
        return { tone: 'neutral', title: 'Unknown', text: 'Update Sokmo to see how the Redis change went.' };
    if (knownChange(change) && isOpen(change)) {
        if (change.step === 'undo')
            return { tone: 'busy', title: 'The old settings are going back.', text: change.error ?? '' };
        if (change.step === 'setup' && site.setup_status === 'failed')
            return {
                tone: 'warn',
                title: 'The setup of the site did not work, so Redis waits.',
                text: 'Repair what the message above says, and press Retry setup. Then Sokmo adds Redis by itself.',
            };
        if (change.step === 'setup')
            return {
                tone: 'neutral',
                title: 'Redis comes after the setup of the site.',
                text: change.error ?? 'Sokmo adds it by itself. There is nothing for you to do.',
            };
        const [title, text] = busyWords[change.kind](site.name, change.limit_mb);
        return { tone: 'busy', title, text: change.error ?? text };
    }
    return page.redis ? (halfDone(seen) ?? works(seen)) : missing(seen);
}

/** The three steps of the setup, while one runs. */
export function setupStates(change?: RedisChange | null): StepState[] | null {
    if (!knownChange(change) || change.kind !== 'add' || !isOpen(change)) return null;
    switch (change.step) {
        case 'setup':
            return ['pending', 'pending', 'pending'];
        case 'server':
            return ['running', 'pending', 'pending'];
        case 'environment':
            // The settings and the restart are one piece of work on the server.
            return ['ok', 'running', 'running'];
        case 'undo':
            return ['ok', 'rolled-back', 'running'];
    }
}

/** What stops the removal now. The server counts once more before it deletes anything. */
export function jobsInRedis(page: SiteRedis, now?: RedisNow | null): number {
    if (now?.status?.jobs) return now.status.jobs;
    return page.places.queue && now?.waiting.state === 'some' ? now.waiting.jobs : 0;
}
