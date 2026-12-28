/** What a site needs before it can have Laravel Horizon, in the order in which a person can get it. */
export type HorizonMissing = 'agent' | 'redis' | 'queue';

/** Whether a site can have Horizon in the place of its workers. No such thing for an app without it. */
export interface HorizonChoice {
    /** The live release has it. Null when Sokmo has not read that release yet. */
    in_app: boolean | null;
    missing: HorizonMissing | null;
}

/** What the server says about the Horizon of a site. */
export interface HorizonNow {
    /** Whether the Redis of the site does its work. A silent one may only be busy. */
    redis: 'answers' | 'silent' | 'stopped';
    /** The server has Horizon for this site. After a failed setup that can differ from the choice. */
    there: boolean;
    runs: 'horizon' | 'usual_worker' | 'nothing';
    /** Those that do jobs, without the ones that only look after them. */
    processes: number;
    queues: string[];
    /** Nothing did a job for a minute. */
    quiet: boolean;
    /** Null when the settings of the site do not say it, or keep it secret. */
    app_env: string | null;
    /** The app does not have its new APP_ENV before a restart. */
    app_env_waits: boolean;
}
