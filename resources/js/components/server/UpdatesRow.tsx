import { Fragment, type ReactNode } from 'react';

import { Badge } from '@/components/Badge';
import { Icon } from '@/components/Icon';
import { PartMark, partName } from '@/components/icons/Chips';
import { onHold, waitingName } from '@/components/ServerUpdates';
import { StatusMark } from '@/components/StatusLed';
import { tile } from '@/components/Tile';
import { Time } from '@/components/Time';
import { cn } from '@/lib/cn';
import { plural, pluralWord } from '@/lib/format';
import type { ServerUpdates, UpdateSource, WaitingUpdate } from '@/types/models';

import { FixButton, type FixKind } from './FixDialog';

const problems: Record<NonNullable<UpdateSource['problem']>, string | null> = {
    // The next look repairs it.
    busy: null,
    signature: 'source has no valid signature',
    expired: 'source is out of date',
    unreachable: 'source does not answer',
    missing: 'source is missing',
    renamed: 'source changed its name',
    unreadable: 'source is not readable',
};

/** Whose logo a row has, as `PartMark` knows it. */
const logos: Partial<Record<WaitingUpdate['kind'] | UpdateSource['kind'], string>> = {
    ubuntu: 'ubuntu',
    ubuntu_security: 'ubuntu',
    kernel: 'ubuntu',
    php: 'php',
    postgresql: 'postgresql',
    mysql: 'mysql',
    mariadb: 'mariadb',
    nginx: 'nginx',
    caddy: 'caddy',
};

interface State {
    text: string;
    command?: string;
    at?: string;
    mode?: 'day' | 'datetime';
}

interface Row {
    logo?: string;
    name: string;
    states: State[];
    /** Somebody has to look at it. */
    warn: boolean;
    fix?: FixKind;
}

function sourceStates(source: UpdateSource): State[] {
    const states: State[] = [];
    const ends = source.key_ends_at;
    const ended = ends !== undefined && Date.parse(ends) < Date.now();
    const problem = source.problem && (source.problem in problems ? problems[source.problem] : problems.unreadable);
    // An ended key is why the signature is not valid.
    if (problem && !(ended && source.problem === 'signature')) states.push({ text: problem });
    if (ends) {
        states.push({ text: ended ? 'key ended on' : 'key ends on', at: ends, mode: 'day' });
        if (!source.agent_renews_key) states.push({ text: 'renew it where it came from' });
    }
    if (!source.current) {
        states.push(
            source.read_at ? { text: 'not read since', at: source.read_at, mode: 'datetime' } : { text: 'never read' },
        );
    }
    return states;
}

function updateState(update: WaitingUpdate, silent: boolean, canAct: boolean): State {
    if (!silent && update.blocked_by_hold) {
        const text = 'Waits because of a package on hold.';
        return canAct
            ? { text: `${text} This command lists the packages on hold on the server.`, command: 'apt-mark showhold' }
            : { text: `${text} Ask whoever manages the server to check why.` };
    }
    const name = update.held;
    if (!name || silent) return { text: waitingState(update, silent) };
    const command =
        canAct && /^[a-z0-9][a-z0-9+.-]+(?::[a-z0-9-]+)?$/.test(name) ? `sudo apt-mark unhold ${name}` : undefined;
    if (update.kept_database?.length) {
        const text = 'This database is on hold and nightly updates skip it.';
        return {
            text: command
                ? `${text} After you check why and lift the hold with this command, install the update yourself.`
                : `${text} Ask whoever manages the server to install the update after lifting the hold.`,
            command,
        };
    }
    const text = 'Someone put this package on hold.';
    return {
        text: command
            ? `${text} Check why first. To lift the hold, run this command on the server.`
            : `${text} Ask whoever manages the server to check why.`,
        command,
    };
}

