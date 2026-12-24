import { router, useHttp } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { FormAlert } from '@/components/FormAlert';
import { Segmented } from '@/components/Segmented';
import { clients, HOUR } from '@/components/server/Connect';
import { useNow } from '@/hooks/useNow';
import { plural } from '@/lib/format';
import { commandFor, handoff, type InstallCommand } from '@/lib/installCommand';
import type { MakingPair, MakingServer } from '@/types/making';

import { placeInLife } from './pairLook';

export interface Commands {
    /** The command of a server, while this page knows it and it still works. */
    of: (server: MakingServer) => InstallCommand | undefined;
    /** One is out, on this page or somewhere else. */
    active: (server: MakingServer) => boolean;
    renew: (servers: MakingServer[]) => void;
    /** These get a new one now. */
    busy: string[];
    error: string;
    client: 'curl' | 'wget';
    setClient: (client: 'curl' | 'wget') => void;
    now: number;
}

/** The commands of the two servers. Sokmo shows each only once, so they live as long as this page. */
export function useCommands(pair: MakingPair): Commands {
    const [known, setKnown] = useState(() =>
        [commandFor(pair.app.id), commandFor(pair.database.id)].filter((command) => command !== undefined),
    );
    const [client, setClient] = useState<'curl' | 'wget'>('curl');
    const [busy, setBusy] = useState<string[]>([]);
    const [error, setError] = useState('');
    const http = useHttp<Record<string, never>, InstallCommand>({});
    const now = useNow(10_000);
    useEffect(() => {
        handoff();
    }, []);
    const active = ({ connection }: MakingServer) =>
        Boolean(connection?.active && Date.parse(connection.expires_at) > now);

    async function renew(servers: MakingServer[]) {
        setError('');
        setBusy(servers.map(({ id }) => id));
        try {
            for (const { id } of servers) {
                const next = await http.post(`/servers/${id}/connect`);
                setKnown((commands) => [...commands.filter((command) => command.id !== id), next]);
            }
        } catch {
            setError('Couldn’t get a new command. Reload the page and try again.');
        }
        setBusy([]);
        router.reload({ only: ['making'] });
    }

    return {
        of: (server) =>
            active(server)
                ? known.find(({ id, expires_at }) => id === server.id && expires_at === server.connection?.expires_at)
                : undefined,
        active,
        renew,
        busy,
        error,
        client,
        setClient,
        now,
    };
}

/** How long the commands on this page still work, and new ones for them. */
export function CommandBar({ pair, commands }: { pair: MakingPair; commands: Commands }) {
    const out = [pair.app, pair.database].filter(
        (server) => ['command', 'check'].includes(placeInLife(server)) && commands.of(server),
    );
    if (out.length === 0) return commands.error ? <FormAlert messages={[commands.error]} /> : null;
    const both = out.length === 2;
    const ends = Math.min(...out.map((server) => Date.parse(server.connection?.expires_at ?? '')));
    const left = Math.max(0, ends - commands.now);
    const minutes = Math.floor(left / 60_000);
    return (
        <Card className="grid grid-cols-1 gap-3 px-4 py-3">
            <div className="flex flex-wrap items-center gap-x-6 gap-y-3">
                <div className="flex min-w-0 items-center gap-3 max-sm:basis-full">
                    <span
                        aria-hidden="true"
                        className="h-1 w-24 shrink-0 overflow-hidden rounded-full bg-line-strong/60 max-sm:w-16"
                    >
                        <span
                            className="ui-meter block h-full rounded-full bg-fg-muted"
                            style={{ '--v': `${Math.min(100, (left / HOUR) * 100)}%` } as React.CSSProperties}
                        />
                    </span>
                    <span className="text-[12.5px] leading-[18px] text-fg-2 tabular-nums">
                        {both ? 'Both commands work' : 'The command works'} for{' '}
                        {minutes > 0 ? plural(minutes, 'more minute') : 'less than a minute'}
                    </span>
                </div>
                <div className="ml-auto flex items-center gap-3 max-sm:ml-0 max-sm:w-full max-sm:justify-between max-[359px]:flex-col max-[359px]:items-stretch">
                    <Segmented
                        label="Download with"
                        options={[...clients]}
                        value={commands.client}
                        onChange={commands.setClient}
                        filter={false}
                    />
                    <Button variant="default" loading={commands.busy.length > 0} onClick={() => commands.renew(out)}>
                        {both ? 'Get new commands' : 'Get a new command'}
                    </Button>
                </div>
            </div>
            <FormAlert messages={[commands.error]} />
        </Card>
    );
}
