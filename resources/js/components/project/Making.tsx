import { Link, router } from '@inertiajs/react';
import { useState, type ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { FormAlert } from '@/components/FormAlert';
import { Icon } from '@/components/Icon';
import { Check, X } from '@/components/icons';
import { partName } from '@/components/icons/Chips';
import { Chain, PairMap, PrivateNetwork, type ChainPart, type WireState } from '@/components/ServerPair';
import { usePermissions } from '@/hooks/usePermissions';
import { cn } from '@/lib/cn';
import { toneDot, type Tone } from '@/lib/status';
import type { MakingPair } from '@/types/making';
import type { ProjectServer } from '@/types/pages';

import { lookOf, stopped, type MakingLook } from './pairLook';
import { MakingCard } from './MakingCard';

const wireOf: Record<MakingLook, WireState> = {
    working: 'waiting',
    testing: 'waiting',
    waits: 'waiting',
    stopped: 'untested',
    broken: 'broken',
    untested: 'untested',
    connected: 'connected',
};

/** An app server and a database server on their way, and whether the one reaches the other. */
export function Making({ pair, servers = [] }: { pair: MakingPair; servers?: ProjectServer[] }) {
    const { manage } = usePermissions();
    const look = lookOf(pair);
    const wire = wireOf[look];
    const marks: Record<WireState, ReactNode> = {
        connected: <Check size={12} />,
        waiting: <i className="size-2 rounded-full bg-current" />,
        broken: <X size={12} />,
        untested: <i className="size-1.5 rounded-full bg-current" />,
    };
    const encrypted = pair.network === 'encrypted';
    const labels: Record<WireState, ReactNode> = {
        connected: encrypted ? <Encrypted /> : <PrivateNetwork />,
        waiting: look === 'testing' ? 'Testing' : 'Not connected yet',
        broken: 'Not connected',
        untested: look === 'untested' ? 'Not tested yet' : 'Not connected yet',
    };
    const [tone, words] = sentence(pair, look);
    const settled = look === 'connected' || look === 'broken' || look === 'untested';

    return (
        <div className="grid min-w-0 grid-cols-1 gap-3.5">
            <p role="status" className="flex items-baseline gap-2.5 text-[13px] leading-5 text-fg-2">
                <i
                    aria-hidden="true"
                    className={cn('relative -top-0.5 size-1.5 shrink-0 rounded-full', toneDot[tone])}
                />
                <span className="min-w-0 [overflow-wrap:anywhere]">{words}</span>
            </p>
            <PairMap
                app={<MakingCard pair={pair} servers={servers} role="app" settled={settled} manage={manage} />}
                database={
                    <MakingCard pair={pair} servers={servers} role="database" settled={settled} manage={manage} />
                }
                wire={wire}
                mark={marks[wire]}
                label={labels[wire]}
            />
            <Card as="section" aria-label={`Connection of ${pair.app.name} and ${pair.database.name}`}>
                <CardHeader icon="link" title="Connection" />
                {(look === 'broken' || look === 'untested') && <Outcome pair={pair} look={look} manage={manage} />}
                <Chain quiet parts={connection(pair, look)} />
            </Card>
        </div>
    );
}

const Encrypted = () => (
    <>
        <Icon name="https" size={14} className="text-fg-muted" />
        Encrypted
    </>
);

function sentence(pair: MakingPair, look: MakingLook): [Tone, ReactNode] {
    const { app, database } = pair;
    const waiting = app.waits_for_you ? app : database;
    const bad = { app: stopped(pair, 'app'), database: stopped(pair, 'database') };
    const [first, other] = bad.app ? [app, database] : [database, app];
    switch (look) {
        case 'connected':
            return ['ok', 'Both servers are ready and connected.'];
        case 'broken':
            return ['bad', 'Both servers are ready, but the connection between them does not work yet.'];
        case 'untested':
            return ['neutral', 'Both servers are ready. The connection between them is not tested yet.'];
        case 'waits':
            return [
                'warn',
                <>
                    <Name>{waiting.name}</Name> waits for you.{' '}
                    <Link href={`/servers/${waiting.id}`} className="text-accent-fg hover:underline">
                        Open the server
                    </Link>
                </>,
            ];
        case 'testing':
            return ['info', 'Both servers are ready. Sokmo tests the connection between them now.'];
        case 'working':
            return ['info', 'Sokmo makes both servers now. It takes a few minutes, and you can leave this page.'];
        case 'stopped':
            if (bad.app && bad.database) return ['bad', 'Both servers stopped. Nothing is thrown away.'];
            return [
                'bad',
                <>
                    <Name>{first.name}</Name> stopped. <Name>{other.name}</Name>{' '}
                    {other.steps.every((step) => step.status === 'ok') ? 'is ready and stays.' : 'goes on, and stays.'}
                </>,
            ];
    }
}

const Name = ({ children }: { children: string }) => <span className="font-mono text-fg">{children}</span>;

/** What the test found, and the button to do it again. */
function Outcome({ pair, look, manage }: { pair: MakingPair; look: MakingLook; manage: boolean }) {
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState('');
    const again = () =>
        router.post(
            `/server-pairs/${pair.id}/connection`,
            {},
            {
                preserveScroll: true,
                onStart: () => {
                    setBusy(true);
                    setError('');
                },
                onFinish: () => setBusy(false),
                onError: (errors) => setError(Object.values(errors)[0] ?? 'Couldn’t try again. Reload the page.'),
            },
        );
    return (
        <div className="grid gap-3 border-b border-line-muted px-4 pt-3.5 pb-4">
            <div className="flex items-center justify-between gap-x-4 gap-y-3 max-sm:flex-col max-sm:items-start">
                <div className="grid min-w-0 gap-1 text-[12.5px] leading-[18px]">
                    <p className="text-fg [overflow-wrap:anywhere]">{pair.message}</p>
                    {pair.detail && look === 'broken' && (
                        <p className="font-mono text-[11.5px] text-fg-muted [overflow-wrap:anywhere]">{pair.detail}</p>
                    )}
                </div>
                {manage && (
                    <Button
                        variant={look === 'broken' ? 'primary' : 'default'}
                        loading={busy}
                        loadingText="Trying…"
                        onClick={again}
                    >
                        {look === 'broken' ? 'Try again' : 'Test again'}
                    </Button>
                )}
            </div>
            <FormAlert messages={[error]} />
        </div>
    );
}

function connection(pair: MakingPair, look: MakingLook): ChainPart[] {
    const program = partName(pair.kind);
    const apart = pair.shares_network === false;
    const network: ChainPart =
        pair.network === 'encrypted' || apart
            ? {
                  icon: 'https',
                  title: 'Encrypted',
                  text: apart
                      ? 'They are not in the same private network, so they talk over the internet, encrypted'
                      : 'The private network did not answer, so they talk over the internet, encrypted',
                  state: look === 'connected' ? 'ok' : 'pending',
              }
            : {
                  icon: 'network',
                  title: 'Private network',
                  text: pair.shares_network ? 'Both servers are in it' : 'Both servers join the same one',
                  state: pair.shares_network ? 'ok' : 'pending',
              };

    const [firewall, test] = ((): [Omit<ChainPart, 'icon' | 'title'>, Omit<ChainPart, 'icon' | 'title'>] => {
        const waits = { text: `Waits for ${program}`, state: 'pending' } as const;
        const proof = { text: `Proves that the app server reaches ${program}`, state: 'pending' } as const;
        switch (look) {
            case 'testing':
                return [
                    { text: 'Open for the app server only', state: pair.open ? 'ok' : 'running' },
                    { text: `The app server tries to reach ${program}`, state: pair.open ? 'running' : 'pending' },
                ];
            case 'connected':
                return [
                    { text: 'Opens for the app server only, with your first site', state: 'ok' },
                    { text: `The app server reached ${program}`, state: 'ok' },
                ];
            case 'untested':
                return [
                    { text: 'Opens for the app server only, with your first site', state: 'pending' },
                    { text: 'Your first site tests it', state: 'skipped' },
                ];
            case 'broken':
                if (pair.problem === 'firewall') {
                    return [{ text: 'Did not open for the app server', state: 'failed' }, proof];
                }
                if (pair.problem === 'unreachable') {
                    return [
                        { text: 'It was open for the app server only', state: 'ok' },
                        { text: `The app server did not reach ${program}`, state: 'failed' },
                    ];
                }
                return [
                    { text: 'Opens for the app server only', state: 'pending' },
                    { ...proof, state: 'failed', text: 'Could not start' },
                ];
            default:
                return [waits, proof];
        }
    })();
    return [
        network,
        { icon: 'firewall', title: 'Firewall', ...firewall },
        { icon: 'health', title: 'Test', ...test },
        { icon: 'env', title: 'Login and .env', text: 'Made with each new site' },
    ];
}