function waitingState(update: WaitingUpdate, silent: boolean): string {
    const many = update.packages > 1 && /^\d/.test(waitingName(update));
    if (silent || !update.installer) return many ? 'wait' : 'waits';
    if (update.kept_database?.length) return 'Sokmo leaves this database alone. Install its updates yourself.';
    if (update.installer === 'person') return `install ${many ? 'them' : 'it'} yourself`;
    if (update.kind === 'kernel') return 'installs by itself, then needs a restart of the server';
    return `${many ? 'install by themselves' : 'installs by itself'}, within about a day`;
}

function sourceName(source: UpdateSource): string {
    if (source.kind === 'sokmo') return 'sokmo-agent';
    return source.kind in logos ? partName(source.kind) : source.name;
}

/** One row for each program: what waits for it, and what its source has. */
function rowsOf(updates: ServerUpdates, canAct: boolean): Row[] {
    const silent = updates.reason === 'silent';
    const agentBlocked = updates.waiting.some((update) => update.kind === 'sokmo' && update.blocked_by_hold);
    const left = updates.sources
        .map((source) => ({ source, states: sourceStates(source) }))
        .filter(({ states }) => states.length > 0);
    const row = (update: WaitingUpdate | undefined, about: typeof left): Row => {
        const byHand = update?.fix === true && update.installer === 'person';
        const fix = about.some(({ source }) => source.problem === 'renamed')
            ? 'rename'
            : update?.installer === 'person' && !onHold(update)
              ? 'updates'
              : !agentBlocked && about.some(({ source }) => source.key_ends_at && source.agent_renews_key)
                ? 'agent'
                : undefined;
        const states = about.flatMap(({ states }) => states);
        if (update) states.unshift(updateState(update, silent, canAct));
        return {
            logo: logos[update?.kind ?? about[0].source.kind],
            name: update ? waitingName(update) : sourceName(about[0].source),
            states,
            warn: byHand || about.length > 0,
            fix: silent ? undefined : fix,
        };
    };
    const waiting = updates.waiting.filter((update) => update.kind !== 'sokmo' || onHold(update));
    const rows = waiting
        .filter((update) => update.fix)
        .map((update) => {
            const kind = update.kind === 'ubuntu_security' ? 'ubuntu' : update.kind;
            const about = kind === 'unknown' ? [] : left.filter(({ source }) => source.kind === kind);
            // With two versions of PHP, the first has it.
            about.forEach((one) => left.splice(left.indexOf(one), 1));
            return row(update, about);
        });
    rows.push(...left.map((one) => row(undefined, [one])));
    return [
        ...rows.filter((one) => one.warn),
        ...rows.filter((one) => !one.warn),
        // Ordinary packages are no news.
        ...waiting.filter((update) => !update.fix).map((update) => row(update, [])),
    ];
}

function reasonText(updates: ServerUpdates, listed: boolean): string | null {
    switch (updates.reason) {
        case 'silent':
            return 'The server does not answer.';
        case 'no_answer':
            return 'The server has not looked yet. Its first answer comes within a few minutes.';
        case 'plan':
            return 'apt on the server could not say what waits.';
        case 'newer':
            return `${plural(updates.skipped, 'part')} of the answer ${pluralWord(updates.skipped, 'is', 'are')} new to this version of Sokmo. Update Sokmo to read ${pluralWord(updates.skipped, 'it', 'them')}.`;
        case 'source':
            return listed ? null : 'The server could not read its package sources.';
        default:
            return null;
    }
}

function summary(updates: ServerUpdates): string | null {
    const fixes = updates.waiting.filter((update) => update.fix);
    const forYou = fixes.filter((update) => update.installer === 'person').length;
    if (fixes.length > 0) {
        const all = `${plural(fixes.length, 'update')} ${pluralWord(fixes.length, 'waits', 'wait')}`;
        return forYou === 0 ? all : forYou === fixes.length ? `${all} for you` : `${all}, ${forYou} for you`;
    }
    if (updates.state === 'unknown') return null;
    return updates.waiting.some((update) => update.kind === 'other' || onHold(update))
        ? 'No security update waits'
        : 'Up to date';
}

