import { StateMark } from '@/components/backups/StateMark';
import { Link } from '@inertiajs/react';
import { useMemo, useState, type KeyboardEvent, type PointerEvent, type ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { scrubIndex } from '@/components/charts/Scrub';
import { Dialog } from '@/components/Dialog';
import { Time } from '@/components/Time';
import {
    causesOf,
    countGroups,
    covered,
    groupMark,
    lastNight,
    nightsOf,
    nightStates,
    nightWords,
    reasonOf,
    siteGroups,
    troubled,
    worst,
    type Cause,
    type SiteGroup,
} from '@/lib/backups';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { calendarDay, calendarNight, compareText, formatBytes, formatNumber, plural } from '@/lib/format';
import { toneText } from '@/lib/status';
import type { BackupSite, BackupSummary, NightState, TeamNights } from '@/types/models';

import { NightLegend, NightMark } from './NightMark';

/** From this many sites on, a bar shows how they are spread. */
const BAR_FROM = 8;
/** A part of the bar is at least this wide, in percent: one site of 400 is still there to see. */
const LEAST_SHARE = 1.5;

const fills: Record<SiteGroup, string> = {
    covered: 'bg-cell-quiet',
    other: 'bg-cell-bad',
    failed: 'bg-cell-bad',
    missed: 'bg-cell-warn',
    agent: 'cell-hollow',
    unplanned: 'cell-hollow',
    first: 'bg-cell-neutral',
};

/** On the first day there was no night yet: then it only says what there is. */
function sentence(sites: number, safe: number, other: number, today: boolean): string {
    const copy = today ? 'copy' : 'copy from last night';
    if (sites === 1 && other === 1) return 'Your site uses a database that has no backup.';
    if (sites === 1) return safe ? `Your site has a ${copy}.` : `Your site has no ${copy}${today ? ' yet' : ''}.`;
    if (safe === sites) return `All ${formatNumber(sites)} sites have a ${copy}.`;
    if (safe === 0) return `None of ${formatNumber(sites)} sites has a ${copy}${today ? ' yet' : ''}.`;
    return `${formatNumber(safe)} of ${formatNumber(sites)} sites have a ${copy}.`;
}

const nameOf = (sites: BackupSite[]) => (sites.length === 1 ? sites[0].name : plural(sites.length, 'site'));

function causeWords({ kind, sites }: Cause, today: boolean): string {
    const one = sites.length === 1;
    switch (kind) {
        case 'other':
            return one ? 'uses a database that Sokmo does not back up' : 'use a database that Sokmo does not back up';
        case 'failed':
            return today ? 'failed' : 'failed last night';
        case 'missed':
            return today ? 'missed' : 'missed last night';
        case 'test':
            return one ? 'has a copy that does not restore' : 'have a copy that does not restore';
        case 'unplanned':
            return one ? 'has no schedule' : 'have no schedule';
        default: {
            const which = sites.every((site) => site.last_good_at === null) ? 'first' : 'next';
            return one ? `waits for its ${which} copy` : `wait for their ${which} copy`;
        }
    }
}

/** Is every site safe? The answer, how the rest is spread, and what to do about each cause. */
export function TeamSafety({
    sites,
    nights,
    summary,
    today = false,
    planAction,
    planWhy,
}: {
    sites: BackupSite[];
    nights: TeamNights;
    summary: BackupSummary | null;
    /** Every copy is from today. */
    today?: boolean;
    /** Turns on the schedule of the sites without one. */
    planAction: ReactNode;
    planWhy: ReactNode;
}) {
    const [cause, setCause] = useState<Cause | null>(null);
    const [shown, setShown] = useState<Cause | null>(null);
    if (cause && cause !== shown) setShown(cause);
    const counts = useMemo(() => countGroups(sites), [sites]);
    // A server without the agent has its own notice, with the button that helps.
    const causes = useMemo(() => causesOf(sites, nights).filter(({ kind }) => kind !== 'agent'), [sites, nights]);
    const present = (['covered', ...siteGroups.slice(0, -1)] as SiteGroup[]).filter((group) => counts[group] > 0);

    return (
        <Card as="section" aria-labelledby="safe-title" className="flex flex-col gap-3 pt-3">
            <div className="flex flex-wrap items-baseline justify-between gap-x-6 gap-y-1 px-4">
                <h2 id="safe-title" role="status" className="text-answer text-pretty text-fg">
                    {sentence(sites.length, counts.covered, counts.other, today)}
                </h2>
                {summary && (
                    <p className="nums text-[12.5px] text-fg-muted">
                        {summary.next_run_at && <Time at={summary.next_run_at} mode="near" prefix="Next copy " />}
                        {summary.next_run_at && Boolean(summary.stored_bytes) && ' · '}
                        {Boolean(summary.stored_bytes) && `${formatBytes(summary.stored_bytes)} in storage`}
                    </p>
                )}
            </div>
            {sites.length >= BAR_FROM && present.length > 1 && (
                // The list below says each number, with the shape of the same colour.
                <div aria-hidden="true" className="ui-reveal-x mx-4 flex h-2 gap-0.5 overflow-hidden rounded-[3px]">
                    {present.map((group) => (
                        <i
                            key={group}
                            className={cn('block rounded-[1px]', fills[group])}
                            style={{ flex: `${counts[group]} 1 ${LEAST_SHARE}%` }}
                        />
                    ))}
                </div>
            )}
            {causes.length > 0 ? (
                <ul className="divide-y divide-line-muted border-t border-line" aria-label="What needs a look">
                    {causes.map((cause) => (
                        <li
                            key={cause.key}
                            className="flex flex-wrap items-center gap-x-3 gap-y-2 px-4 py-2.5 max-sm:flex-nowrap"
                        >
                            <StateMark
                                state={cause.kind === 'test' ? 'failed' : groupMark[cause.kind]}
                                size={14}
                                className="self-start max-sm:mt-0.5 sm:mt-1"
                            />
                            <div className="flex min-w-0 flex-[1_1_220px] flex-col gap-0.5 text-[12.5px] leading-relaxed">
                                <p className="[overflow-wrap:anywhere] text-fg-2">
                                    <span className="font-medium text-fg">{nameOf(cause.sites)}</span>{' '}
                                    {causeWords(cause, today)}
                                </p>
                                {cause.kind === 'unplanned'
                                    ? planWhy && <p className="text-[12px] text-fg-muted">{planWhy}</p>
                                    : cause.reason && (
                                          // The sheet of the sites, or the site itself, has the whole.
                                          <p className="text-[12px] [overflow-wrap:anywhere] text-fg-muted max-sm:truncate">
                                              {cause.reason}
                                          </p>
                                      )}
                            </div>
                            <div className="ml-auto flex shrink-0">
                                {cause.kind === 'unplanned' && planAction ? (
                                    planAction
                                ) : cause.sites.length === 1 ? (
                                    <Button size="sm" variant="default" href={`/sites/${cause.sites[0].id}/backups`}>
                                        Open the site
                                    </Button>
                                ) : (
                                    <Button
                                        size="sm"
                                        variant="default"
                                        aria-haspopup="dialog"
                                        onClick={() => setCause(cause)}
                                    >
                                        Show the sites
                                    </Button>
                                )}
                            </div>
                        </li>
                    ))}
                </ul>
            ) : (
                <span className="h-0.5" />
            )}
            <Dialog
                open={cause !== null}
                onClose={() => setCause(null)}
                closeButton
                size="lg"
                title={shown && `${nameOf(shown.sites)} ${causeWords(shown, today)}`}
                description={shown?.reason}
            >
                {shown && (
                    <SitesOfNight sites={shown.sites} nights={nights} reasons={false} test={shown.kind === 'test'} />
                )}
            </Dialog>
        </Card>
    );
}

/** So many sites are in a dialog at once. */
const MOST = 60;

function SitesOfNight({
    sites,
    night,
    nights,
    reasons,
    test = false,
}: {
    sites: BackupSite[];
    /** Without one, the last night of each site: their schedules do not all run at the same time. */
    night?: number;
    nights: TeamNights;
    reasons: boolean;
    /** They are here for their restore test, not for a night. */
    test?: boolean;
}) {
    const sorted = sites
        .map((site) => {
            const states = nightsOf(site);
            const at = night ?? lastNight(states);
            return { site, at, state: states[at] ?? ('unknown' as const) };
        })
        .sort(
            (a, b) =>
                nightStates.indexOf(a.state) - nightStates.indexOf(b.state) || compareText(a.site.name, b.site.name),
        );
    return (
        <>
            <ul className="max-h-[min(26rem,55vh)] divide-y divide-line-muted overflow-y-auto overscroll-contain rounded-md border border-line">
                {sorted.slice(0, MOST).map(({ site, at, state }) => {
                    const why = reasons ? reasonOf(site, at, nights) : null;
                    return (
                        <li
                            key={site.id}
                            className="relative flex items-start gap-3 px-3 py-2 hover:bg-hover pointer-coarse:py-3"
                        >
                            <StateMark state={test ? 'failed' : state} size={14} className="mt-[3px]" />
                            <span className="flex min-w-0 flex-1 flex-col">
                                <Link
                                    href={`/sites/${site.id}/backups`}
                                    className="stretch-link text-[12.5px] leading-5 font-medium [overflow-wrap:anywhere] text-fg"
                                >
                                    {site.name}
                                </Link>
                                {why && (
                                    <span className="text-[11.5px] leading-4 [overflow-wrap:anywhere] text-fg-muted">
                                        {why}
                                    </span>
                                )}
                            </span>
                            {!test && (
                                <span
                                    className={cn(
                                        'shrink-0 text-[12px] leading-5',
                                        covered(state) ? 'text-fg-muted' : toneText[nightWords[state].tone],
                                    )}
                                >
                                    {nightWords[state].label}
                                </span>
                            )}
                        </li>
                    );
                })}
            </ul>
            {sorted.length > MOST && (
                <p className="text-[12px] text-fg-muted">
                    And {plural(sorted.length - MOST, 'more site')}. The list of sites on this page has them all.
                </p>
            )}
        </>
    );
}

interface ServerLine {
    id: string;
    name: string;
    sites: BackupSite[];
    /** The states of its sites, night by night. */
    nights: NightState[][];
}

/** "3 of 20 failed", "all 20 saved". */
function countWords(states: NightState[]): string {
    const bad = states.filter((state) => state === 'failed').length;
    const missed = states.filter((state) => state === 'missed').length;
    const good = states.filter(covered).length;
    const parts = [bad > 0 && `${formatNumber(bad)} failed`, missed > 0 && `${formatNumber(missed)} missed`].filter(
        Boolean,
    );
    if (parts.length > 0) return `${parts.join(', ')} of ${plural(states.length, 'site')}`;
    if (good > 0) {
        return good === states.length
            ? `${states.length === 1 ? 'its site' : `all ${plural(good, 'site')}`} saved`
            : `${formatNumber(good)} saved, ${formatNumber(states.length - good)} not known`;
    }
    return nightWords[worst(states)].label;
}

/** One bad site of thirty is not a bad server, so the mark says how many have no copy, failed or missed. */
function Trouble({ states }: { states: NightState[] }) {
    const count = troubled(states);
    if (states.length < 2 || count === 0) return null;
    return (
        <span
            className={cn(
                'nums absolute text-[10.5px] leading-3 whitespace-nowrap max-sm:top-full max-sm:left-1/2 max-sm:-translate-x-1/2 sm:top-1/2 sm:left-full sm:-translate-y-1/2 sm:pl-0.5',
                toneText[nightWords[worst(states)].tone],
            )}
        >
            {formatNumber(count)}
        </span>
    );
}

/** So many servers are there at first, those with trouble before the others. */
const FEW_SERVERS = 8;
/** On a phone each takes two lines. */
const FEW_ON_PHONE = 3;

/** Every server by the last nights. One mark is the worst of its sites that night, and leads to them. */
export function ServerNights({ sites, nights }: { sites: BackupSite[]; nights: TeamNights }) {
    const [whole, setWhole] = useState(false);
    const roomy = useRoomy();
    const few = roomy ? FEW_SERVERS : FEW_ON_PHONE;
    const [read, setRead] = useState<{ server: ServerLine; night: number } | null>(null);
    const [opened, setOpened] = useState<{ server: ServerLine; night: number } | null>(null);
    const [shown, setShown] = useState(opened);
    if (opened && opened !== shown) setShown(opened);
    const servers = useMemo(() => {
        const lines = new Map<string, ServerLine>();
        for (const site of sites) {
            const line = lines.get(site.server_id) ?? {
                id: site.server_id,
                name: site.server,
                sites: [],
                nights: nights.dates.map(() => []),
            };
            line.sites.push(site);
            nightsOf(site).forEach((state, night) => line.nights[night]?.push(state));
            lines.set(site.server_id, line);
        }
        const trouble = ({ nights }: ServerLine) =>
            nights.reduce(
                (sum, states, night) =>
                    // The newest night counts more than all before it.
                    sum + troubled(states) * 2 ** night,
                0,
            );
        return [...lines.values()]
            .map((line) => ({ line, trouble: trouble(line) }))
            .sort((a, b) => b.trouble - a.trouble || compareText(a.line.name, b.line.name))
            .map(({ line }) => line);
    }, [sites, nights]);
    if (servers.length < 2) return null;
    const last = nights.dates.length - 1;
    const list = whole ? servers : servers.slice(0, few);
    const states = shown?.server.nights[shown.night] ?? [];
    if (!roomy && servers.every((server) => server.nights.flat().every((state) => state === 'unknown'))) {
        return (
            <Card as="section" aria-labelledby="server-nights-title">
                <CardHeader
                    id="server-nights-title"
                    icon="server"
                    title={`Servers, last ${nights.dates.length} nights`}
                    description="Nothing is known yet. The nights show here after the first copy."
                />
            </Card>
        );
    }

    return (
        <Card as="section" aria-labelledby="server-nights-title">
            <CardHeader id="server-nights-title" icon="server" title={`Servers, last ${nights.dates.length} nights`} />
            <div className="px-4 pb-3">
                <div className="mb-1.5 min-h-5 text-[12px] leading-5 text-fg-muted max-sm:min-h-10" aria-hidden="true">
                    {read ? (
                        <p className="line-clamp-2">
                            <span className="font-mono font-medium [overflow-wrap:anywhere] text-fg">
                                {read.server.name}
                            </span>
                            , {calendarNight(nights.dates[read.night])}: {countWords(read.server.nights[read.night])}
                        </p>
                    ) : (
                        <NightLegend states={list.flatMap(({ nights }) => nights.map(worst))} className="leading-5" />
                    )}
                </div>
                <ul className="flex flex-col">
                    {list.map((server) => (
                        <ServerRow
                            key={server.id}
                            server={server}
                            dates={nights.dates}
                            at={read?.server.id === server.id ? read.night : null}
                            onRead={(night) => setRead(night === null ? null : { server, night })}
                            onOpen={(night) => setOpened({ server, night })}
                        />
                    ))}
                </ul>
                <div aria-hidden="true" className={cn(rowGrid, 'nums pt-1 text-[10.5px] text-fg-subtle')}>
                    <span className="max-sm:hidden" />
                    <span className="flex justify-between px-1">
                        <span>{calendarDay(nights.dates[0])}</span>
                        <span>{calendarDay(nights.dates[last])}</span>
                    </span>
                </div>
            </div>
            {servers.length > few && (
                <div className="border-t border-line px-4 py-2">
                    <Button size="sm" variant="invisible" onClick={() => setWhole(!whole)}>
                        {whole ? 'Show fewer servers' : `Show ${plural(servers.length - few, 'more server')}`}
                    </Button>
                </div>
            )}
            <Dialog
                open={opened !== null}
                onClose={() => setOpened(null)}
                closeButton
                size="lg"
                title={shown && `${shown.server.name}, ${calendarNight(nights.dates[shown.night])}`}
                description={shown && <span className="inline-block first-letter:uppercase">{countWords(states)}</span>}
            >
                {shown && (
                    <>
                        <SitesOfNight sites={shown.server.sites} night={shown.night} nights={nights} reasons />
                        <div className="flex justify-between gap-2">
                            <Button
                                variant="default"
                                disabled={shown.night === 0}
                                onClick={() => setOpened({ ...shown, night: shown.night - 1 })}
                            >
                                Night before
                            </Button>
                            <Button
                                variant="default"
                                disabled={shown.night === last}
                                onClick={() => setOpened({ ...shown, night: shown.night + 1 })}
                            >
                                Night after
                            </Button>
                        </div>
                    </>
                )}
            </Dialog>
        </Card>
    );
}

const rowGrid = 'grid gap-x-4 sm:grid-cols-[minmax(6rem,13rem)_minmax(0,1fr)]';

/** One server is one control, also for a finger: the place of the press is the night. */
function ServerRow({
    server,
    dates,
    at,
    onRead,
    onOpen,
}: {
    server: ServerLine;
    dates: string[];
    at: number | null;
    onRead: (night: number | null) => void;
    onOpen: (night: number) => void;
}) {
    const last = dates.length - 1;
    const place = (event: { currentTarget: HTMLElement; clientX: number }) => {
        const { left, width } = event.currentTarget.getBoundingClientRect();
        return Math.max(0, Math.min(last, Math.floor(((event.clientX - left) / width) * dates.length)));
    };
    const spoken = at ?? last;

    function onKeyDown(event: KeyboardEvent) {
        if (event.key === 'Enter' || event.key === ' ') {
            event.preventDefault();
            onOpen(spoken);
            return;
        }
        const next = scrubIndex(event.key, spoken, dates.length);
        if (next !== undefined) {
            event.preventDefault();
            onRead(next);
        }
    }

    return (
        <li className={cn(rowGrid, 'items-center border-t border-line-muted py-1 first:border-t-0')}>
            <span
                title={server.name}
                className="-my-1 min-w-0 truncate py-1 font-mono text-[11.5px] text-fg-2 max-sm:pt-1.5"
            >
                {server.name}
            </span>
            <div
                role="slider"
                tabIndex={0}
                aria-label={`Backups of ${server.name}`}
                aria-valuemin={1}
                aria-valuemax={dates.length}
                aria-valuenow={spoken + 1}
                aria-valuetext={`${calendarNight(dates[spoken])}, ${countWords(server.nights[spoken])}`}
                onKeyDown={onKeyDown}
                onFocus={() => onRead(at ?? last)}
                onBlur={() => onRead(null)}
                onPointerMove={(event: PointerEvent<HTMLElement>) =>
                    event.pointerType === 'mouse' && onRead(place(event))
                }
                onPointerLeave={() => onRead(null)}
                onClick={(event) => onOpen(place(event))}
                className="grid h-7 cursor-pointer touch-pan-y auto-cols-fr grid-flow-col items-stretch rounded-md select-none max-sm:h-11 pointer-coarse:h-11"
            >
                {server.nights.map((states, night) => (
                    <span
                        key={dates[night]}
                        className={cn(
                            'grid place-items-center rounded-knob transition-colors duration-[120ms]',
                            night === at && 'bg-hover',
                        )}
                    >
                        <span className="relative">
                            <NightMark state={worst(states)} size={11} />
                            <Trouble states={states} />
                        </span>
                    </span>
                ))}
            </div>
        </li>
    );
}
