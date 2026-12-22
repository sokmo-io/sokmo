import { Link } from '@inertiajs/react';
import { memo, useDeferredValue, useMemo, useState } from 'react';

import { PlanDialog, planWords, suggestedWhy } from '@/components/BackupPlan';
import { AgentNotice, backedUpWords } from '@/components/Backups';
import { Banner } from '@/components/Banner';
import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { Checkbox } from '@/components/Checkbox';
import { Cell, columnsFrom, DataTable, Row, type Column } from '@/components/DataTable';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { control } from '@/components/Field';
import { Filter, Search } from '@/components/icons';
import { ChosenBar, SelectButton, stopChoosing } from '@/components/MoveToProject';
import { Time } from '@/components/Time';
import { useRovingFocus } from '@/hooks/useRovingFocus';
import { useSelection } from '@/hooks/useSelection';
import { useTableSort } from '@/hooks/useTableSort';
import { useUrlState } from '@/hooks/useUrlState';
import { cn } from '@/lib/cn';
import { compareText, formatBytes, formatNumber, plural } from '@/lib/format';
import { searchSites } from '@/lib/siteSearch';
import { sortRows, timeValue } from '@/lib/sort';
import { backupCoverage, coverageLabel, type Tone } from '@/lib/status';
import type {
    BackupCoverage,
    BackupSite,
    BackupSummary,
    NewSitesPlan,
    OldServer,
    PublicId,
    StorageOption,
} from '@/types/models';

/** Worst first, which is also the order of the list. */
const states: BackupCoverage[] = ['problem', 'unplanned', 'pending', 'good'];

const filterLabels: Record<BackupCoverage, string> = {
    problem: 'Problem',
    unplanned: 'No schedule',
    pending: 'First one to come',
    good: 'Backed up',
};

/** Past this many sites, the search box and the filters appear. */
const SEARCH_FROM = 6;

const columns: Array<Column<BackupSite>> = [
    { key: 'name', label: 'Site', width: 'minmax(10rem, 1fr)', value: (site) => site.name },
    { key: 'state', label: 'State', width: '9rem' },
    { key: 'good', label: 'Last good backup', width: '9rem', value: (site) => timeValue(site.last_good_at) },
    { key: 'plan', label: 'Schedule', width: '13.5rem' },
    { key: 'server', label: 'Server', width: '9rem', value: (site) => site.server },
    { key: 'actions', label: 'Actions', width: '5.5rem', quiet: true },
];

const dots: Record<Tone, string> = {
    ok: 'bg-success-fg',
    warn: 'bg-attention-fg',
    bad: 'bg-danger-fg',
    info: 'bg-info-fg',
    done: 'bg-done-fg',
    neutral: 'bg-fg-subtle',
};
const inks: Record<Tone, string> = {
    ok: 'text-success-fg',
    warn: 'text-attention-fg',
    bad: 'text-danger-fg',
    info: 'text-info-fg',
    done: 'text-done-fg',
    neutral: 'text-fg-muted',
};

interface SitesViewProps {
    sites: BackupSite[];
    summary: BackupSummary | null;
    newSites: NewSitesPlan | null;
    withoutDatabase: number;
    storage: StorageOption[];
    /** The owner has the key, so backups can start. */
    ready: boolean;
    canPlan: boolean;
    canManage: boolean;
}

