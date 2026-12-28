import { tile } from '@/components/Tile';
import { Link } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { Icon } from '@/components/Icon';
import { ChevronRight } from '@/components/icons';
import { ProviderMark } from '@/components/icons/Chips';
import { PageHeader } from '@/components/PageHeader';
import { StatusMark } from '@/components/StatusLed';
import { cn } from '@/lib/cn';
import { plural } from '@/lib/format';
import type { Tone } from '@/lib/status';
import type { ConnectionsIndexPageProps } from '@/types/pages';

interface State {
    tone: Extract<Tone, 'ok' | 'info' | 'warn' | 'bad' | 'neutral'>;
    text: ReactNode;
    /** What went wrong and what to do, as its own page says it. */
    problem?: ReactNode;
}

interface Connection {
    name: string;
    /** What it is for, in a few words. */
    use: string;
    icon: ReactNode;
    href: string;
    state: State;
}

const none: State = { tone: 'neutral', text: 'Not connected' };

function githubState(
    { registered, installed }: NonNullable<ConnectionsIndexPageProps['github']>,
    pushes: ConnectionsIndexPageProps['pushes'],
): State {
    if (installed) {
        if (pushes === 'elsewhere')
            return { tone: 'warn', text: 'Pushes go elsewhere', problem: 'Open GitHub to check both addresses.' };
        return { tone: 'ok', text: 'Connected' };
    }
    if (!registered) return none;
    return {
        tone: 'warn',
        text: 'Not installed yet',
        problem:
            'The app is registered. Install it on the repositories you deploy, so GitHub tells Sokmo about pushes.',
    };
}

function storageState({ buckets, untested, failed }: ConnectionsIndexPageProps['storage']): State {
    if (buckets === 0) return none;
    if (failed.length > 0) {
        const [{ name, error }] = failed;
        return {
            tone: 'bad',
            text: buckets === 1 ? 'Failed' : `${failed.length} of ${plural(buckets, 'bucket')} failed`,
            problem: buckets === 1 ? error : `${name}: ${error}`,
        };
    }
    if (untested > 0) {
        return {
            tone: 'neutral',
            text: buckets === 1 ? '1 bucket, not tested' : `${untested} of ${buckets} buckets not tested`,
        };
    }
    return { tone: 'ok', text: plural(buckets, 'bucket') };
}

function aiState({ apps, tokens, waiting, expired }: ConnectionsIndexPageProps['ai']): State {
    if (expired) {
        return {
            tone: 'warn',
            text: 'Not finished',
            problem: (
                <>
                    <bdi>{expired}</bdi> did not collect its key in time, so it has no access. Start again from the app.
                </>
            ),
        };
    }
    if (waiting) {
        return {
            tone: 'info',
            text: (
                <>
                    Waiting for <bdi title={waiting}>{waiting}</bdi>
                </>
            ),
        };
    }
    const connected = [apps > 0 && plural(apps, 'app'), tokens > 0 && plural(tokens, 'token')]
        .filter(Boolean)
        .join(', ');
    return connected ? { tone: 'ok', text: connected } : none;
}

function digitaloceanState({ connected, problem }: NonNullable<ConnectionsIndexPageProps['digitalocean']>): State {
    if (!connected) return none;
    return problem ? { tone: 'bad', text: 'Token refused', problem } : { tone: 'ok', text: 'Connected' };
}

/** What is broken comes first, then what someone has to finish, what works, and what is not connected. */
function rank({ state }: Connection): number {
    if (state === none) return 3;
    return state.tone === 'bad' ? 0 : state.tone === 'warn' ? 1 : 2;
}

