import type { DatabaseKind, PublicId, ServerReading, ServerStatus, StepStatus, Timestamp, WebServer } from './models';

/** A database program that a new pair of servers can have. */
export interface PairDatabase {
    kind: DatabaseKind;
    suggested: string;
    versions: { version: string; until: string }[];
    /** The smallest server it fits on. */
    least_memory_mb: number;
}

export interface MakingStep {
    label: string;
    status: StepStatus;
    /** Only while it runs. */
    started_at?: Timestamp;
    duration_ms?: number;
}

export interface MakingServer {
    id: PublicId;
    name: string;
    status: ServerStatus;
    web_server: WebServer;
    region: string | null;
    steps: MakingStep[];
    /** Why it stopped. The other server goes on. */
    failure: {
        /** What to try again. */
        part: 'droplet' | 'setup';
        message: string;
        detail: string | null;
        /** DigitalOcean may bill for a droplet. */
        may_still_run: boolean;
        url: string | null;
        /** What a new token needs, when only a new token helps. */
        scopes: string[] | null;
    } | null;
    /** It waits for a person, who has to look at its page. */
    waits_for_you: boolean;
    reading?: ServerReading;
}

/** An app server and a database server on their way. */
export interface MakingPair {
    id: PublicId;
    state: 'making' | 'testing' | 'connected' | 'failed';
    problem: 'database' | 'agent' | 'server' | 'firewall' | 'unreachable' | 'panel' | null;
    message: string | null;
    detail: string | null;
    /** What the test went over. */
    network: 'private' | 'encrypted' | null;
    /** Whether DigitalOcean put both in one private network, once it has said so. */
    shares_network: boolean | null;
    /** The firewall is open for the test. */
    open: boolean;
    kind: DatabaseKind;
    version: string;
    app: MakingServer;
    database: MakingServer;
}
