import type { ReactNode } from 'react';

import { StatusPill } from '@/components/Badge';
import { Button } from '@/components/Button';
import { CommandBox } from '@/components/CommandBox';
import { Icon } from '@/components/Icon';
import { BrandMark, PartMark, partName } from '@/components/icons/Chips';
import { Logo } from '@/components/Logo';
import { ReadOnlyNote } from '@/components/server/bits';
import { NoCommand } from '@/components/server/Connect';
import { BeforeQuestion } from '@/components/server/BeforeQuestion';
import { AnotherServer } from '@/components/server/Found';
import { StepBar, StepIcon } from '@/components/Steps';
import { cn } from '@/lib/cn';
import { checkGroups, HOST_CHANGED } from '@/lib/connectChecks';
import { plural } from '@/lib/format';
import { stepStatusLabel, type Tone } from '@/lib/status';
import type { MakingPair, MakingServer } from '@/types/making';
import type { StepStatus } from '@/types/models';

import type { Commands } from './commands';
import { placeInLife, type At } from './pairLook';
import { PairQuestion } from './PairQuestion';

type Role = 'app' | 'database';

const words = { app: 'app server', database: 'database server' };
const pills: Partial<Record<At, [Tone, string]>> = {
    check: ['bad', 'Check failed'],
    question: ['warn', 'Needs you'],
    page: ['warn', 'Waits for you'],
    setup: ['info', 'Setting up'],
    ready: ['ok', 'Ready'],
};

export function OwnPill({ server }: { server: MakingServer }) {
    const pill = pills[placeInLife(server)];
    return pill && <StatusPill tone={pill[0]}>{pill[1]}</StatusPill>;
}

/** A server that somebody has already, from its command to its setup. */
export function OwnServer({
    pair,
    role,
    commands,
    manage,
}: {
    pair: MakingPair;
    role: Role;
    commands: Commands;
    manage: boolean;
}) {
    const server = pair[role];
    const at = placeInLife(server);
    const parts = partsOf(pair, role);
    switch (at) {
        case 'question':
            if (manage && server.question?.before) {
                return (
                    <div className="px-4 pt-0.5 pb-4">
                        <BeforeQuestion server={server} before={server.question.before} />
                    </div>
                );
            }
            if (manage) return <PairQuestion server={server} />;
            return <Reader>An owner or admin says what happens to this server.</Reader>;
        case 'page':
            return (
                <div className="flex px-4 pb-4">
                    <Button variant="default" href={`/servers/${server.id}`}>
                        Open the server
                    </Button>
                </div>
            );
        case 'setup':
        case 'ready': {
            const done = server.steps.filter(({ status }) => status === 'ok').length;
            return (
                <>
                    {at === 'setup' && <StepBar total={server.steps.length} done={done} className="px-4 pb-3.5" />}
                    <Passed server={server} />
                    <Installed parts={parts} />
                </>
            );
        }
        default:
            return (
                <>
                    {at === 'check' && <Fix server={server} manage={manage} />}
                    {manage ? (
                        <Command server={server} role={role} commands={commands} failed={at === 'check'} />
                    ) : (
                        <Reader>An owner or admin runs a command on this server.</Reader>
                    )}
                    <Checks server={server} />
                    <Setup parts={parts} />
                </>
            );
    }
}

const Reader = ({ children }: { children: ReactNode }) => (
    <div className="px-4 pb-4">
        <ReadOnlyNote>{children}</ReadOnlyNote>
    </div>
);

