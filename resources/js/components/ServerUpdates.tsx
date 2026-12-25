import { Link, router } from '@inertiajs/react';
import { Fragment, useState, type ReactNode } from 'react';

import { ConfirmButton } from '@/components/Actions';
import { Badge } from '@/components/Badge';
import { partName } from '@/components/icons/Chips';
import { StatusMark } from '@/components/StatusLed';
import { Time } from '@/components/Time';
import { formatList, plural, pluralWord } from '@/lib/format';
import { phpReload } from '@/lib/phpValues';
import type { OldFiles, ServerUpdates, UpdateSource, UpdatesNote, WaitingUpdate } from '@/types/models';

/** Longer lists end with "and 4 more". */
const NAMED = 3;

const problems: Record<NonNullable<UpdateSource['problem']>, string> = {
    busy: 'another program was using apt',
    signature: 'its signature is not valid',
    expired: 'its package lists are out of date',
    unreachable: 'it does not answer',
    missing: 'the server no longer has it as a source',
    unreadable: 'its package lists are not readable',
};

/** What waits, in a person's words: "PHP 8.4.29", "4 Ubuntu security packages". */
export function waitingName(update: WaitingUpdate): string {
    switch (update.kind) {
        case 'php':
            return update.release || update.program
                ? `PHP ${update.release ?? update.program}`
                : plural(update.packages, 'PHP package');
        case 'postgresql':
        case 'mysql':
        case 'mariadb': {
            const name = partName(update.kind);
            return update.release || update.program
                ? `${name} ${update.release ?? update.program}`
                : plural(update.packages, `${name} package`);
        }
        case 'ubuntu_security':
            return plural(update.packages, 'Ubuntu security package');
        case 'kernel':
            return 'Linux kernel';
        case 'other':
            return plural(update.packages, 'other package');
        default:
            return plural(update.packages, 'package');
    }
}

function Quiet({ children }: { children: ReactNode }) {
    return <span className="block text-[12px] text-fg-muted [overflow-wrap:anywhere]">{children}</span>;
}

function SourceProblem({ source }: { source: UpdateSource }) {
    return (
        <Quiet>
            {source.current ? 'The last look could not read ' : 'The server could not read '}
            {source.name}
            {!source.current && source.read_at && (
                <>
                    {' since '}
                    <Time at={source.read_at} mode="datetime" />
                </>
            )}
            {source.problem ? `: ${problems[source.problem] ?? problems.unreadable}.` : '.'}
        </Quiet>
    );
}

function reasonText(updates: ServerUpdates): string | null {
    switch (updates.reason) {
        case 'silent':
            return 'The server does not answer.';
        case 'no_answer':
            return 'The server has not looked yet. Its first answer comes within a few minutes.';
        case 'plan':
            return 'apt on the server could not say what waits.';
        case 'newer':
            return `${plural(updates.skipped, 'part')} of the answer ${pluralWord(updates.skipped, 'is', 'are')} new to this version of Sokmo. Update Sokmo to read ${pluralWord(updates.skipped, 'it', 'them')}.`;
        default:
            return null;
    }
}

/** The value of the "Updates" row on the server page. */
export function UpdatesSummary({
    updates,
    security,
    agent,
}: {
    updates: ServerUpdates;
    /** What Ubuntu itself counts. The only number a server with an older agent has. */
    security?: number | null;
    /** What gets a server with an older agent the one that says more. */
    agent?: ReactNode;
}) {
    if (updates.reason === 'agent') {
        return (
            <span className="grid gap-0.5">
                <span className="text-fg-muted">
                    {typeof security === 'number'
                        ? `Ubuntu counts ${security === 0 ? 'no security updates' : plural(security, 'security update')}`
                        : 'Not known'}
                </span>
                <Quiet>
                    {typeof security === 'number' && 'PHP and PostgreSQL are not in this number. '}
                    {agent}
                </Quiet>
            </span>
        );
    }
    const fixes = updates.waiting.filter((update) => update.kind !== 'other');
    const others = updates.waiting.find((update) => update.kind === 'other');
    const reason = reasonText(updates);
    return (
        <span className="grid gap-1">
            {updates.state === 'unknown' && (
                <Badge tone="warn" className="justify-self-start">
                    <StatusMark tone="warn" pulse={false} />
                    {updates.waiting.length > 0 ? 'May be incomplete' : 'Not known'}
                </Badge>
            )}
            {fixes.length > 0 && (
                <span className="flex flex-wrap items-center gap-x-3 gap-y-1">
                    {fixes.map((update) => (
                        <Badge key={`${update.kind}-${update.program ?? ''}`} tone="warn">
                            {waitingName(update)}
                        </Badge>
                    ))}
                    <span className="text-fg-muted">
                        {fixes.length === 1 && fixes[0].packages === 1 ? 'waits' : 'wait'}
                    </span>
                </span>
            )}
            {updates.state !== 'unknown' && fixes.length === 0 && (
                <span className="text-fg-muted">{others ? 'No security update waits' : 'Up to date'}</span>
            )}
            {reason && <Quiet>{reason}</Quiet>}
            {fixes.length > 0 && updates.state !== 'unknown' && (
                <Quiet>
                    The server installs {fixes.length === 1 ? 'it' : 'them'} by itself, within about a day.{' '}
                    {fixes.some((update) => update.kind === 'kernel') &&
                        'A new kernel works after a restart of the server.'}
                </Quiet>
            )}
            {updates.sources.map((source) => (
                <SourceProblem key={`${source.kind}-${source.name}`} source={source} />
            ))}
            {others && (
                <Quiet>
                    {plural(others.packages, 'other package')} can be updated. The server leaves{' '}
                    {others.packages === 1 ? 'it' : 'them'} to you.
                </Quiet>
            )}
        </span>
    );
}

