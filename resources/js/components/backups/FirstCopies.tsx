import { useMemo, useState } from 'react';

import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { ProviderMark } from '@/components/icons/Chips';
import { useNow } from '@/hooks/useNow';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { formatNumber, plural } from '@/lib/format';
import { firstRuns, firstUnfinished, minutesLeft, type ServerRun } from '@/lib/safety';
import type { BackupSite, FirstCopy } from '@/types/models';

import { NightMark, type MarkState } from './NightMark';
import { Tile } from './Tile';

/** More sites than this on one server are a bar: so many marks say no more, and take too much room. */
const MOST_MARKS = 24;
const FEW_SERVERS = 5;
const FEW_ON_PHONE = 3;

const marks: Record<FirstCopy, { mark: MarkState; words: string; fill: string }> = {
    opened: { mark: 'tested', words: 'opened and counted', fill: 'bg-cell-ok' },
    sent: { mark: 'saved', words: 'sent, not opened yet', fill: 'bg-cell-quiet' },
    copying: { mark: 'running', words: 'working on it', fill: 'bg-cell-info' },
    opening: { mark: 'running', words: 'working on it', fill: 'bg-cell-info' },
    waiting: { mark: 'due', words: 'waits', fill: 'bg-cell-neutral' },
    unopened: { mark: 'missed', words: 'sent, not opened', fill: 'bg-cell-warn' },
    failed: { mark: 'failed', words: 'failed', fill: 'bg-cell-bad' },
};
const legend: FirstCopy[] = ['opened', 'sent', 'copying', 'waiting', 'unopened', 'failed'];

function count(sites: BackupSite[]) {
    const counts = new Map<string, { first: FirstCopy; count: number }>();
    for (const { first } of sites) {
        const { mark } = marks[first!];
        counts.set(mark, { first: first!, count: (counts.get(mark)?.count ?? 0) + 1 });
    }
    return [...counts.values()];
}

const spoken = (sites: BackupSite[]) =>
    count(sites)
        .map(({ first, count }) => `${formatNumber(count)} ${marks[first].words}`)
        .join(', ');

function Marks({ sites }: { sites: BackupSite[] }) {
    if (sites.length > MOST_MARKS) {
        return (
            <div
                role="img"
                aria-label={spoken(sites)}
                className="flex h-2.5 gap-0.5 overflow-hidden rounded-[3px] sm:max-w-[27rem]"
            >
                {count(sites).map(({ first, count }) => (
                    <i
                        key={first}
                        className={cn('block rounded-[1px]', marks[first].fill)}
                        style={{ flex: `${count} 1 1.5%` }}
                    />
                ))}
            </div>
        );
    }
    return (
        <div role="img" aria-label={spoken(sites)} className="flex flex-wrap gap-[5px]">
            {sites.map((site) => (
                <NightMark key={site.id} state={marks[site.first!].mark} size={16} />
            ))}
        </div>
    );
}

/** "sending, 9 wait" */
function nowWords({ now, waiting, sites }: ServerRun): string {
    const wait = waiting > 0 && `${formatNumber(waiting)} ${waiting === 1 ? 'waits' : 'wait'}`;
    const work = now ? (now.first === 'copying' ? 'copying' : 'opening the copy') : null;
    if (work) return wait ? `${work}, ${wait}` : work;
    return sites.some(firstUnfinished) ? wait || 'opens the last copy next' : 'done';
}

