import { router, useHttp } from '@inertiajs/react';
import { useEffect, useState, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { CommandBox } from '@/components/CommandBox';
import { Banner, FormAlert } from '@/components/FormAlert';
import { Icon } from '@/components/Icon';
import { PartMark, partName, ProviderMark } from '@/components/icons/Chips';
import { Logo } from '@/components/Logo';
import { Segmented } from '@/components/Segmented';
import { roleTitle } from '@/components/ServerRole';
import { StepIcon, type StepState } from '@/components/Steps';
import { useNow } from '@/hooks/useNow';
import { FormLayout } from '@/layouts/FormLayout';
import { cn } from '@/lib/cn';
import { checkGroups, HOST_CHANGED, type CheckGroup } from '@/lib/connectChecks';
import { plural } from '@/lib/format';
import { commandFor, handoff, type InstallCommand } from '@/lib/installCommand';
import { stepStatusLabel } from '@/lib/status';
import type { ServerDetail } from '@/types/models';

import { ReadOnlyNote, Summary } from './bits';
import { EditServer } from './EditServer';
import { AnotherServer } from './Found';
import { HostKeyCard } from './HostKey';
import { RemoveServerButton } from './RemoveServer';

/** `waiting`: a command is out. `idle`: none is. `failed`: it answered, and a check failed. */
type Line = 'waiting' | 'idle' | 'failed' | 'connected';

/** The server, Sokmo, and the line between them. */
export function ConnectPicture({ server, line, note }: { server: ServerDetail; line: Line; note?: string }) {
    const failed = server.connection?.checks?.filter(([, state]) => state === 'failed').length ?? 0;
    const words: Record<Line, string> = {
        waiting: 'Waiting for your server',
        idle: 'Not connected yet',
        failed: server.connection?.host_changed
            ? 'It answered with another host key'
            : `It answered, ${plural(failed || 1, 'check')} failed`,
        connected: 'Connected',
    };
    const solid = line === 'connected' || line === 'failed';
    return (
        <div className="border-b border-line px-4 pt-6 pb-5">
            <div className="relative mx-auto max-w-[580px]">
                <div className="flex items-start">
                    <End
                        server
                        name={server.name}
                        about={roleTitle(server.role)}
                        bad={line === 'failed'}
                        mark={<ProviderMark provider={server.provider} size={24} />}
                    />
                    {/* From the edge of one tile to the edge of the other: a tile is 56 wide in its column. */}
                    <div
                        aria-hidden="true"
                        className={cn(
                            'relative -mx-6 mt-[27px] h-0.5 min-w-0 flex-1 sm:-mx-[52px]',
                            line === 'waiting' && 'text-info-fg',
                            line === 'connected' && 'text-accent-fg',
                            (line === 'idle' || line === 'failed') && 'text-line-strong',
                        )}
                    >
                        {solid ? (
                            <span className="ui-answered absolute inset-0 bg-current" />
                        ) : (
                            <span className="absolute inset-0 bg-[repeating-linear-gradient(90deg,currentColor_0_5px,transparent_5px_10px)] opacity-60" />
                        )}
                        {line === 'waiting' && (
                            <span className="absolute inset-x-0 -top-0.5 h-1.5 overflow-hidden">
                                <span className="ui-calling absolute inset-0">
                                    <i className="absolute top-0 left-0 size-1.5 rounded-full bg-current" />
                                </span>
                            </span>
                        )}
                        {line === 'connected' && (
                            <span className="absolute top-1/2 left-1/2 grid size-[22px] -translate-1/2 place-items-center rounded-full border-2 border-current bg-panel">
                                <StepIcon state="ok" size={12} className="text-accent-fg" />
                            </span>
                        )}
                    </div>
                    <End name="Sokmo" about="This panel" mark={<Logo wordmark={false} size={24} />} />
                </div>
                <p
                    role="status"
                    className={cn(
                        'mt-3.5 text-center text-[13px] leading-[18px] font-medium sm:absolute sm:inset-x-40 sm:top-[42px] sm:mt-0',
                        line === 'failed' ? 'text-danger-fg' : 'text-fg',
                    )}
                >
                    {note ?? words[line]}
                </p>
            </div>
        </div>
    );
}

function End({
    name,
    about,
    mark,
    bad = false,
    server = false,
}: {
    name: string;
    about: string;
    mark: ReactNode;
    bad?: boolean;
    /** The name of a server stands in the font for code. */
    server?: boolean;
}) {
    return (
        <div className="relative z-10 grid w-26 shrink-0 justify-items-center text-center sm:w-40">
            <span
                aria-hidden="true"
                className={cn(
                    'relative grid size-14 place-items-center rounded-xl border',
                    bad ? 'border-danger-fg bg-danger-muted' : 'border-line-strong bg-panel',
                )}
            >
                {mark}
                {bad && (
                    <span className="absolute -top-2 -right-2 grid size-5 place-items-center rounded-full border border-danger-line bg-panel">
                        <StepIcon state="failed" size={12} />
                    </span>
                )}
            </span>
            <span
                title={name}
                className={cn(
                    'mt-2 line-clamp-2 max-w-full text-[13px] leading-[18px] font-semibold text-fg [overflow-wrap:anywhere]',
                    server && 'font-mono',
                )}
            >
                {name}
            </span>
            <span className="text-[12px] leading-4 text-fg-muted">{about}</span>
        </div>
    );
}

/** How long a command works. */
export const HOUR = 3_600_000;

/** How long the command still works, as a bar of its one hour and in words. */
function TimeLeft({ until, now, shown }: { until: string; now: number; shown: boolean }) {
    const left = Math.max(0, Date.parse(until) - now);
    const minutes = Math.floor(left / 60_000);
    return (
        <div className="grid min-w-0 gap-1.5">
            <span className="text-[12.5px] leading-4 text-fg-2">
                {shown ? 'Works for' : 'The last one works for'}{' '}
                {minutes > 0 ? plural(minutes, 'more minute') : 'less than a minute'}
            </span>
            <span aria-hidden="true" className="h-1 w-full overflow-hidden rounded-full bg-line-strong/60 sm:w-52">
                <span
                    className="ui-meter block h-full rounded-full bg-fg-muted"
                    style={{ '--v': `${Math.min(100, (left / HOUR) * 100)}%` } as React.CSSProperties}
                />
            </span>
        </div>
    );
}

export const clients = [
    { value: 'curl', label: 'curl' },
    { value: 'wget', label: 'wget' },
] as const;

/** What stands in the place of a command that cannot be shown, as high as the command that will stand there. */
export function NoCommand({
    title,
    id,
    low = false,
    as: Title = 'h2',
    action,
    children,
}: {
    title: string;
    id?: string;
    as?: 'h2' | 'h3';
    low?: boolean;
    action?: ReactNode;
    children: ReactNode;
}) {
    return (
        <div
            className={cn(
                'flex flex-col items-center justify-center gap-2.5 rounded-md border border-dashed border-line-strong px-4 py-5 text-center',
                !low && 'sm:min-h-[173px]',
            )}
        >
            <Icon name="terminal" size={20} className="text-fg-muted" />
            <div className="grid min-w-0 max-w-[52ch] gap-1 text-ui text-balance">
                <Title id={id} className="font-medium text-fg">
                    {title}
                </Title>
                <p className="text-fg-muted">{children}</p>
            </div>
            {action}
        </div>
    );
}

/** A server that did not connect yet: its command, or why there is none. */
export function Waiting({ server, reveal }: { server: ServerDetail; reveal: boolean }) {
    const [command, setCommand] = useState(() => commandFor(server.id));
    const [client, setClient] = useState<'curl' | 'wget'>('curl');
    const now = useNow(10000);
    const [error, setError] = useState('');
    const renew = useHttp<Record<string, never>, InstallCommand>({});
    useEffect(() => {
        handoff();
    }, []);
    const state = server.connection;
    if (!state) return null;
    const expired = Date.parse(state.expires_at) <= now;
    const active = state.active && !expired;
    const shown = active && command?.expires_at === state.expires_at ? command : undefined;
    const failed = state.failures.length > 0;
    // The card of the host key below says this at length.
    const hints = state.failures.filter((hint) => !(state.host_changed && hint.startsWith(HOST_CHANGED)));

    const byHand = Boolean(state.checks?.some(([check, result]) => check === 'Public IP' && result === 'failed'));

    async function replace() {
        setError('');
        try {
            const next = await renew.post(`/servers/${server.id}/connect`);
            setCommand(next);
            router.reload({ only: ['server'] });
        } catch {
            setError('Couldn’t get a new command. Reload the page and try again.');
        }
    }

    return (
        <FormLayout level={!state.host_changed} aside={<ConnectSteps server={server} reveal={reveal} />}>
            <Card as="section" aria-labelledby="connect-title" className="flex flex-col">
                <ConnectPicture server={server} line={failed ? 'failed' : active ? 'waiting' : 'idle'} />
                <div className="grid min-w-0 grow grid-cols-1 content-start gap-3.5 p-4">
                    {hints.length > 0 && (
                        <Banner
                            tone="warning"
                            title="Fix this first"
                            guide="connect-trouble"
                            actions={server.found?.asks && <AnotherServer server={server} />}
                        >
                            <ul className={cn('prose-width grid gap-1', hints.length > 1 && 'list-disc pl-4')}>
                                {hints.map((hint) => (
                                    <li key={hint}>{hint}</li>
                                ))}
                            </ul>
                        </Banner>
                    )}
                    {shown && (
                        <div className="grid gap-0.5">
                            <h2 id="connect-title" className="text-answer text-fg">
                                {failed ? 'Then run the same command again' : 'Run this on your server'}
                            </h2>
                            <p className="text-ui text-fg-muted">
                                As root, or as a user with sudo. Your provider’s web console works too.
                            </p>
                        </div>
                    )}
                    {shown ? (
                        <CommandBox
                            value={client === 'wget' ? shown.wget_command : shown.command}
                            label="Copy"
                            primary
                            choice={
                                <Segmented
                                    label="Download with"
                                    options={[...clients]}
                                    value={client}
                                    onChange={setClient}
                                    filter={false}
                                />
                            }
                        />
                    ) : active ? (
                        <NoCommand id="connect-title" title="Sokmo shows a command only once">
                            {failed
                                ? 'Get a new one and run it when this is fixed. The last one stops working then.'
                                : 'Did you run it? Then leave this page open. If not, get a new one, and the last one stops working.'}
                        </NoCommand>
                    ) : (
                        <NoCommand
                            id="connect-title"
                            low={state.host_changed}
                            title={expired ? 'The command has expired' : 'The last command no longer works'}
                        >
                            {state.host_changed
                                ? 'Check the host key below first.'
                                : 'A command works for one hour and one server. Get a new one to connect this server.'}
                        </NoCommand>
                    )}
                    <FormAlert messages={[error]} />
                    <div className="flex flex-wrap items-center gap-x-4 gap-y-3 max-sm:flex-col max-sm:items-stretch">
                        {active && <TimeLeft until={state.expires_at} now={now} shown={Boolean(shown)} />}
                        <ActionBar cancel="/servers" busy={renew.processing} className="sm:ml-auto sm:w-auto">
                            <Button
                                variant={shown || state.host_changed ? 'default' : 'primary'}
                                loading={renew.processing}
                                onClick={replace}
                            >
                                Get a new command
                            </Button>
                        </ActionBar>
                    </div>
                </div>
                {(!state.reported || byHand) && !server.droplet && (
                    <details className="group border-t border-line" open={byHand}>
                        <Summary icon="ssh-key">Can’t run commands on it?</Summary>
                        <div className="flex flex-wrap items-center gap-x-4 gap-y-3 px-4 pb-4 text-ui">
                            <p className="min-w-0 flex-[1_1_18rem] text-fg-muted">
                                Enter its IP address and SSH port, and add Sokmo’s key by hand. This cancels the
                                command.
                            </p>
                            <ActionBar className="ml-auto w-auto">
                                <EditServer server={server} manual />
                            </ActionBar>
                        </div>
                    </details>
                )}
                {/* A failed check may ask for another choice here. */}
                <details
                    className="group border-t border-line"
                    open={hints.some((hint) => hint.includes('Server options'))}
                >
                    <Summary icon="settings">Server options</Summary>
                    <div className="flex flex-wrap justify-end gap-2 px-4 pt-1.5 pb-4">
                        <EditServer server={server} />
                        <RemoveServerButton server={server} disabled={false} />
                    </div>
                </details>
            </Card>
            {state.host_changed && server.host_key_fingerprint && <HostKeyCard server={server} mismatch />}
        </FormLayout>
    );
}

/** For who may not connect it: the picture and the steps, without the command. */
export function WaitingFor({ server }: { server: ServerDetail }) {
    const failed = Boolean(server.connection?.failures.length);
    return (
        <FormLayout aside={<ConnectSteps server={server} />}>
            <Card>
                <ConnectPicture
                    server={server}
                    line={failed ? 'failed' : server.connection?.active ? 'waiting' : 'idle'}
                />
                <div className="p-4">
                    <ReadOnlyNote>An owner or admin runs a command on the server to connect it.</ReadOnlyNote>
                </div>
            </Card>
        </FormLayout>
    );
}

type Progress = 'done' | 'now' | 'failed' | 'later';

const spoken: Record<Progress, string> = { done: 'done', now: 'now', failed: 'failed', later: 'later' };

/** From the command to the first site, in order, with what is known of each step. */
export function ConnectSteps({ server, reveal = false }: { server: ServerDetail; reveal?: boolean }) {
    const state = server.connection;
    // One whose address was typed in answered without a command.
    const answered = Boolean(state ? state.reported : server.found);
    const failed = Boolean(state?.failures.length);
    const passed = answered && !failed;
    const setup: Progress = server.status === 'failed' ? 'failed' : passed && !state?.confirmation ? 'now' : 'later';
    const parts = [
        ...(server.programs ?? [])
            .filter((program) => program.state !== 'failed')
            .map(({ kind, version }) => ({ part: kind as string, name: `${partName(kind)} ${version}` })),
        ...(server.web_server ? [{ part: server.web_server as string, name: partName(server.web_server) }] : []),
    ];
    return (
        <Card as="section" aria-labelledby="steps-title" className="@container">
            <CardHeader id="steps-title" icon="logs" title="Steps" />
            <ol
                className={cn(
                    'grid grid-cols-1 gap-5 border-t border-line px-4 pt-3 pb-5 @2xl:gap-6',
                    server.role === 'database'
                        ? '@2xl:grid-cols-[1fr_1.7fr_1.2fr]'
                        : '@2xl:grid-cols-[1fr_1.7fr_1.2fr_.9fr]',
                )}
            >
                <Step number={1} title="Run the command" progress={answered ? 'done' : 'now'} />
                <Step number={2} title="Checks" progress={failed ? 'failed' : passed ? 'done' : 'later'}>
                    <Checks groups={checkGroups(server)} reveal={reveal} />
                </Step>
                <Step number={3} title="Setup" progress={setup}>
                    <ul className="grid gap-2">
                        {parts.map(({ part, name }) => (
                            <Part key={part} mark={<PartMark part={part} size={16} />}>
                                {name}
                            </Part>
                        ))}
                        <Part mark={<Icon name="firewall" size={16} className="text-fg-2" />}>Firewall</Part>
                        <Part mark={<Logo wordmark={false} size={15} />}>Sokmo agent</Part>
                    </ul>
                </Step>
                {server.role !== 'database' && <Step number={4} title="Add your first site" progress="later" last />}
            </ol>
        </Card>
    );
}

function Part({ mark, children }: { mark: ReactNode; children: ReactNode }) {
    return (
        <li className="flex items-center gap-2.5 text-[12.5px] leading-[18px] text-fg-2">
            <span aria-hidden="true" className="grid w-6 shrink-0 place-items-center">
                {mark}
            </span>
            {children}
        </li>
    );
}

function Step({
    number,
    title,
    progress,
    last = false,
    children,
}: {
    number: number;
    title: string;
    progress: Progress;
    last?: boolean;
    children?: ReactNode;
}) {
    return (
        <li
            aria-current={progress === 'now' ? 'step' : undefined}
            className="group/step relative grid min-w-0 grid-cols-[24px_minmax(0,1fr)] content-start gap-x-3 @2xl:grid-cols-1 @2xl:gap-y-2.5"
        >
            {!last && (
                <span
                    aria-hidden="true"
                    className={cn(
                        'absolute top-7 -bottom-4 left-[11.5px] w-px group-last/step:hidden @2xl:top-[11.5px] @2xl:-right-5 @2xl:bottom-auto @2xl:left-7 @2xl:h-px @2xl:w-auto',
                        progress === 'done' ? 'bg-success-line' : 'bg-line-strong',
                        // Beside each other, "Now" stands on this line.
                        progress === 'now' && '@2xl:left-[82px]',
                    )}
                />
            )}
            <span
                aria-hidden="true"
                className={cn(
                    'nums grid size-6 place-items-center rounded-full border text-[11.5px] font-semibold',
                    progress === 'done' && 'border-success-line',
                    progress === 'failed' && 'border-danger-line bg-danger-muted',
                    progress === 'now' && 'border-info-fg text-info-fg ring-1 ring-info-fg',
                    progress === 'later' && 'border-line-strong text-fg-muted',
                )}
            >
                {progress === 'done' || progress === 'failed' ? (
                    <StepIcon state={progress === 'done' ? 'ok' : 'failed'} size={14} />
                ) : (
                    number
                )}
            </span>
            <div className="min-w-0">
                <h3
                    className={cn(
                        'flex min-h-6 items-center justify-between gap-2 text-[13px] leading-[18px] font-medium',
                        progress === 'later' ? 'text-fg-2' : 'text-fg',
                    )}
                >
                    {title}
                    <span
                        className={cn(
                            progress === 'now'
                                ? 'shrink-0 rounded-full border border-info-line px-2 text-[11px] leading-[18px] font-medium whitespace-nowrap text-info-fg @2xl:absolute @2xl:top-0.5 @2xl:left-8'
                                : 'sr-only',
                        )}
                    >
                        {progress === 'now' ? 'Now' : `, ${spoken[progress]}`}
                    </span>
                </h3>
                {children && <div className="mt-2.5">{children}</div>}
            </div>
        </li>
    );
}

function Checks({ groups, reveal }: { groups: CheckGroup[]; reveal: boolean }) {
    return (
        <dl className="grid grid-cols-1 gap-2">
            {groups.map(({ key, icon, name, state, value }, index) => (
                <div
                    key={key}
                    style={reveal ? { animationDelay: `${index * 60}ms` } : undefined}
                    className={cn(
                        'grid grid-cols-[24px_4rem_minmax(0,1fr)] items-start gap-x-2.5 text-[12.5px] leading-[18px]',
                        reveal && 'motion-safe:animate-fade-in',
                    )}
                >
                    <dt className="col-span-2 grid grid-cols-subgrid text-fg-2">
                        <span aria-hidden="true" className="grid h-[18px] place-items-center">
                            {state === 'pending' ? (
                                <Icon name={icon} size={16} className="text-fg-muted" />
                            ) : (
                                <StepIcon state={state as StepState} size={14} />
                            )}
                        </span>
                        {name}
                        {state !== 'pending' && <span className="sr-only">, {stepStatusLabel[state]}</span>}
                    </dt>
                    <dd
                        className={cn(
                            'min-w-0 text-right [overflow-wrap:anywhere] @2xl:text-left',
                            state === 'pending' && 'text-fg-muted',
                            state === 'ok' && 'text-fg',
                            state === 'failed' && 'font-medium text-danger-fg',
                        )}
                    >
                        {value}
                    </dd>
                </div>
            ))}
        </dl>
    );
}