/** Its command, or a way to get one. */
function Command({
    server,
    role,
    commands,
    failed,
}: {
    server: MakingServer;
    role: Role;
    commands: Commands;
    failed: boolean;
}) {
    if (server.connection?.failures.some((hint) => hint.startsWith(HOST_CHANGED))) return null;
    const command = commands.of(server);
    if (command) {
        return (
            <div className="@container grid grid-cols-1 gap-2.5 px-4 pt-0.5 pb-4">
                <h3 className="text-answer text-fg">
                    {failed ? 'Then run the same command again' : `Run this on your ${words[role]}`}
                </h3>
                <CommandBox
                    value={commands.client === 'wget' ? command.wget_command : command.command}
                    label={`Copy ${role} command`}
                    primary
                    choice={
                        <span className="flex min-w-0 items-center gap-2 pl-2 text-[12px] font-medium text-fg-2">
                            <Icon name="terminal" size={14} />
                            <span className="hidden @min-[19rem]:block">Terminal</span>
                        </span>
                    }
                />
            </div>
        );
    }
    const active = commands.active(server);
    return (
        <div className="px-4 pt-0.5 pb-4">
            <NoCommand
                as="h3"
                title={
                    failed
                        ? 'Then run the command again'
                        : active
                          ? `Did you run the ${role} command?`
                          : `Your ${words[role]} needs a command`
                }
                action={
                    <Button
                        variant="default"
                        loading={commands.busy.includes(server.id)}
                        disabled={commands.busy.length > 0}
                        onClick={() => commands.renew([server])}
                    >
                        {active ? `Get a new ${role} command` : `Get the ${role} command`}
                    </Button>
                }
            >
                {failed
                    ? 'Sokmo shows a command only once. Get a new one if you no longer have it.'
                    : active
                      ? 'Then wait here. Sokmo shows a command only once, so if not, get a new one.'
                      : 'A command works for one hour and one server.'}
            </NoCommand>
        </div>
    );
}

/** What is wrong, as what to do about it. */
function Fix({ server, manage }: { server: MakingServer; manage: boolean }) {
    const { failures = [] } = server.connection ?? {};
    // These two are answered on the page of the server.
    const there = failures.some((hint) => hint.startsWith(HOST_CHANGED) || hint.includes('Server options'));
    return (
        <div className="grid gap-3 px-4 pb-3.5">
            <ul role="alert" className="grid gap-1.5">
                {failures.map((hint) => (
                    <li key={hint} className="grid grid-cols-[16px_minmax(0,1fr)] gap-x-2.5">
                        <span className="grid h-[18px] place-items-center text-danger-fg">
                            <Icon name="alert" size={16} />
                        </span>
                        <span className="text-[13px] leading-[18px] font-medium text-fg [overflow-wrap:anywhere]">
                            {hint}
                        </span>
                    </li>
                ))}
            </ul>
            {manage && (there || server.question) && (
                <div className="flex flex-wrap gap-2">
                    {there && (
                        <Button variant="default" href={`/servers/${server.id}`}>
                            Open the server
                        </Button>
                    )}
                    {server.question && <AnotherServer server={server} />}
                </div>
            )}
        </div>
    );
}

/** One line of what comes after the command: its name, and the parts beside it. */
function Row({ title, children }: { title: string; children: ReactNode }) {
    return (
        <div className="grid grid-cols-[52px_minmax(0,1fr)] gap-x-3 border-t border-line-muted px-4 py-2.5">
            <h4 className="text-[12px] leading-5 text-fg-muted">{title}</h4>
            <ul className="flex min-w-0 flex-wrap gap-x-4 gap-y-1">{children}</ul>
        </div>
    );
}

function Chip({ mark, state, children }: { mark: ReactNode; state: StepStatus; children: ReactNode }) {
    return (
        <li
            className={cn(
                'flex min-h-5 items-center gap-1.5 text-[12.5px] leading-5 whitespace-nowrap',
                state === 'pending' ? 'text-fg-muted' : state === 'failed' ? 'text-danger-fg' : 'text-fg-2',
            )}
        >
            <span aria-hidden="true" className="grid h-5 shrink-0 place-items-center">
                {mark}
            </span>
            {children}
            {state !== 'pending' && (
                <>
                    <StepIcon state={state} size={12} />
                    <span className="sr-only">({stepStatusLabel[state]})</span>
                </>
            )}
        </li>
    );
}

