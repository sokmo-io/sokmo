/** What a site can keep in Redis by its settings. The app can keep anything else there too. */
export type RedisPlace = 'cache' | 'queue' | 'sessions';
export type RedisPlaces = Record<RedisPlace, boolean>;

/** Why Sokmo writes a setting that a person did not ask for, or replaces one. */
export type RedisWhy = 'example_address' | 'example_login' | 'fixed_prefix' | 'long_jobs' | 'same_queue' | 'your_value';

/** A line that Sokmo would write. */
export interface RedisSetting {
    key: string;
    now: string | null;
    /** A secret stands there. */
    hidden: boolean;
    /** Null takes the line out. */
    new: string | null;
    /** The new value comes from a secret, so `new` is null. */
    new_hidden: boolean;
    why: RedisWhy | null;
}

/** A line that Sokmo wrote. */
export interface RedisWrote {
    key: string;
    was: string | null;
    hidden: boolean;
    value: string | null;
    value_hidden: boolean;
    why: RedisWhy | null;
}

export interface SiteRedis {
    /**
     * A change says with the ID which one it means. With `unsure`, the server did not say yet whether it has it.
     * Without a version it never ran: its first setup was cut off.
     */
    redis: { id: number; limit_mb: number; version: string | null; unsure: boolean } | null;
    /** The settings of the site lead to it. */
    connected: boolean;
    places: RedisPlaces;
    settings: Record<RedisPlace | 'connection', RedisSetting[]>;
    wrote: RedisWrote[];
    unfit: 'own_redis' | 'one_database' | 'one_connection' | 'not_built_with_redis' | null;
    /** Set when the server's agent is too old. `has` is null when Sokmo still signs in as root. */
    agent: { server: string; has: string | null; needs: string } | null;
    /** In MB. `most` and `others` are the limits of all Redis on the server together. */
    room: { memory: number | null; most: number | null; others: number };
    choices: number[];
    suggested: number | null;
    highest: number | null;
    least: number;
    /** The site had a deploy. */
    ran: boolean;
    horizon: boolean;
    /** The queue that new jobs would go to after a move, when no worker looks there. */
    unwatched: string | null;
    /** The settings name a connection of the app for a queue in Redis, so it cannot move there. */
    queue_elsewhere: boolean;
    /** Why the queue cannot move now, in words for the person. */
    queue_blocked: string | null;
    shares_user_with: string[];
    /** Where it listens on the server. */
    socket: string;
}

export interface RedisChange {
    id: number;
    kind: 'add' | 'limit' | 'move' | 'remove' | 'unknown';
    limit_mb: number | null;
    places: RedisPlaces;
    step: 'setup' | 'server' | 'environment' | 'undo' | 'unknown';
    state: 'queued' | 'running' | 'done' | 'failed' | 'unknown';
    actor: string;
    error: string | null;
    /** What a person has to know although it worked. */
    note: string | null;
    note_about: 'jobs_left' | 'not_counted' | 'queue_stays' | 'kept_yours' | null;
    created_at: string;
    finished_at: string | null;
}

export type RedisUncounted =
    | 'other_redis'
    | 'other_queue'
    | 'sqlite_file'
    | 'other_database'
    | 'no_answer'
    | 'redis_stopped'
    | 'too_many';

/** The jobs that are not done, in the place where the queue is now. */
export type RedisWaiting =
    | { state: 'none' }
    | { state: 'some'; jobs: number }
    | { state: 'unknown'; why: RedisUncounted };

/** What only the server knows. */
export interface RedisNow {
    status: {
        /** Whether it answers. */
        running: boolean;
        /** The server says that it does not run. Without this, it only did not answer. */
        stopped?: boolean;
        version: string | null;
        used_bytes: number | null;
        limit_bytes: number | null;
        /** Its removal was cut off, and Sokmo ends it. */
        removing?: boolean;
        /** Null when the server could not count them. */
        jobs: number | null;
    } | null;
    waiting: RedisWaiting;
}
