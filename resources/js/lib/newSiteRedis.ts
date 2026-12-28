import type { Runtime, ServerOption } from '@/types/models';

import type { Project } from './findings';

/** Why this app or this server cannot have a Redis now. */
function refusalFor(project: Project | null | undefined, runtime: Runtime | null, server?: ServerOption) {
    // Without the driver in it, the app would not start.
    if (runtime === 'rust' && project?.kind.value === 'laravel_rust' && project.built_with_redis === false)
        return 'This app is built without Redis. Add the feature “redis” to laravel-rust in Cargo.toml first. You can add Redis later too.';
    return server?.redis?.refusal ?? null;
}

/** What the choice does to the memory of the server. */
const memoryWithIt = (chosen: boolean, server?: ServerOption) => ({
    /** What the server leaves free for it, in MB. */
    kept: chosen ? (server?.redis?.kept_mb ?? 0) : 0,
    /** Why one more PHP site is too much for the server, with this Redis or without it. */
    phpFull: (chosen && server?.redis?.php_full) || server?.php_full,
});

/** The Redis of a new site: what a person said, or else what the code says. */
export function redisFor({
    wish,
    project,
    runtime,
    server,
}: {
    /** Null until a person chose. */
    wish: boolean | null;
    project?: Project | null;
    runtime: Runtime | null;
    server?: ServerOption;
}) {
    const refusal = refusalFor(project, runtime, server);
    const uses = project?.redis?.value ? project.redis : null;
    // Without a reading of the memory it can be a small server too.
    const memory = server?.redis?.memory ?? 'unknown';
    const suggested = Boolean(uses) && memory === 'enough' && !refusal;
    const chosen = !refusal && (wish ?? suggested);
    const limit = server?.redis?.limit_mb ?? null;
    return {
        /** A panel or a server that says nothing about Redis has no choice to show. */
        offered: Boolean(server?.redis),
        chosen,
        suggested,
        refusal,
        uses,
        memory,
        limit,
        /** The limit on the card goes with the form, so nobody gets more than they saw. */
        sent: chosen ? limit : null,
        ...memoryWithIt(chosen, server),
        horizon: Boolean(project?.running.some(({ feature }) => feature === 'horizon')),
    };
}

export type NewSiteRedis = ReturnType<typeof redisFor>;
