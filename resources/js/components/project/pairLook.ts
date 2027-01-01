import type { Tone } from '@/lib/status';
import type { MakingPair, MakingServer } from '@/types/making';

/** What a pair of servers is waiting for, or how it ended. */
export type MakingLook =
    | 'working'
    | 'testing'
    | 'commands'
    | 'waits'
    | 'question'
    | 'check'
    | 'stopped'
    | 'broken'
    | 'untested'
    | 'connected';

/** Where one server of the two is. */
export type At =
    /** Its command is out, or a new one is needed. */
    | 'command'
    /** A check failed. Nothing was installed. */
    | 'check'
    /** Other programs run there, and somebody has to say what happens to them. */
    | 'question'
    /** Something else that only its own page can ask. */
    | 'page'
    | 'stopped'
    | 'setup'
    | 'ready';

export function placeInLife(server: MakingServer): At {
    if (server.failure) return 'stopped';
    if (server.status === 'ready') return 'ready';
    if (server.status !== 'waiting') return 'setup';
    if (server.droplet) return server.waits_for_you ? 'page' : 'setup';
    if (server.connection?.failures.length) return 'check';
    if (server.question) return 'question';
    return !server.connection || server.connection.reported ? 'page' : 'command';
}

/** Whether a server, or the database program on it, did not make it. */
export const stopped = (pair: MakingPair, role: 'app' | 'database') =>
    pair[role].failure !== null || (role === 'database' && pair.problem === 'database');

const moves = (server: MakingServer) =>
    server.failure === null && !server.waits_for_you && server.steps.some((step) => step.status !== 'ok');

type Look = MakingLook | 'unknown';

export function lookOf(pair: MakingPair): Look {
    if ([pair.state, pair.network, pair.problem].includes('unknown')) return 'unknown';
    if ([pair.app, pair.database].some((server) => server.steps.some((step) => step.status === 'unknown'))) {
        return 'unknown';
    }
    if (stopped(pair, 'app') || stopped(pair, 'database')) return 'stopped';
    if (pair.state === 'connected') return 'connected';
    if (pair.state === 'failed') return pair.problem === 'agent' ? 'untested' : 'broken';
    const at = [placeInLife(pair.app), placeInLife(pair.database)];
    if (at.includes('check')) return 'check';
    if (at.includes('question')) return 'question';
    if (at.includes('page')) return 'waits';
    if (at.includes('command')) return 'commands';
    // Between the last step and the test is only a moment.
    const done = at.every((one) => one === 'ready') && !moves(pair.app) && !moves(pair.database);
    return pair.state === 'testing' || done ? 'testing' : 'working';
}

/** Whether something can change without anyone pressing a button. */
export function atWork(pair: MakingPair): boolean {
    if (pair.open) return true;
    // Nothing moves in a pair that only a newer version can read.
    if (lookOf(pair) === 'unknown') return false;
    if (moves(pair.app) || moves(pair.database)) return true;
    // A server that waits is picked up in a terminal, or on its own page.
    return ['working', 'testing', 'commands', 'waits', 'question', 'check'].includes(lookOf(pair));
}

/** Its servers can have a site now. */
export const readyForSites = (pair: MakingPair) => ['connected', 'untested'].includes(lookOf(pair));

const pills: Record<Look, { tone: Tone; label: string }> = {
    stopped: { tone: 'bad', label: 'Needs you' },
    broken: { tone: 'bad', label: 'Not connected' },
    check: { tone: 'bad', label: 'Needs you' },
    question: { tone: 'warn', label: 'Needs you' },
    waits: { tone: 'warn', label: 'Waits for you' },
    commands: { tone: 'info', label: 'Waiting' },
    unknown: { tone: 'neutral', label: 'Unknown' },
    working: { tone: 'info', label: 'Setting up' },
    testing: { tone: 'info', label: 'Setting up' },
    untested: { tone: 'neutral', label: 'Not tested' },
    connected: { tone: 'ok', label: 'Ready' },
};

/** The one that needs a person first, for the pill beside the name of the project. */
export function pillOf(pairs: MakingPair[]): { tone: Tone; label: string } | undefined {
    const looks = pairs.map(lookOf);
    const first = (Object.keys(pills) as Look[]).find((look) => looks.includes(look));
    return first && pills[first];
}
