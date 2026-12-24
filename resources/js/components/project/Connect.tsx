import { router, useHttp } from '@inertiajs/react';
import { useState } from 'react';

import { Button } from '@/components/Button';
import { cn } from '@/lib/cn';
import type { MapApp } from '@/lib/projectMap';
import type { ProjectServer } from '@/types/pages';

import { LastRow } from './Rows';

/** Makes one pair of two servers that are ready: Sokmo finds their network and tests the way. */
export function useConnect(app: ProjectServer, keeper: ProjectServer) {
    const [failed, setFailed] = useState(false);
    const http = useHttp({ app: { server_id: app.id }, database: { server_id: keeper.id } });
    const connect = async () => {
        setFailed(false);
        try {
            await http.post('/server-pairs/own');
            router.reload();
        } catch {
            setFailed(true);
        }
    };
    const [reason] = Object.values(http.errors as Record<string, string>);
    const error = failed ? (reason ?? 'Couldn’t connect them. Reload the page and try again.') : '';
    return { connect, busy: http.processing, error };
}

/** Where the line would be stands the button that makes it. */
export function ConnectThem({ app, keeper }: { app: ProjectServer; keeper: ProjectServer }) {
    const { connect, busy, error } = useConnect(app, keeper);
    return (
        <div
            data-gap
            className="flex min-h-16 flex-col items-start justify-center gap-1 px-4 py-2 @min-[640px]/page:min-h-[66px] @min-[640px]/page:items-center @min-[640px]/page:justify-start @min-[640px]/page:px-1.5 @min-[640px]/page:pt-[17px]"
        >
            <Button className="px-2.5!" loading={busy} loadingText="Starting" onClick={connect}>
                Connect them
            </Button>
            {error && (
                <p role="alert" className="text-[12px] leading-4 text-danger-fg @min-[640px]/page:text-center">
                    {error}
                </p>
            )}
        </div>
    );
}

/** The same as a row, where several app servers share one line. A row in a table of servers says which one. */
export function ConnectRow({ app, keeper, named }: { app: ProjectServer; keeper: ProjectServer; named?: boolean }) {
    const { connect, busy, error } = useConnect(app, keeper);
    return (
        <LastRow>
            <span className={cn('min-w-0 flex-1 [overflow-wrap:anywhere]', error && 'text-danger-fg')}>
                {error || `${named ? `${app.name} is not` : 'Not'} connected to ${keeper.name}`}
            </span>
            <button
                type="button"
                disabled={busy}
                onClick={connect}
                className="tap-compact shrink-0 text-accent-fg hover:underline"
            >
                Connect them
            </button>
        </LastRow>
    );
}

/** An encrypted connection can become a private one until a site uses it. */
export function TestAgain({ app, named }: { app: MapApp; named?: boolean }) {
    const [busy, setBusy] = useState(false);
    if (!app.link.test_again) return null;
    return (
        <LastRow>
            <span className="min-w-0 flex-1 [overflow-wrap:anywhere]">
                {named
                    ? `For a private network with ${app.server.name}, put both into one at your provider. Then test again.`
                    : 'For a private network, put both into one at your provider. Then test again.'}
            </span>
            <button
                type="button"
                disabled={busy}
                onClick={() =>
                    router.post(
                        `/server-pairs/${app.link.test_again}/connection`,
                        {},
                        { preserveScroll: true, onStart: () => setBusy(true), onFinish: () => setBusy(false) },
                    )
                }
                className="tap-compact shrink-0 text-accent-fg hover:underline"
            >
                Test again
            </button>
        </LastRow>
    );
}
