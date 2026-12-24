import type { Tone } from '@/lib/status';
import type { MakingPair, MakingServer } from '@/types/making';

/** What a pair of servers is waiting for, or how it ended. */
export type MakingLook = 'working' | 'testing' | 'waits' | 'stopped' | 'broken' | 'untested' | 'connected';

/** Whether a server, or the database program on it, did not make it. */
export const stopped = (pair: MakingPair, role: 'app' | 'database') =>
    pair[role].failure !== null || (role === 'database' && pair.problem === 'database');

const moves = (server: MakingServer) =>
    server.failure === null && !server.waits_for_you && server.steps.some((step) => step.status !== 'ok');

export function lookOf(pair: MakingPair): MakingLook {
    if (stopped(pair, 'app') || stopped(pair, 'database')) return 'stopped';
    if (pair.state === 'connected') return 'connected';
    if (pair.state === 'failed') return pair.problem === 'agent' ? 'untested' : 'broken';
    if (pair.app.waits_for_you || pair.database.waits_for_you) return 'waits';
    return pair.state === 'testing' ? 'testing' : 'working';
}

/** Whether something can change without anyone pressing a button. */
export function atWork(pair: MakingPair): boolean {
    if (pair.open || moves(pair.app) || moves(pair.database)) return true;
    // A server that waits is picked up on its own page, often in another tab.
    return ['working', 'testing', 'waits'].includes(lookOf(pair));
}

/** Its servers can have a site now. */
export const readyForSites = (pair: MakingPair) => ['connected', 'untested'].includes(lookOf(pair));

const pills: Record<MakingLook, { tone: Tone; label: string }> = {
    stopped: { tone: 'bad', label: 'Needs you' },
    broken: { tone: 'bad', label: 'Not connected' },
    waits: { tone: 'warn', label: 'Waits for you' },
    working: { tone: 'info', label: 'Setting up' },
    testing: { tone: 'info', label: 'Setting up' },
    untested: { tone: 'neutral', label: 'Not tested' },
    connected: { tone: 'ok', label: 'Ready' },
};

/** The one that needs a person first, for the pill beside the name of the project. */
export function pillOf(pairs: MakingPair[]): { tone: Tone; label: string } | undefined {
    const looks = pairs.map(lookOf);
    const first = (Object.keys(pills) as MakingLook[]).find((look) => looks.includes(look));
    return first && pills[first];
}