export default function ConnectionsIndex({
    github,
    pushes,
    storage,
    ai,
    digitalocean,
    can_manage,
}: ConnectionsIndexPageProps) {
    const connections: Connection[] = [];
    if (github) {
        connections.push({
            name: 'GitHub',
            use: pushes === 'elsewhere' ? 'Reads your repositories' : 'Deploys your sites when you push',
            icon: <Icon name="github" size={18} />,
            href: '/github',
            state: githubState(github, pushes),
        });
    }
    connections.push(
        {
            name: 'Storage',
            use: 'Buckets for backups and site files',
            icon: <Icon name="backup" size={18} />,
            href: '/storage',
            state: storageState(storage),
        },
        {
            name: 'AI clients',
            use: 'Apps that may use Sokmo over MCP',
            icon: <Icon name="agent" size={18} />,
            href: '/agents',
            state: aiState(ai),
        },
    );
    if (digitalocean) {
        connections.push({
            name: 'DigitalOcean',
            use: 'Creates new servers in your account',
            icon: <ProviderMark provider="digitalocean" />,
            href: '/servers/create/digitalocean',
            state: digitaloceanState(digitalocean),
        });
    }
    connections.sort((a, b) => rank(a) - rank(b));

    return (
        <>
            <PageHeader title="Connections" description="What Sokmo works with outside your servers." />
            <Card as="ul" aria-label="Connections" className="@container flex flex-col divide-y divide-line">
                {connections.map((connection) => (
                    <ConnectionRow key={connection.name} connection={connection} canManage={can_manage} />
                ))}
            </Card>
        </>
    );
}

function ConnectionRow({ connection, canManage }: { connection: Connection; canManage: boolean }) {
    const { name, use, icon, href, state } = connection;
    const connect = state === none && canManage;
    return (
        <li
            className={cn(
                'relative grid grid-cols-[2.25rem_minmax(0,1fr)_auto] items-center gap-x-3 px-4 py-3.5 first:rounded-t-lg last:rounded-b-lg',
                '@[44rem]:grid-cols-[2.25rem_minmax(0,1fr)_minmax(0,15rem)_5.5rem]',
                !connect && 'transition-colors duration-[120ms] hover:bg-hover',
            )}
        >
            <span aria-hidden="true" className={cn(tile.md, 'border border-line bg-raised text-fg-2')}>
                {icon}
            </span>
            <div className="flex min-w-0 flex-col gap-0.5 max-sm:col-start-2 max-sm:row-start-1">
                <h2 className="text-[13px] font-semibold text-fg">
                    {connect ? (
                        name
                    ) : (
                        // The whole row is the link.
                        <Link href={href} className="after:absolute after:inset-0 after:rounded-[inherit]">
                            {name}
                        </Link>
                    )}
                </h2>
                <p className="text-[12px] leading-snug text-fg-muted max-sm:truncate">
                    <span className={cn(Boolean(state.problem) && 'max-sm:hidden')}>{use}</span>
                    {/* On a phone the page of the connection has the whole of it. */}
                    {state.problem && <span className="text-fg-2 sm:hidden">{state.problem}</span>}
                </p>
            </div>
            <p
                className={cn(
                    'flex min-w-0 items-baseline gap-1.5 text-[12px] leading-snug',
                    'sm:@max-[44rem]:col-span-2 @max-[44rem]:col-start-2 sm:@max-[44rem]:row-start-2 sm:@max-[44rem]:mt-1.5',
                    // On a phone at the end of the name's line. "Connect" already says that there is none.
                    'max-sm:row-start-1 max-sm:max-w-[68%] max-sm:self-start max-sm:justify-self-end',
                    connect && 'max-sm:sr-only',
                    state.tone === 'bad' ? 'text-danger-fg' : state.tone === 'warn' ? 'text-attention-fg' : 'text-fg-2',
                    state === none && 'text-fg-muted',
                )}
            >
                <StatusMark tone={state.tone} className="translate-y-px" />
                <span
                    title={typeof state.text === 'string' ? state.text : undefined}
                    className="min-w-0 [overflow-wrap:anywhere] max-sm:truncate"
                >
                    {state.text}
                </span>
            </p>
            <span className="flex justify-end text-fg-subtle @max-[44rem]:col-start-3 @max-[44rem]:row-start-1">
                {connect ? (
                    <Button href={href} size="sm" variant="default">
                        Connect<span className="sr-only"> {name}</span>
                    </Button>
                ) : (
                    <ChevronRight size={16} aria-hidden="true" />
                )}
            </span>
            {state.problem && (
                <p className="col-span-2 col-start-2 mt-1.5 max-w-[80ch] text-[12px] leading-normal text-fg-2 [overflow-wrap:anywhere] max-sm:hidden">
                    {state.problem}
                </p>
            )}
        </li>
    );
}
