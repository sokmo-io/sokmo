import type { Detection } from '@/lib/findings';
import { formatMemory } from '@/lib/format';
import type { BuildsOn, ServerOption } from '@/types/models';

export const formatMib = (mib: number) => formatMemory(mib * 1024 ** 2);

/** What a person agrees to with a build on the server. */
export const TRUST =
    'A build runs the app’s own code and that of its packages on this server, so only build code you trust.';

/** Why a new site cannot build on its server. */
export function buildRefusal(detection: Detection | undefined, server: ServerOption | undefined): string | null {
    const app = detection?.server_build;
    if (app && !app.possible) return app.reason ?? 'This app cannot build on its server yet.';
    return server?.build_problem ?? (app?.frontend && server?.frontend_refusal) ?? null;
}

/** The sentence about too little memory that fits the library of an app. */
export function tooSmall(
    library: string | null | undefined,
    place: { too_small?: string | null; too_small_for_heavy?: string | null } | undefined,
): string | null {
    const heavy = library === 'vue' || library === 'svelte';
    return (heavy ? place?.too_small_for_heavy : place?.too_small) ?? null;
}

/** What to know before a build of its frontend on this server. A person can still choose the server. */
export function buildWarning(detection: Detection | undefined, server: ServerOption | undefined): string | null {
    const frontend = detection?.server_build?.frontend;
    if (!frontend || buildRefusal(detection, server)) return null;
    return tooSmall(frontend.library, server);
}

/** A repository with a build file goes on with it. */
export function suggestedPlace(detection: Detection | undefined, server: ServerOption | undefined): BuildsOn {
    return detection?.server_build?.possible &&
        detection.workflow === false &&
        !buildRefusal(detection, server) &&
        !buildWarning(detection, server)
        ? 'server'
        : 'github';
}