/** Every site with a database: which ones have no schedule, and which ones have no recent backup. */
export function SitesView({
    sites,
    summary,
    newSites,
    withoutDatabase,
    storage,
    ready,
    canPlan,
    canManage,
}: SitesViewProps) {
    const [query, setQuery] = useUrlState('q', '');
    const [state, setState] = useUrlState('state', 'all');
    const [project, setProject] = useUrlState('project', '');
    const [server, setServer] = useUrlState('server', '');
    const [sorting, setSorting] = useTableSort('sokmo:backups-sort', columns);
    const [planning, setPlanning] = useState<PublicId[] | null>(null);
    const deferredQuery = useDeferredValue(query);
    const selection = useSelection(useMemo(() => sites.map((site) => site.id), [sites]));

    const servers = useMemo(() => [...new Set(sites.map((site) => site.server))].sort(compareText), [sites]);
    const projects = useMemo(
        () =>
            [...new Map(sites.map((site) => [site.project_id, site.project]))].sort(([, a], [, b]) =>
                compareText(a, b),
            ),
        [sites],
    );
    const inPlace = useMemo(
        () => sites.filter((site) => (!server || site.server === server) && (!project || site.project_id === project)),
        [sites, server, project],
    );
    const counts = useMemo(() => {
        const result: Record<string, number> = { all: inPlace.length };
        inPlace.forEach((site) => (result[site.state] = (result[site.state] ?? 0) + 1));
        return result;
    }, [inPlace]);
    const chosenState = counts[state] || state === 'all' ? state : 'all';
    const stateRow = useRovingFocus(chosenState);
    const shown = useMemo(() => {
        const matching = inPlace
            .filter((site) => chosenState === 'all' || site.state === chosenState)
            .sort(
                (a, b) =>
                    states.indexOf(a.state) - states.indexOf(b.state) ||
                    Number(isFresh(a)) - Number(isFresh(b)) ||
                    compareText(a.name, b.name) ||
                    compareText(a.domain, b.domain),
            );
        return sortRows(searchSites(matching, deferredQuery), columns, sorting);
    }, [inPlace, chosenState, deferredQuery, sorting]);

    const unplanned = useMemo(() => sites.filter((site) => site.state === 'unplanned' && !site.needs_agent), [sites]);
    const waiting = sites.some((site) => site.state === 'unplanned' && site.needs_agent);
    const oldServers = useMemo(() => {
        const found = new Map<PublicId, OldServer>();
        sites.forEach(({ needs_agent: old }) => old && found.set(old.id, old));
        return [...found.values()];
    }, [sites]);
    const canSet = canPlan && ready && storage.length > 0;
    // Everyone at once is the moment to ask about the sites still to come.
    const everyone = useMemo(() => {
        if (!planning?.length) return false;
        const ids = new Set(planning);
        const all = sites.every((site) => ids.has(site.id) || site.needs_agent);
        return all || (!newSites && unplanned.length > 0 && unplanned.every((site) => ids.has(site.id)));
    }, [sites, unplanned, newSites, planning]);
    const planned = useMemo(() => {
        const ids = new Set(planning);
        return sites.filter((site) => ids.has(site.id));
    }, [sites, planning]);

    if (sites.length === 0) {
        return (
            <EmptyState
                art="storage"
                title="No site has a database yet"
                action={<EmptyStateAction href="/sites">Open your sites</EmptyStateAction>}
            >
                Sokmo backs up the databases it made for your sites.
            </EmptyState>
        );
    }

    const many = sites.length >= SEARCH_FROM;
    const toolbar = many || (canSet && sites.length > 1);
    return (
        <>
            {summary && (
                <p className="flex flex-wrap items-baseline gap-x-3 gap-y-0.5 text-[15px] leading-snug font-medium text-fg">
                    {backedUpWords(summary)}
                    <span className="num text-[12.5px] font-normal text-fg-muted">
                        {summary.next_run_at && <Time at={summary.next_run_at} mode="datetime" prefix="Next " />}
                        {summary.next_run_at && Boolean(summary.stored_bytes) && ' · '}
                        {Boolean(summary.stored_bytes) && `${formatBytes(summary.stored_bytes!)} in storage`}
                    </span>
                </p>
            )}
            <AgentNotice servers={oldServers} />
            {storage.length === 0 ? (
                <Banner
                    tone="warn"
                    icon="backup"
                    title="Connect a bucket first."
                    actions={
                        canManage && (
                            <Button size="sm" variant="primary" href="/storage">
                                Open Storage
                            </Button>
                        )
                    }
                >
                    {canManage
                        ? 'Backups go to an S3-compatible bucket of yours.'
                        : 'Backups go there. Ask an owner or admin of this team.'}
                </Banner>
            ) : (
                ready &&
                unplanned.length > 0 &&
                !selection.on && (
                    <Banner
                        tone="warn"
                        icon="backup"
                        title={
                            unplanned.length === 1
                                ? `${unplanned[0].name} has no backup schedule.`
                                : `${plural(unplanned.length, 'site')} ${waiting ? 'are ready for a' : 'have no'} backup schedule.`
                        }
                        actions={
                            canPlan && (
                                <Button
                                    size="sm"
                                    variant="primary"
                                    aria-haspopup="dialog"
                                    onClick={() => setPlanning(unplanned.map((site) => site.id))}
                                >
                                    {unplanned.length === 1
                                        ? 'Turn on backups'
                                        : `Turn on for all ${formatNumber(unplanned.length)}`}
                                </Button>
                            )
                        }
                    >
                        {canPlan
                            ? `We suggest every day, kept for 14 days. ${suggestedWhy}`
                            : 'Ask a deployer or admin of this team to turn it on.'}
                    </Banner>
                )
            )}
            <Card as="section" aria-label="Sites">
                {toolbar && (
                    <div role="search" className="flex flex-wrap items-center gap-2 border-b border-line px-4 py-3">
                        {many && (
                            <>
                                <label className="relative flex min-w-0 flex-[1_1_160px]">
                                    <span className="sr-only">Search sites</span>
                                    <Search
                                        size={14}
                                        aria-hidden="true"
                                        className="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-fg-2"
                                    />
                                    <input
                                        type="search"
                                        value={query}
                                        onChange={(event) => setQuery(event.target.value)}
                                        placeholder="Name or domain"
                                        autoComplete="off"
                                        autoCapitalize="none"
                                        spellCheck={false}
                                        className={cn(control, 'pl-8 text-ellipsis')}
                                    />
                                </label>
                                <div
                                    {...stateRow.row}
                                    role="toolbar"
                                    aria-label="Filter by state"
                                    className="flex max-w-full flex-wrap items-center gap-0.5 rounded-md border border-line bg-sunken p-0.5 max-lg:gap-y-3 max-sm:w-full"
                                >
                                    <Filter
                                        size={14}
                                        aria-hidden="true"
                                        className="mx-1.5 shrink-0 text-fg-2 max-lg:hidden"
                                    />
                                    {['all', ...states]
                                        .filter((value) => value === 'all' || counts[value])
                                        .map((value) => (
                                            <button
                                                key={value}
                                                {...stateRow.item(value)}
                                                type="button"
                                                aria-pressed={chosenState === value}
                                                onClick={() => setState(value)}
                                                className={cn(
                                                    'flex h-[26px] shrink-0 items-center gap-1.5 rounded-[5px] px-2.5 text-[12px] whitespace-nowrap transition-colors duration-100 max-lg:min-w-11! max-lg:grow max-lg:justify-center pointer-coarse:h-8',
                                                    chosenState === value
                                                        ? 'bg-raised font-medium text-fg shadow-[0_0_0_1px_var(--color-line-strong)]'
                                                        : 'text-fg-muted hover:bg-hover hover:text-fg',
                                                )}
                                            >
                                                {value !== 'all' && (
                                                    <i
                                                        aria-hidden="true"
                                                        className={cn(
                                                            'size-1.5 rounded-full',
                                                            dots[backupCoverage[value as BackupCoverage].tone],
                                                        )}
                                                    />
                                                )}
                                                <span className="trim-text">
                                                    {value === 'all' ? 'All' : filterLabels[value as BackupCoverage]}
                                                </span>
                                                <span className="trim-text num text-[11px] text-fg-subtle">
                                                    {formatNumber(counts[value])}
                                                </span>
                                            </button>
                                        ))}
                                </div>
                                {projects.length > 1 && (
                                    <label className="flex shrink-0 items-center max-sm:flex-[1_1_120px]">
                                        <span className="sr-only">Project</span>
                                        <select
                                            value={project}
                                            onChange={(event) => setProject(event.target.value)}
                                            className={cn(
                                                control,
                                                'w-auto max-w-40 pr-8 text-[12px] max-sm:w-full max-sm:max-w-none',
                                            )}
                                        >
                                            <option value="">All projects</option>
                                            {projects.map(([id, name]) => (
                                                <option key={id} value={id}>
                                                    {name}
                                                </option>
                                            ))}
                                        </select>
                                    </label>
                                )}
                                {servers.length > 1 && (
                                    <label className="flex shrink-0 items-center max-sm:flex-[1_1_120px]">
                                        <span className="sr-only">Server</span>
                                        <select
                                            value={server}
                                            onChange={(event) => setServer(event.target.value)}
                                            className={cn(
                                                control,
                                                'w-auto max-w-40 pr-8 text-[12px] max-sm:w-full max-sm:max-w-none',
                                                server && 'font-mono',
                                            )}
                                        >
                                            <option value="">All servers</option>
                                            {servers.map((name) => (
                                                <option key={name} value={name}>
                                                    {name}
                                                </option>
                                            ))}
                                        </select>
                                    </label>
                                )}
                            </>
                        )}
                        {canSet && sites.length > 1 && (
                            <div className="ml-auto">
                                <SelectButton selection={selection} />
                            </div>
                        )}
                    </div>
                )}
                <p role="status" className="sr-only">
                    {`Showing ${formatNumber(shown.length)} of ${plural(sites.length, 'site')}.`}
                </p>
                {shown.length === 0 ? (
                    <EmptyState
                        bare
                        art="search"
                        title="No matching sites"
                        action={
                            <EmptyStateAction
                                onClick={() => {
                                    setQuery('');
                                    setState('all');
                                    setServer('');
                                    setProject('');
                                }}
                            >
                                Clear the filters
                            </EmptyStateAction>
                        }
                    >
                        No site matches the current search and filters.
                    </EmptyState>
                ) : (
                    <DataTable
                        label="Backups by site"
                        columns={columns}
                        stack="50rem"
                        sorting={sorting}
                        onSort={many ? setSorting : undefined}
                        className={cn(!toolbar && '[&_thead]:rounded-t-lg')}
                        order={deferredQuery.trim() ? 'best match first' : 'problems first'}
                    >
                        {shown.map((site) => (
                            <SiteLine
                                key={site.id}
                                site={site}
                                canSet={canSet}
                                picked={selection.on ? selection.chosen.has(site.id) : undefined}
                                onPick={selection.toggle}
                                onPlan={setPlanning}
                            />
                        ))}
                    </DataTable>
                )}
                {(newSites || canSet) && (
                    <p className="flex flex-wrap items-center gap-x-2 border-t border-line px-4 py-2.5 text-[12px] text-fg-muted">
                        {newSites
                            ? `New sites join by themselves: ${planWords(newSites.every, newSites.keep_days).toLowerCase()}.`
                            : 'New sites do not get backups by themselves.'}
                        {canSet && (
                            <button
                                type="button"
                                aria-haspopup="dialog"
                                aria-label="Change the backups of new sites"
                                onClick={() => setPlanning([])}
                                className="tap-compact rounded-sm text-accent-fg hover:underline"
                            >
                                Change
                            </button>
                        )}
                    </p>
                )}
                {withoutDatabase > 0 && (
                    <p className="border-t border-line px-4 py-2.5 text-[12px] text-fg-muted">
                        {plural(withoutDatabase, 'more site')} without a database {withoutDatabase === 1 ? 'is' : 'are'}{' '}
                        not in this list.
                    </p>
                )}
                <ChosenBar selection={selection} shown={shown.map((site) => site.id)}>
                    <Button
                        className="shrink-0"
                        disabled={selection.chosen.size === 0}
                        aria-haspopup="dialog"
                        onClick={() => setPlanning([...selection.chosen])}
                    >
                        Set schedule…
                    </Button>
                </ChosenBar>
            </Card>
            <PlanDialog
                open={planning !== null}
                onClose={() => setPlanning(null)}
                sites={planned}
                storage={storage}
                canShorten={canManage}
                newSites={newSites}
                asksNewSites={planning?.length === 0 || everyone}
                onSaved={() => selection.on && stopChoosing(selection)}
            />
        </>
    );
}