function Checks({ server }: { server: MakingServer }) {
    return (
        <Row title="Checks">
            {checkGroups(server).map(({ key, icon, name, state }) => (
                <Chip key={key} state={state} mark={<Icon name={icon} size={16} />}>
                    {name}
                </Chip>
            ))}
        </Row>
    );
}

/** What the server told about itself. On a phone it is one line. */
function Passed({ server }: { server: MakingServer }) {
    const groups = checkGroups(server).filter(({ state }) => state !== 'pending');
    if (groups.length === 0) return null;
    return (
        <>
            <p className="flex h-11 items-center gap-2.5 border-t border-line-muted px-4 text-[12.5px] text-fg-2 md:hidden">
                <StepIcon state="ok" />
                {plural(groups.length, 'check')} passed
            </p>
            <ul className="hidden border-t border-line-muted py-1.5 md:grid">
                {groups.map(({ key, icon, name, state, value }) => (
                    <li key={key} className={line}>
                        <Icon name={icon} size={16} className="text-fg-2" />
                        <span className="text-fg">{name}</span>
                        <span
                            title={value}
                            className="-my-1 min-w-0 flex-1 truncate py-1 text-right text-fg-muted tabular-nums"
                        >
                            {value}
                        </span>
                        <StepIcon state={state} />
                    </li>
                ))}
            </ul>
        </>
    );
}

const line = 'flex h-8 items-center gap-2.5 px-4 text-[12.5px] leading-[18px]';

interface Part {
    key: string;
    name: string;
    mark: ReactNode;
    state: StepStatus;
}

/** The programs that Sokmo installs, each with where its step is. */
function partsOf(pair: MakingPair, role: Role): Part[] {
    const { steps, web_server, question } = pair[role];
    const stateOf = (key: string) => steps.find((step) => step.key === key)?.status ?? 'pending';
    // An old MySQL or MariaDB stays the only one on its machine.
    const second = pair.kind !== 'postgresql' && !question?.postgresql;
    const program = (part: string, name: string): Part => ({
        key: part,
        name,
        mark: <PartMark part={part} size={16} />,
        state: stateOf(part),
    });
    return [
        ...(role === 'app'
            ? [
                  {
                      key: web_server,
                      name: partName(web_server),
                      mark: <BrandMark name={web_server} size={web_server === 'caddy' ? 20 : 16} />,
                      state: stateOf(web_server),
                  },
              ]
            : [
                  ...(second ? [program(pair.kind, `${partName(pair.kind)} ${pair.version}`)] : []),
                  program('postgresql', pair.kind === 'postgresql' ? `PostgreSQL ${pair.version}` : 'PostgreSQL'),
              ]),
        {
            key: 'firewall',
            name: 'Firewall',
            mark: <Icon name="firewall" size={16} className="text-fg-2" />,
            state: stateOf('firewall'),
        },
        { key: 'agent', name: 'Sokmo agent', mark: <Logo wordmark={false} size={15} />, state: stateOf('agent') },
    ];
}

function Setup({ parts }: { parts: Part[] }) {
    return (
        <Row title="Setup">
            {parts.map(({ key, name, mark, state }) => (
                <Chip key={key} mark={mark} state={state}>
                    {name}
                </Chip>
            ))}
        </Row>
    );
}

/** The same as rows, where the card of the other server stands beside this one. */
function Installed({ parts }: { parts: Part[] }) {
    return (
        <>
            <div className="md:hidden">
                <Setup parts={parts} />
            </div>
            <ul className="hidden border-t border-line-muted py-1.5 md:grid">
                {parts.map(({ key, name, mark, state }) => (
                    <li key={key} className={line}>
                        <span aria-hidden="true" className="grid w-4 shrink-0 place-items-center">
                            {mark}
                        </span>
                        <span className={cn('flex-1', state === 'pending' ? 'text-fg-muted' : 'text-fg')}>{name}</span>
                        {state === 'running' && <span className="text-info-fg">Now</span>}
                        <StepIcon state={state} />
                        <span className="sr-only">({stepStatusLabel[state]})</span>
                    </li>
                ))}
            </ul>
        </>
    );
}