function ServerLine({ run }: { run: ServerRun }) {
    const { name, provider, sites, opened, now } = run;
    return (
        <li className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-4 gap-y-3 px-4 py-3.5 sm:grid-cols-[minmax(9rem,13rem)_minmax(0,1fr)_minmax(8rem,14rem)] sm:px-5 lg:grid-cols-[14rem_minmax(0,1fr)_13rem] xl:grid-cols-[17rem_minmax(0,1fr)_15rem]">
            <div className="flex min-w-0 items-center gap-3 max-[359px]:col-span-2">
                <Tile state="plain">
                    <ProviderMark provider={provider} size={22} />
                </Tile>
                <div className="min-w-0">
                    <p className="-my-1 truncate py-1 text-[13px] leading-5 font-medium text-fg" title={name}>
                        {name}
                    </p>
                    <p className="num font-mono text-[11.5px] leading-4 text-fg-muted">
                        {formatNumber(opened)} of {formatNumber(sites.length)} done
                    </p>
                </div>
            </div>
            <div className="min-w-0 max-sm:order-last max-sm:col-span-2">
                <Marks sites={sites} />
            </div>
            <div className="min-w-0 text-right max-[359px]:col-span-2 max-[359px]:text-left">
                {now && (
                    <p
                        className="-my-1 truncate py-1 text-[13px] leading-5 font-medium text-fg max-sm:hidden"
                        title={now.domain}
                    >
                        {now.domain}
                    </p>
                )}
                <p className="nums text-[12px] leading-4 text-fg-muted">{nowWords(run)}</p>
            </div>
        </li>
    );
}

/** The first copies of many sites while they are made, by the server that makes them. */
export function FirstCopies({ sites }: { sites: BackupSite[] }) {
    const [whole, setWhole] = useState(false);
    const roomy = useRoomy();
    const now = useNow(30_000);
    const runs = useMemo(() => firstRuns(sites), [sites]);
    if (runs.length === 0) return null;
    const all = runs.flatMap((run) => run.sites);
    const opened = runs.reduce((sum, run) => sum + run.opened, 0);
    const left = minutesLeft(runs, now);
    const few = roomy ? FEW_SERVERS : FEW_ON_PHONE;
    const present = new Set(all.map(({ first }) => marks[first!].mark));
    return (
        <Card as="section" aria-labelledby="first-copies-title">
            <div className="flex flex-wrap items-baseline justify-between gap-x-6 gap-y-1 px-4 pt-4 pb-3.5 sm:px-5">
                <div className="flex min-w-0 flex-col gap-0.5">
                    <h2
                        id="first-copies-title"
                        role="status"
                        className="nums text-[14px] leading-5 font-medium text-fg"
                    >
                        {all.length === 1
                            ? 'Making the first copy'
                            : `${formatNumber(opened)} of ${formatNumber(all.length)} copies made and opened`}
                    </h2>
                    <p className="text-[12.5px] leading-relaxed text-pretty text-fg-muted">
                        {all.length === 1 ? 'The first copy is' : 'The first copies are'} on the way. You can close this
                        page, Sokmo goes on.
                    </p>
                </div>
                {left !== null && (
                    <p className="nums text-[12.5px] leading-relaxed text-fg-muted">
                        about {plural(left, 'minute')} left
                    </p>
                )}
            </div>
            <ul aria-label="First copies by server" className="divide-y divide-line border-y border-line">
                {(whole ? runs : runs.slice(0, few)).map((run) => (
                    <ServerLine key={run.id} run={run} />
                ))}
            </ul>
            {runs.length > few && (
                <div className="border-b border-line px-4 py-2 sm:px-5">
                    <Button size="sm" variant="invisible" onClick={() => setWhole(!whole)}>
                        {whole ? 'Show fewer servers' : `Show ${plural(runs.length - few, 'more server')}`}
                    </Button>
                </div>
            )}
            <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-2 px-4 py-3 text-[12px] leading-4 text-fg-muted sm:px-5">
                <ul className="flex flex-wrap gap-x-4 gap-y-1.5">
                    {legend
                        .filter((first) => present.has(marks[first].mark))
                        .map((first) => (
                            <li key={first} className="flex items-center gap-2 whitespace-nowrap">
                                <NightMark state={marks[first].mark} size={11} />
                                {marks[first].words}
                            </li>
                        ))}
                </ul>
                {all.length > 1 && <p>One site at a time on each server, so your sites stay fast.</p>}
            </div>
        </Card>
    );
}