const DAY = 86_400_000;
const isFresh = (site: BackupSite) => site.last_good_at !== null && Date.now() - Date.parse(site.last_good_at) < DAY;

interface SiteLineProps {
    site: BackupSite;
    canSet: boolean;
    /** Whether it is chosen, while the list is choosing. */
    picked?: boolean;
    onPick: (id: PublicId) => void;
    onPlan: (ids: PublicId[]) => void;
}

const nameLine = 'stretch-link text-[13px] font-medium text-fg [overflow-wrap:anywhere] @min-[50rem]:truncate';

const SiteLine = memo(function SiteLine({ site, canSet, picked, onPick, onPlan }: SiteLineProps) {
    const look = site.active === 'running' ? null : backupCoverage[site.state];
    const tone = look?.tone ?? 'info';
    return (
        <Row
            className={cn(
                'min-h-14 items-center py-2.5 transition-colors duration-100 hover:bg-hover',
                '@max-[50rem]:flex @max-[50rem]:flex-wrap @max-[50rem]:gap-x-3 @max-[50rem]:gap-y-1.5 @max-[50rem]:pb-3.5',
                columnsFrom['50rem'],
                picked !== undefined &&
                    'has-checked:bg-accent-muted [&_a]:pointer-events-none [&_button]:pointer-events-none',
            )}
        >
            <Cell head className="flex items-center gap-3 @max-[50rem]:flex-[1_1_calc(100%-6.5rem)]">
                {picked !== undefined && (
                    <span className="grid size-6 shrink-0 place-items-center">
                        <Checkbox id={`pick-${site.id}`} checked={picked} onCheckedChange={() => onPick(site.id)} />
                    </span>
                )}
                <span className="flex min-w-0 flex-col gap-0.5">
                    {picked === undefined ? (
                        <Link href={`/sites/${site.id}?tab=backups`} title={site.name} className={nameLine}>
                            {site.name}
                        </Link>
                    ) : (
                        <label htmlFor={`pick-${site.id}`} className={cn(nameLine, 'cursor-pointer')}>
                            {site.name}
                        </label>
                    )}
                    <span
                        className="text-[12px] text-fg-muted [overflow-wrap:anywhere] @min-[50rem]:truncate"
                        title={site.domain}
                    >
                        {site.domain}
                    </span>
                    {site.needs_agent && (
                        <span className="text-[12px] text-attention-fg">Its server needs the Sokmo agent first.</span>
                    )}
                    {site.reason && (
                        <span className="line-clamp-2 text-[12px] text-danger-fg" title={site.reason}>
                            {site.reason}
                        </span>
                    )}
                </span>
            </Cell>
            <Cell
                className={cn(
                    'flex items-center gap-1.5 text-[12px] font-medium @max-[50rem]:order-3 @max-[50rem]:text-[11.5px]',
                    inks[tone],
                )}
            >
                <i aria-hidden="true" className={cn('size-1.5 shrink-0 rounded-full', dots[tone])} />
                {look ? coverageLabel(site.state, site.reason !== null) : 'Backing up'}
            </Cell>
            <Cell className="text-[12px] text-fg-2 @max-[50rem]:order-3 @max-[50rem]:text-[11.5px]">
                {site.last_good_at ? (
                    <>
                        <span className="text-fg-muted @min-[50rem]:hidden">Last good </span>
                        <Time at={site.last_good_at} />
                    </>
                ) : (
                    <span className="text-fg-subtle">None yet</span>
                )}
            </Cell>
            <Cell className="flex flex-col gap-0.5 text-[12px] @max-[50rem]:order-3 @max-[50rem]:text-[11.5px]">
                {site.every === 'off' ? (
                    <span className="text-fg-subtle @max-[50rem]:hidden">Off</span>
                ) : (
                    <>
                        <span className="text-fg-2">{planWords(site.every, site.keep_days)}</span>
                        <span className="text-[11.5px] text-fg-muted @max-[50rem]:hidden">
                            {site.active === 'queued' ? (
                                'Waiting to start'
                            ) : (
                                <Time at={site.next_run_at} mode="datetime" prefix="Next " />
                            )}
                        </span>
                    </>
                )}
            </Cell>
            <Cell className="font-mono text-[11.5px] text-fg-muted @max-[50rem]:order-3">
                <Link
                    href={`/servers/${site.server_id}`}
                    title={site.server}
                    className="tap-compact relative z-[1] block rounded-sm [overflow-wrap:anywhere] hover:text-fg hover:underline @min-[50rem]:truncate"
                >
                    {site.server}
                </Link>
            </Cell>
            <Cell className="flex justify-end @max-[50rem]:order-1">
                {canSet && !site.needs_agent && (
                    <Button
                        size="sm"
                        variant="default"
                        aria-haspopup="dialog"
                        aria-label={`${site.every === 'off' ? 'Turn on' : 'Change'} the backups of ${site.name}`}
                        className="relative z-[1]"
                        onClick={() => onPlan([site.id])}
                    >
                        {site.every === 'off' ? 'Turn on' : 'Change'}
                    </Button>
                )}
            </Cell>
        </Row>
    );
});
