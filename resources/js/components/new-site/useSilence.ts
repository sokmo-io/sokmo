import type { InertiaFormProps } from '@inertiajs/react';
import { useEffect, useRef } from 'react';

import { useLivePoll } from '@/hooks/useLivePoll';
import { databaseFields, isReady, noAnswer, type SiteForm } from '@/lib/newSite';
import type { ServerOption } from '@/types/models';
import type { SiteCreatePageProps } from '@/types/pages';
import type { Start } from './useStart';

/** Calls `answered` once what Sokmo waited for is over. */
function useWhenOver(silence: string | undefined, answered: () => void) {
    const before = useRef(silence);
    useEffect(() => {
        if (before.current && !silence) answered();
        before.current = silence;
    });
}

/**
 * The servers that this site waits for because they do not answer. Nothing takes their place by itself: Sokmo asks
 * again until they answer, and goes on with them unless the person chose another.
 */
export function useSilence(
    { servers, database_servers: hosts = [] }: SiteCreatePageProps,
    start: Start,
    form: Pick<InertiaFormProps<SiteForm>, 'data' | 'setData' | 'clearErrors'>,
    server: ServerOption | undefined,
) {
    const { server_id, database, database_server_id } = form.data;
    const silent = <T extends { id: string; unreachable?: boolean }>(all: T[], id: string | null | undefined) =>
        all.find((one) => one.id === id && one.unreachable);

    const awaited = silent(servers, server_id || start.from?.id);
    const ofServer = awaited ? noAnswer([awaited]) : start.noAnswer;

    const near = start.hostsFor(server_id);
    const awaitedHost = silent(hosts, database_server_id ?? start.fromHost?.id);
    const silentHosts = awaitedHost ? [awaitedHost] : near.some(isReady) ? [] : near.filter((one) => one.unreachable);
    const ofHost = noAnswer(silentHosts);

    const waits = server ? database === 'server' && Boolean(ofHost) : Boolean(ofServer ?? ofHost);
    useLivePoll(waits, 15_000, ['servers', 'database_servers'], 'pause');

    useWhenOver(ofServer, () => {
        form.clearErrors('server_id');
        const next = start.server_id;
        if (server_id || !next || (start.fromServer?.id !== next && servers.length > 1)) return;
        form.setData((data) => ({ ...data, ...start.databaseOn(next), server_id: next }));
    });
    useWhenOver(ofHost, () => {
        form.clearErrors(...databaseFields);
        if (!server || database !== 'server' || database_server_id) return;
        form.setData((data) => ({ ...data, ...start.databaseOn(server_id) }));
    });

    return {
        /** Why the server that is wanted cannot be had, while another one could be chosen. */
        server: awaited && start.ready.length ? ofServer : undefined,
        host: ofHost,
        silentHosts,
    };
}