function Command({ row, onFix }: { row: Row; onFix: (kind: FixKind) => void }) {
    const { fix, name } = row;
    return fix ? (
        <div className="col-start-2 justify-self-end sm:col-start-3">
            <FixButton onClick={() => onFix(fix)}>
                Get the command<span className="sr-only"> for {name}</span>
            </FixButton>
        </div>
    ) : null;
}

function Line({ row, onFix }: { row: Row; onFix?: (kind: FixKind) => void }) {
    return (
        <li className="grid grid-cols-[32px_minmax(0,1fr)] items-center gap-x-3 gap-y-2 py-2.5 sm:grid-cols-[32px_minmax(0,1fr)_auto]">
            <span aria-hidden="true" className={cn(tile.md, 'border border-line bg-raised text-fg-2')}>
                {row.logo ? <PartMark part={row.logo} size={18} /> : <Icon name="package" size={16} />}
            </span>
            <span className="min-w-0 [overflow-wrap:anywhere]">
                <span className="block text-ui text-fg">{row.name}</span>
                <span className="mt-0.5 block text-[12px] leading-4 text-fg-muted">
                    {row.warn && <StatusMark tone="warn" pulse={false} className="mr-1.5 inline-block" />}
                    {row.states.map((state, at) => (
                        <Fragment key={state.text}>
                            {at > 0 && ' · '}
                            {at === 0 ? state.text[0].toUpperCase() + state.text.slice(1) : state.text}
                            {state.command && <code className="mt-1 block select-all">{state.command}</code>}
                            {state.at && (
                                <>
                                    {' '}
                                    <Time at={state.at} mode={state.mode} />
                                </>
                            )}
                        </Fragment>
                    ))}
                </span>
            </span>
            {onFix && <Command row={row} onFix={onFix} />}
        </li>
    );
}

/** The "Updates" row of a server whose agent can say what waits: a summary, and a line for each program. */
export function UpdatesRow({
    updates,
    onFix,
}: {
    updates: ServerUpdates;
    /** Missing when the viewer can't act on the server. */
    onFix?: (kind: FixKind) => void;
}) {
    const rows = rowsOf(updates, Boolean(onFix));
    const said = summary(updates);
    const reason = reasonText(updates, rows.length > 0);
    // Who does not want to wait for the night. A row with the same command has it already.
    const early =
        updates.reason !== 'silent' &&
        updates.waiting.some((update) => update.fix && !onHold(update)) &&
        !rows.some((row) => row.fix === 'updates');
    let action: ReactNode = null;
    if (onFix && early) action = <FixButton onClick={() => onFix('updates')}>Get the install command</FixButton>;
    return (
        <div className="flex min-h-11 flex-col gap-1 px-4 py-2 sm:min-h-12 sm:flex-row sm:gap-4">
            <dt className="w-20 shrink-0 pt-1 text-[12.5px] text-fg-muted sm:w-28 sm:pt-1.5">Updates</dt>
            <dd className="min-w-0 flex-1 text-[13px]">
                <div className="flex min-h-8 flex-wrap items-center gap-x-3 gap-y-1.5">
                    {updates.state === 'unknown' && (
                        <Badge tone="warn">
                            <StatusMark tone="warn" pulse={false} />
                            {said ? 'May be incomplete' : 'Not known'}
                        </Badge>
                    )}
                    {said && <span className="text-fg-muted">{said}</span>}
                    {action && <span className="ml-auto">{action}</span>}
                </div>
                {reason && <p className="pb-1 text-[12px] text-fg-muted [overflow-wrap:anywhere]">{reason}</p>}
                {rows.length > 0 && (
                    <ul className="mt-1.5 flex flex-col divide-y divide-line-muted border-t border-line-muted">
                        {rows.map((row, at) => (
                            <Line key={`${row.name}-${at}`} row={row} onFix={onFix} />
                        ))}
                    </ul>
                )}
            </dd>
        </div>
    );
}
