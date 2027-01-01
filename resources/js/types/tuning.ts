import type { PublicId, Runtime, Timestamp } from './models';

/** Why a site keeps its address. */
export type TuningStay =
    | 'own_address'
    | 'own_settings'
    | 'derived'
    | 'other_server'
    | 'mysql'
    | 'mariadb'
    | 'sqlite'
    | 'not_deployed'
    | 'down'
    | 'unknown'
    | 'unknown_language'
    | 'old_release'
    | 'unsaved'
    | 'busy';

export interface TuningSite {
    id: PublicId;
    name: string;
    runtime: Runtime;
}

export type TunedState = 'waiting' | 'checking' | 'undoing' | 'done' | 'kept' | 'left' | 'untouched' | 'unknown';

export interface TuningRun {
    direction: 'use' | 'back' | 'unknown';
    state: 'running' | 'done' | 'stopped' | 'unknown';
    unfinished: boolean;
    /** Why it ended early, or why it waits. */
    error: string | null;
    actor: string;
    at: Timestamp;
    sites: Array<{ name: string; state: TunedState; reason: string | null }>;
}

export interface TuningReport {
    /** The sites that "Use the plan" changes. */
    plan: TuningSite[];
    stay: Array<{ name: string; why: TuningStay }>;
    /** How many come over the socket already. */
    direct: number;
    /** The sites that "Go back" changes. */
    back: TuningSite[];
    /** A run changed these too, and somebody else after it. They stay as they are. */
    changed_since: string[];
    run: TuningRun | null;
    /** Why nothing can change on this server. */
    problem: string | null;
    postgres: boolean;
    /** In MiB. */
    memory: { total: number; system: number; panel?: number; databases: number; two: boolean; sites: number } | null;
    /** A value that nobody knows is null. */
    values: {
        database_memory: number | null;
        connections: number | null;
        php_processes: number | null;
        php_code_cache: number | null;
    };
}