/** Some of them by name, and how many more. */
export function OldNames({ rows }: { rows: OldFiles[] }) {
    const shown = rows.length > NAMED + 1 ? rows.slice(0, NAMED) : rows;
    const more = rows.length - shown.length;
    return (
        <>
            {shown.map((row, index) => (
                <Fragment key={row.site_id ?? row.name}>
                    {index > 0 && (index === shown.length - 1 && more === 0 ? ' and ' : ', ')}
                    {row.site_id ? (
                        <Link href={`/sites/${row.site_id}`} className="text-fg underline-offset-2 hover:underline">
                            {row.name}
                        </Link>
                    ) : (
                        <span className="text-fg">{row.name}</span>
                    )}
                </Fragment>
            ))}
            {more > 0 && ` and ${more} more`}
        </>
    );
}

/** Reloads PHP sites and restarts services. Rust and Go sites and PostgreSQL are never part of it. */
export function RestartOldFiles({
    serverId,
    serverName,
    rows,
    started = false,
    children = 'Restart',
}: {
    serverId: string;
    serverName: string;
    rows: OldFiles[];
    /** The agent also reloads sites that started during an installation. */
    started?: boolean;
    children?: ReactNode;
}) {
    const [busy, setBusy] = useState(false);
    const sites = rows.filter((row) => row.kind === 'php_site').length;
    const services = rows.filter((row) => row.kind === 'service').length;
    if (sites + services === 0) {
        return null;
    }
    const what = formatList(
        [sites > 0 ? plural(sites, 'PHP site') : '', services > 0 ? plural(services, 'service') : ''].filter(Boolean),
    );
    const effects = [
        // Always: the old files can be those of a worker, and a site that lacks an extension is not in the rows.
        `If the web processes of a PHP site use old files${started ? ' or started during an installation' : ''}, they reload. ${phpReload}`,
        services > 0 ? 'A service is away for a moment; if it is the web server, open requests can fail.' : '',
        'Rust and Go sites and PostgreSQL stay as they are.',
    ];
    return (
        <ConfirmButton
            size="sm"
            srLabel={what}
            question={`Restart ${what} on ${serverName}?`}
            description={effects.filter(Boolean).join(' ')}
            confirmLabel="Restart"
            busyLabel="Restarting"
            confirmVariant="primary"
            busy={busy}
            onConfirm={() =>
                router.post(
                    `/servers/${serverId}/maintenance`,
                    { operation: 'restart_services' },
                    { preserveScroll: true, onStart: () => setBusy(true), onFinish: () => setBusy(false) },
                )
            }
        >
            {children}
        </ConfirmButton>
    );
}

const notes: Record<UpdatesNote, { text: string; title: string; className?: string }> = {
    waiting: { text: 'updates wait', title: 'The server installs them by itself, within about a day.' },
    old_files: {
        text: 'programs need a restart',
        title: 'An update is installed, but some programs still run the version from before it. Open the server and press Updates to restart them.',
        className: 'text-attention-fg',
    },
    unknown: { text: 'updates unknown', title: 'Open the server to see why.' },
};

/** One or two words for a server in a list. Nothing when all is fine. */
export function ServerUpdatesNote({ note }: { note?: UpdatesNote | null }) {
    const shown = note && notes[note];
    return shown ? (
        <span className={shown.className} title={shown.title}>
            {shown.text}
        </span>
    ) : null;
}
