import { Link, router } from '@inertiajs/react';
import { useState, type ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Card, CardBody, CardHeader } from '@/components/Card';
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

import { CommandBar, useCommands, type Commands } from './commands';
import { lookOf, placeInLife, stopped, type At, type MakingLook } from './pairLook';
import { MakingCard } from './MakingCard';

const wireOf: Record<MakingLook, WireState> = {
    working: 'waiting',
    testing: 'waiting',
    commands: 'waiting',
    waits: 'waiting',
    question: 'waiting',
    check: 'waiting',
    stopped: 'untested',
    broken: 'broken',
    untested: 'untested',
    connected: 'connected',
};

/** An app server and a database server on their way, and whether the one reaches the other. */
export function Making({ pair, servers = [] }: { pair: MakingPair; servers?: ProjectServer[] }) {
    const { manage } = usePermissions();
    const look = lookOf(pair);
    const commands = useCommands(pair);
    if (look === 'unknown') {
        const server = ({ id, name }: MakingPair['app']) => (
            <Link href={`/servers/${id}`} className="font-mono text-accent-fg hover:underline">
                {name}
            </Link>
        );
        return (
            <Card as="section">
                <CardHeader icon="link" title="Connection" description="Unknown" />
                <CardBody className="text-[13px] text-fg-2 [overflow-wrap:anywhere]">
                    Update Sokmo to check the connection between {server(pair.app)} and {server(pair.database)}.
                </CardBody>
            </Card>
        );
    }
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
    const [tone, words] = sentence(pair, look, commands);
    const settled = look === 'connected' || look === 'broken' || look === 'untested';
    const card = { pair, servers, settled, manage, commands };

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
                app={<MakingCard {...card} role="app" />}
                database={<MakingCard {...card} role="database" />}
                wire={wire}
                mark={marks[wire]}
                label={labels[wire]}
            />
            {manage && <CommandBar pair={pair} commands={commands} />}
            <Card as="section" aria-label={`Connection of ${pair.app.name} and ${pair.database.name}`}>
                <CardHeader icon="link" title="Connection" />
                {(look === 'broken' || look === 'untested' || pair.can_test_again) && (
                    <Outcome pair={pair} look={look} manage={manage} />
                )}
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

/** Both were ordered at DigitalOcean, so nobody has to run anything. */
const ordered = ({ app, database }: MakingPair) => app.droplet && database.droplet;

function sentence(pair: MakingPair, look: MakingLook, commands: Commands): [Tone, ReactNode] {
    const { app, database } = pair;
    const at = (place: At) => (placeInLife(database) === place ? database : app);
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
        case 'check':
            return [
                'bad',
                <>
                    A check of <Name>{at('check').name}</Name> failed. Nothing was installed on it.
                </>,
            ];
        case 'question':
            if (placeInLife(app) === 'question' && placeInLife(database) === 'question') {
                return ['warn', 'Both servers need an answer from you. Nothing is installed on them yet.'];
            }
            return [
                'warn',
                <>
                    <Name>{at('question').name}</Name> needs an answer from you. Nothing is installed on it yet.
                </>,
            ];
        case 'commands': {
            const [left, there] = placeInLife(database) === 'command' ? [database, app] : [app, database];
            if (placeInLife(there) === 'command') {
                return [
                    'info',
                    commands.of(app) && commands.of(database)
                        ? 'Run each command on its own server, as root or with sudo. The order does not matter.'
                        : 'Sokmo waits for both servers. This page shows them as soon as they answer.',
                ];
            }
            const kind = left === app ? 'app' : 'database';
            return [
                'info',
                <>
                    <Name>{there.name}</Name> {placeInLife(there) === 'ready' ? 'is ready' : 'answered'}.{' '}
                    {commands.of(left)
                        ? `Now run the command on your ${kind} server.`
                        : `Sokmo waits for your ${kind} server.`}
                </>,
            ];
        }
        case 'working': {
            if (pair.unclear) {
                return [
                    'warn',
                    <>
                        Sokmo waits for <Name>{database.name}</Name> and does not know yet how the installation ended.
                    </>,
                ];
            }
            if (ordered(pair)) {
                return ['info', 'Sokmo makes both servers now. It takes a few minutes, and you can leave this page.'];
            }
            const one = [app, database].filter((server) => placeInLife(server) !== 'ready');
            return [
                'info',
                <>
                    Sokmo sets up {one.length === 1 ? <Name>{one[0].name}</Name> : 'both servers'} now. It takes a few
                    minutes, and you can leave this page.
                </>,
            ];
        }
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
                    <p className="text-fg [overflow-wrap:anywhere]">
                        {look === 'connected'
                            ? 'They share no private network, so they talk over the internet, encrypted. That works.'
                            : pair.message}
                    </p>
                    {look === 'connected' && (
                        <p className="text-fg-muted">
                            For a private one, put both into one private network at your provider. Then test again.
                        </p>
                    )}
                    {pair.detail && look === 'broken' && (
                        <p className="font-mono text-[11.5px] text-fg-muted [overflow-wrap:anywhere]">{pair.detail}</p>
                    )}
                </div>
                {manage && (
                    <Button
                        variant={look === 'broken' ? 'primary' : 'default'}
                        loading={busy}
                        loadingText="Trying"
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
    const program = partName(pair.database.question?.postgresql ? 'postgresql' : pair.kind);
    const apart = pair.shares_network === false;
    const own = !ordered(pair);
    const network: ChainPart =
        own && pair.network === null
            ? {
                  icon: 'network',
                  title: 'Network',
                  text: 'Private if they share one, else encrypted',
                  state: look === 'testing' ? 'running' : 'pending',
              }
            : own
              ? {
                    icon: pair.network === 'private' ? 'network' : 'https',
                    title: pair.network === 'private' ? 'Private network' : 'Encrypted',
                    text: pair.network === 'private' ? 'Both servers are in it' : 'Nobody on the way can read it',
                    state: look === 'connected' ? 'ok' : 'pending',
                }
              : pair.network === 'encrypted' || apart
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
        const waits = {
            text: own ? `Opens ${program} for the app server only` : `Waits for ${program}`,
            state: 'pending',
        } as const;
        const proof = {
            text: own ? `The app server tries to reach ${program}` : `Proves that the app server reaches ${program}`,
            state: 'pending',
        } as const;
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
