import { Link, router } from '@inertiajs/react';
import { Fragment, useState, type ReactNode } from 'react';

import { ConfirmButton } from '@/components/Actions';
import { partName } from '@/components/icons/Chips';
import { formatList, plural } from '@/lib/format';
import { phpReload } from '@/lib/phpValues';
import type { OldFiles, UpdatesNote, WaitingUpdate } from '@/types/models';

/** Longer lists end with "and 4 more". */
const NAMED = 3;

export function onHold(update: WaitingUpdate): boolean {
    return Boolean(update.held || update.blocked_by_hold);
}

/** What waits, in a person's words: "PHP 8.4.29", "4 Ubuntu security packages". */
export function waitingName(update: WaitingUpdate): string {
    if (update.held) return update.held;
    if (update.kept_database?.length) return formatList(update.kept_database);
    switch (update.kind) {
        case 'php':
            return update.release || update.program
                ? `PHP ${update.release ?? update.program}`
                : plural(update.packages, 'PHP package');
        case 'postgresql':
        case 'mysql':
        case 'mariadb':
        case 'nginx':
        case 'caddy': {
            const name = partName(update.kind);
            return update.release || update.program
                ? `${name} ${update.release ?? update.program}`
                : plural(update.packages, `${name} package`);
        }
        case 'ubuntu_security':
            return plural(update.packages, 'Ubuntu security package');
        case 'kernel':
            return 'Linux kernel';
        case 'sokmo':
            return 'sokmo-agent';
        case 'other':
            return plural(update.packages, 'other package');
        default:
            return plural(update.packages, 'package');
    }
}

/** The value of the "Updates" row of a server whose agent cannot say what waits. */
export function OlderAgent({
    security,
    agent,
}: {
    /** What Ubuntu itself counts. The only number it has. */
    security?: number | null;
    /** What gets the server an agent that says more. */
    agent?: ReactNode;
}) {
    return (
        <span className="grid gap-0.5">
            <span className="text-fg-muted">
                {typeof security === 'number'
                    ? `Ubuntu counts ${security === 0 ? 'no security updates' : plural(security, 'security update')}`
                    : 'Not known'}
            </span>
            <span className="block text-[12px] text-fg-muted [overflow-wrap:anywhere]">
                {typeof security === 'number' && 'PHP and PostgreSQL are not in this number. '}
                {agent}
            </span>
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
    waiting: {
        text: 'updates to check',
        title: 'Sokmo cannot tell whether they install by themselves. Open the server and press Updates.',
    },
    by_hand: {
        text: 'updates to install',
        title: 'Some of them do not install by themselves. Open the server and press Updates.',
        className: 'text-attention-fg',
    },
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
