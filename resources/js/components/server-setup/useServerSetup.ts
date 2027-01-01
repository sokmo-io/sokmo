import { router, usePage } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import { useSignInWatch } from '@/hooks/useSignInWatch';
import { commandFor } from '@/lib/installCommand';
import { setupScreen } from '@/lib/serverSetup';
import type { ServerDetail } from '@/types/models';

/** What a person does until the server is set up, and what came back. */
export function useServerSetup(server: ServerDetail, canManage: boolean) {
    const pageErrors = usePage().props.errors as Record<string, string | undefined> | undefined;
    const [starting, setStarting] = useState(false);
    const [startError, setStartError] = useState<string | null>(null);
    // The install command by hand, for a droplet that did not connect on its own.
    const [byHand, setByHand] = useState(() => Boolean(commandFor(server.id)));
    const { connection } = server;
    const unknownPhase = server.agent_phase === 'unknown';
    const waiting = server.status === 'waiting' && !unknownPhase;
    useSignInWatch(server.id, waiting && Boolean(server.waits_for_sign_in) && canManage);

    const [awaitingReport, setAwaitingReport] = useState(() => waiting && !connection?.reported);
    useEffect(() => {
        if (!connection?.reported) {
            setAwaitingReport(waiting);
            return;
        }
        if (!awaitingReport) return;
        const timer = window.setTimeout(() => setAwaitingReport(false), 600);
        return () => window.clearTimeout(timer);
    }, [connection?.reported, waiting, awaitingReport]);

    function start(consoleAccess = false) {
        router.post(
            `/servers/${server.id}/provision`,
            { console_access: consoleAccess, address: `${server.ip_address}:${server.ssh_port}` },
            {
                preserveScroll: true,
                onStart: () => {
                    setStarting(true);
                    setStartError(null);
                },
                onError: (errors) =>
                    setStartError(Object.values(errors)[0] ?? 'Couldn’t start provisioning. Try again.'),
                onFinish: () => setStarting(false),
            },
        );
    }

    function confirmAddress(nonce: string) {
        router.post(
            `/servers/${server.id}/connect/confirm`,
            { nonce },
            {
                onStart: () => setStarting(true),
                onFinish: () => setStarting(false),
                onError: (errors) => setStartError(Object.values(errors)[0] ?? 'Reload and try again.'),
            },
        );
    }

    return {
        screen: unknownPhase ? null : setupScreen(server, byHand),
        blocked: server.status === 'unknown' || (unknownPhase && server.status !== 'ready'),
        starting,
        messages: [startError, pageErrors?.server],
        /** The checks appear one after the other when the first report arrives. */
        reveal: awaitingReport,
        start,
        confirmAddress,
        takeCommand: () => setByHand(true),
        /** What stopped the last start was about the keys of that moment. */
        forgetError: () => setStartError(null),
    };
}

export type ServerSetup = ReturnType<typeof useServerSetup>;
