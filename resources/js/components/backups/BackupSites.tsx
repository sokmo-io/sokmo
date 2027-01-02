import { Link } from '@inertiajs/react';
import { memo, useDeferredValue, useMemo, useState, type ReactNode } from 'react';

import { PlanDialog, planWords, suggestedWhy } from '@/components/BackupPlan';
import {
    AgentButton,
    AgentNotice,
    agentWhy,
    KeyButton,
    KeyNotice,
    ServerLinks,
    type KeyProps,
} from '@/components/Backups';
import { FirstCopies } from '@/components/backups/FirstCopies';
import { NoCopies, type NextStep } from '@/components/backups/NoCopies';
import { NightLegend, NightMark, NightRow } from '@/components/backups/NightMark';
import { ServerNights, TeamSafety } from '@/components/backups/TeamNights';
import { Banner } from '@/components/Banner';
import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { Checkbox } from '@/components/Checkbox';
import { Cell, columnsFrom, DataTable, Row, type Column } from '@/components/DataTable';
import { Dialog } from '@/components/Dialog';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { control } from '@/components/Field';
import { Filter, Search } from '@/components/icons';
import { ChosenBar, SelectButton, stopChoosing } from '@/components/MoveToProject';
import { FilterTiles } from '@/components/FilterTiles';
import { Fact, Facts, FilterSheet, PhoneRow } from '@/components/Phone';
import { Time } from '@/components/Time';
import { useRovingFocus } from '@/hooks/useRovingFocus';
import { useSelection } from '@/hooks/useSelection';
import { useTableSort } from '@/hooks/useTableSort';
import { useUrlState } from '@/hooks/useUrlState';
import { useRoomy } from '@/hooks/useWide';
import { countGroups, covered, groupMark, groupOf, nightsOf, siteGroups, type SiteGroup } from '@/lib/backups';
import { cn } from '@/lib/cn';
import { compareText, formatBytes, formatNumber, plural } from '@/lib/format';
import { firstDay, firstUnfinished } from '@/lib/safety';
import { searchSites } from '@/lib/siteSearch';
import { sortRows, timeValue, UNSORTED } from '@/lib/sort';
import type {
    BackupSite,
    BackupSummary,
    NewSitesPlan,
    NightState,
    OldServer,
    PublicId,
    StorageOption,
    TeamNights,
} from '@/types/models';
import { Picker } from '@/components/Picker';

const filterLabels: Record<SiteGroup, string> = {
    other: 'Another database',
    failed: 'Failed',
    missed: 'Missed',
    agent: 'Needs the agent',
    unplanned: 'No schedule',
    first: 'Waiting',
    covered: 'Saved',
};

/** From this many sites on there are a search box, filters, and a way to choose several. */
const SEARCH_FROM = 6;

const columns: Array<Column<BackupSite>> = [
    { key: 'name', label: 'Site', width: 'minmax(8.5rem, 1fr)', value: (site) => site.name },
    { key: 'nights', label: 'Last 14 nights', width: '11.25rem' },
    { key: 'good', label: 'Last copy', width: '8.5rem', value: (site) => timeValue(site.last_good_at) },
    { key: 'server', label: 'Server', width: 'minmax(6.5rem, 0.6fr)', value: (site) => site.server },
    { key: 'plan', label: 'Schedule', width: '8.5rem' },
];

/** On a phone there are no column names to press. */
const sortings = [
    { value: UNSORTED, label: 'Problems first' },
    { value: 'name', label: 'Site, A to Z' },
    { value: '-name', label: 'Site, Z to A' },
    { value: 'good', label: 'Oldest copy first' },
    { value: '-good', label: 'Newest copy first' },
    { value: 'server', label: 'Server, A to Z' },
    { value: '-server', label: 'Server, Z to A' },
];

interface SitesViewProps {
    sites: BackupSite[];
    nights: TeamNights;
    summary: BackupSummary | null;
    /** The sites of one server. What the whole team shares, such as the plan of new sites, is not for this page. */
    ofServer?: boolean;
    newSites?: NewSitesPlan | null;
    withoutDatabase: number;
    storage: StorageOption[];
    /** The team's key. Backups can start once the owner has it. */
    keyProps: KeyProps;
    canPlan: boolean;
    canManage: boolean;
}

const canSchedule = (site: BackupSite) => site.runtime !== 'unknown';
const selectable = (sites: BackupSite[]) => sites.filter(canSchedule).map((site) => site.id);

/** Every site with a database: which ones have no schedule, and which ones have no recent backup. */
export function SitesView({
    sites,
    nights,
    summary,
    ofServer = false,
    newSites = null,
    withoutDatabase,
    storage,
    keyProps,
    canPlan,
    canManage,
}: SitesViewProps) {
    const ready = Boolean(keyProps.backupKey?.downloaded_at);
    const [query, setQuery] = useUrlState('q', '');
    const [state, setState] = useUrlState('state', 'all');
    const [project, setProject] = useUrlState('project', '');
    const [server, setServer] = useUrlState('server', '');
    const [sorting, setSorting] = useTableSort('sokmo:backups-sort', columns);
    const [planning, setPlanning] = useState<PublicId[] | null>(null);
    const roomy = useRoomy();
    // One sheet for every row of a phone.
    const [sheet, setSheet] = useState<BackupSite | null>(null);
    const deferredQuery = useDeferredValue(query);
    const selection = useSelection(useMemo(() => selectable(sites), [sites]));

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
    const counts = useMemo(() => countGroups(inPlace), [inPlace]);
    const chosenState = siteGroups.find((group) => group === state && counts[group] > 0) ?? 'all';
    const clear = () => {
        setState('all');
        setServer('');
        setProject('');
    };
    const states = (['all', ...siteGroups] as const).filter((value) => value === 'all' || counts[value] > 0);
    const stateRow = useRovingFocus(chosenState);
    const shown = useMemo(() => {
        const matching = inPlace
            .filter((site) => chosenState === 'all' || groupOf(site) === chosenState)
            .sort(
                (a, b) =>
                    siteGroups.indexOf(groupOf(a)) - siteGroups.indexOf(groupOf(b)) ||
                    Number(b.reason !== null) - Number(a.reason !== null) ||
                    Number(isFresh(a)) - Number(isFresh(b)) ||
                    compareText(a.name, b.name) ||
                    compareText(a.domain, b.domain),
            );
        return sortRows(searchSites(matching, deferredQuery), columns, sorting);
    }, [inPlace, chosenState, deferredQuery, sorting]);

    const unplanned = useMemo(() => sites.filter(canSchedule).filter((site) => groupOf(site) === 'unplanned'), [sites]);
    const oldServers = useMemo(() => {
        const found = new Map<PublicId, OldServer>();
        sites.forEach(({ needs_agent: old }) => old && found.set(old.id, old));
        return [...found.values()];
    }, [sites]);
    const canSet = canPlan && ready && storage.length > 0;
    const nothing = useMemo(
        () => sites.every((site) => site.last_good_at === null && site.every === 'off' && !site.active && !site.first),
        [sites],
    );
    const making = useMemo(() => sites.some(firstUnfinished), [sites]);
    const today = useMemo(() => firstDay(sites.map(nightsOf)), [sites]);
    // Everyone at once is the moment to ask about the sites still to come.
    const everyone = useMemo(() => {
        if (!planning?.length || ofServer) return false;
        const ids = new Set(planning);
        const all = sites.every((site) => ids.has(site.id) || site.needs_agent);
        return all || (!newSites && unplanned.length > 0 && unplanned.every((site) => ids.has(site.id)));
    }, [sites, unplanned, newSites, planning, ofServer]);
    const planned = useMemo(() => {
        const ids = new Set(planning);
        return sites.filter(canSchedule).filter((site) => ids.has(site.id));
    }, [sites, planning]);

    if (sites.length === 0) {
        return (
            <EmptyState
                art="storage"
                title="No site has a database yet"
                guide={canPlan && 'backups'}
                action={<EmptyStateAction href="/sites">Open your sites</EmptyStateAction>}
            >
                Sokmo backs up the databases it made for your sites.
            </EmptyState>
        );
    }

    const turnOn = canSet && unplanned.length > 0 && (
        <Button
            size="sm"
            variant="primary"
            aria-haspopup="dialog"
            disabled={selection.on}
            onClick={() => setPlanning(unplanned.map((site) => site.id))}
        >
            {unplanned.length === 1 ? 'Turn on backups' : `Turn on for all ${formatNumber(unplanned.length)}`}
        </Button>
    );
    const many = sites.length >= SEARCH_FROM;
    // A link can open a short list with a filter: it says so, and how to get out of it.
    const filtered = deferredQuery.trim() !== '' || inPlace.length < sites.length || chosenState !== 'all';
    const manyServers = servers.length > 1;
    const shownColumns = manyServers ? columns : columns.filter(({ key }) => key !== 'server');
    return (
        <>
            {nothing ? (
                <NoCopies
                    from={servers.length === 1 ? servers[0] : plural(servers.length, 'server')}
                    what={sites.length === 1 ? sites[0].domain : plural(sites.length, 'site')}
                    to={storage[0]?.name ?? null}
                    endpoint={storage[0]?.endpoint}
                    toNote={storage[0]?.bucket ?? 'not connected yet'}
                    lost={
                        servers.length === 1
                            ? 'If this server is lost today, its data is lost with it.'
                            : 'If a server is lost today, its data is lost with it.'
                    }
                    step={nextStep({ storage, ready, keyProps, unplanned, oldServers, canPlan, canManage, turnOn })}
                />
            ) : (
                <>
                    <KeyNotice {...keyProps} />
                    <AgentNotice servers={oldServers} />
                </>
            )}
            {!nothing && storage.length === 0 && (
                <Banner
                    folded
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
            )}
            {making && <FirstCopies sites={sites} />}
            {/* While every site is on its way, the card above has the whole answer. */}
            {!nothing && !(making && today && sites.every((site) => site.every !== 'off')) && (
                <TeamSafety
                    sites={sites}
                    nights={nights}
                    summary={summary}
                    today={today}
                    planAction={turnOn}
                    planWhy={
                        canPlan
                            ? // The dialog of the button says it too.
                              roomy && `We suggest every day, kept for 14 days. ${suggestedWhy}`
                            : 'Ask a deployer or admin of this team to turn it on.'
                    }
                />
            )}
            {/* On the first day there are no nights to compare. */}
            {!ofServer && !today && <ServerNights sites={sites} nights={nights} />}
            <Card as="section" aria-label="Sites">
                {(many || filtered) && (
                    <div role="search" className="flex flex-wrap items-center gap-2 border-b border-line px-4 py-3">
                        <label className="bar-field relative flex min-w-0 flex-[1_1_140px] max-sm:basis-20">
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
                        <FilterSheet
                            title="Filter the sites"
                            on={[server, project, chosenState !== 'all'].filter(Boolean).length}
                            done={`Show ${plural(shown.length, 'site')}`}
                            onClear={clear}
                        >
                            {!roomy ? (
                                <FilterTiles
                                    label="Backup"
                                    value={chosenState}
                                    options={states.map((value) => ({
                                        value,
                                        label: value === 'all' ? 'All' : filterLabels[value],
                                        count: value === 'all' ? inPlace.length : counts[value],
                                        mark: value !== 'all' && <NightMark state={groupMark[value]} size={8} />,
                                    }))}
                                    onChange={setState}
                                />
                            ) : (
                                <div
                                    {...stateRow.row}
                                    role="toolbar"
                                    aria-label="Filter by state"
                                    className="flex max-w-full flex-wrap items-center gap-0.5 rounded-md border border-line bg-sunken p-0.5"
                                >
                                    <Filter
                                        size={14}
                                        aria-hidden="true"
                                        className="mx-1.5 shrink-0 text-fg-2 max-lg:hidden"
                                    />
                                    {states.map((value) => (
                                        <button
                                            key={value}
                                            {...stateRow.item(value)}
                                            type="button"
                                            aria-pressed={chosenState === value}
                                            onClick={() => setState(value)}
                                            className={cn(
                                                'flex h-[26px] shrink-0 items-center gap-1.5 rounded-knob px-2 text-[12px] whitespace-nowrap transition-colors duration-100 max-lg:min-w-11! max-lg:justify-center pointer-coarse:h-[30px]',
                                                chosenState === value
                                                    ? 'bg-raised font-medium text-fg shadow-[0_0_0_1px_var(--color-line-strong)]'
                                                    : 'text-fg-muted hover:bg-hover hover:text-fg',
                                            )}
                                        >
                                            {value !== 'all' && <NightMark state={groupMark[value]} size={8} />}
                                            <span className="trim-text">
                                                {value === 'all' ? 'All' : filterLabels[value]}
                                            </span>
                                            <span className="trim-text nums text-[11.5px] text-fg-subtle">
                                                {formatNumber(value === 'all' ? inPlace.length : counts[value])}
                                            </span>
                                        </button>
                                    ))}
                                </div>
                            )}
                            {projects.length > 1 && (
                                <Picker
                                    label="Project"
                                    size="bar"
                                    value={project}
                                    searchPlaceholder="Find a project"
                                    options={[
                                        { value: '', label: 'All projects' },
                                        ...projects.map(([value, label]) => ({ value, label })),
                                    ]}
                                    onChange={setProject}
                                    className="max-w-40"
                                />
                            )}
                            {servers.length > 1 && (
                                <Picker
                                    label="Server"
                                    size="bar"
                                    value={server}
                                    searchPlaceholder="Find a server"
                                    options={[
                                        { value: '', label: 'All servers' },
                                        ...servers.map((name) => ({ value: name, label: name })),
                                    ]}
                                    onChange={setServer}
                                    className="max-w-40"
                                />
                            )}
                            {!roomy && (
                                <Picker
                                    label="Order"
                                    size="bar"
                                    value={sorting}
                                    options={sortings.filter(({ value }) => manyServers || !value.endsWith('server'))}
                                    onChange={setSorting}
                                />
                            )}
                        </FilterSheet>
                        {canSet && (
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
                                    clear();
                                }}
                            >
                                Clear the filters
                            </EmptyStateAction>
                        }
                    >
                        No site matches the current search and filters.
                    </EmptyState>
                ) : !roomy ? (
                    <ul aria-label="Backups by site" className="divide-y divide-line-muted">
                        {shown.map((site) => (
                            <PhoneSite
                                key={site.id}
                                site={site}
                                picked={selection.on && canSchedule(site) ? selection.chosen.has(site.id) : undefined}
                                onPick={selection.toggle}
                                onOpen={setSheet}
                            />
                        ))}
                    </ul>
                ) : (
                    <DataTable
                        label="Backups by site"
                        columns={shownColumns}
                        stack="50rem"
                        sorting={sorting}
                        onSort={many ? setSorting : undefined}
                        className={cn(!many && '[&_thead]:rounded-t-lg')}
                        order={deferredQuery.trim() ? 'best match first' : 'problems first'}
                    >
                        {shown.map((site) => (
                            <SiteLine
                                key={site.id}
                                site={site}
                                canSet={canSet}
                                server={manyServers}
                                picked={selection.on && canSchedule(site) ? selection.chosen.has(site.id) : undefined}
                                onPick={selection.toggle}
                                onPlan={setPlanning}
                            />
                        ))}
                    </DataTable>
                )}
                {!ofServer && (newSites || canSet) && (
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
                        {plural(withoutDatabase, 'more site')} {withoutDatabase === 1 ? 'is' : 'are'} not in this list:
                        no database, or one in SQLite, which Sokmo does not back up yet.
                    </p>
                )}
                <ChosenBar selection={selection} shown={selectable(shown)}>
                    <Button
                        className="shrink-0"
                        disabled={selection.chosen.size === 0}
                        aria-haspopup="dialog"
                        onClick={() => setPlanning([...selection.chosen])}
                    >
                        Set schedule
                    </Button>
                </ChosenBar>
            </Card>
            {!roomy && (
                <SiteSheet
                    site={sheet}
                    canSet={canSet}
                    onClose={() => setSheet(null)}
                    onPlan={(id) => {
                        setSheet(null);
                        setPlanning([id]);
                    }}
                />
            )}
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

/** The one thing between these sites and their first copy. */
function nextStep({
    storage,
    ready,
    keyProps,
    unplanned,
    oldServers,
    canPlan,
    canManage,
    turnOn,
}: {
    storage: StorageOption[];
    ready: boolean;
    keyProps: KeyProps;
    unplanned: BackupSite[];
    oldServers: OldServer[];
    canPlan: boolean;
    canManage: boolean;
    turnOn: ReactNode;
}): NextStep {
    if (storage.length === 0) {
        return canManage
            ? {
                  words: 'First connect a bucket: storage of your own, outside your servers.',
                  action: (
                      <Button size="sm" variant="primary" href="/storage">
                          Open Storage
                      </Button>
                  ),
              }
            : { words: 'An owner or admin of this team connects a bucket first. Copies go there.' };
    }
    if (!ready && keyProps.inFile) {
        return { words: 'First download the recovery file of Sokmo above. It has the key of these backups too.' };
    }
    if (!ready) {
        return keyProps.canDownload
            ? {
                  words: 'First save your backup key. Copies are encrypted, and only this key opens them. Keep it outside your servers, such as in a password manager.',
                  action: <KeyButton first reload={keyProps.reload} />,
              }
            : { words: 'The owner of this team must save the backup key first. Ask them to open this page.' };
    }
    if (unplanned.length === 0 && oldServers.length === 0) {
        return { words: 'A newer version of Sokmo saved the site language. Update Sokmo to turn on backups.' };
    }
    if (unplanned.length === 0) {
        const [server] = oldServers;
        if (!canManage)
            return { words: 'The servers need the Sokmo agent first. Ask an owner or admin to switch them.' };
        return oldServers.length === 1
            ? {
                  words: `${server.name} needs one change first: Sokmo must reach it through its agent. ${agentWhy}`,
                  action: <AgentButton server={server} />,
              }
            : {
                  words: (
                      <>
                          These servers need the Sokmo agent first. Switch them on their pages:{' '}
                          <ServerLinks servers={oldServers} />.
                      </>
                  ),
              };
    }
    if (!canPlan) return { words: 'Ask a deployer or admin of this team to turn on backups.' };
    return {
        words: (
            <>
                {unplanned.length === 1
                    ? 'Sokmo makes the first copy at once and opens it to see that it works. After that one every night.'
                    : 'Sokmo makes the first copies at once, one site at a time on each server, and opens each to see that it works. After that one every night.'}
                {oldServers.length > 0 && (
                    <>
                        {' '}
                        Not yet on <ServerLinks servers={oldServers} />: the Sokmo agent is missing there.
                    </>
                )}
            </>
        ),
        action: turnOn,
    };
}

const DAY = 86_400_000;
const isFresh = (site: BackupSite) => site.last_good_at !== null && Date.now() - Date.parse(site.last_good_at) < DAY;

interface SiteLineProps {
    site: BackupSite;
    canSet: boolean;
    /** Name its server: there is more than one. */
    server: boolean;
    /** Whether it is chosen, while the list is choosing. */
    picked?: boolean;
    onPick: (id: PublicId) => void;
    onPlan: (ids: PublicId[]) => void;
}

const nameLine = 'stretch-link text-[13px] font-medium text-fg [overflow-wrap:anywhere] @min-[50rem]:truncate';

const SiteLine = memo(function SiteLine({ site, canSet, server, picked, onPick, onPlan }: SiteLineProps) {
    const states = nightsOf(site);
    const plan = planWords(site.every, site.keep_days);
    return (
        <Row
            className={cn(
                'min-h-14 items-center py-2.5 transition-colors duration-100 hover:bg-hover',
                '@max-[50rem]:flex @max-[50rem]:flex-wrap @max-[50rem]:gap-x-3 @max-[50rem]:gap-y-2 @max-[50rem]:pb-3.5',
                columnsFrom['50rem'],
                picked !== undefined &&
                    'has-checked:bg-accent-muted [&_a]:pointer-events-none [&_button]:pointer-events-none',
            )}
        >
            <Cell head className="flex items-center gap-3 @max-[50rem]:flex-[1_1_calc(100%-10rem)]">
                {picked !== undefined && (
                    <span className="grid size-6 shrink-0 place-items-center">
                        <Checkbox id={`pick-${site.id}`} checked={picked} onCheckedChange={() => onPick(site.id)} />
                    </span>
                )}
                <span className="flex min-w-0 flex-col gap-0.5">
                    {picked === undefined ? (
                        <Link href={`/sites/${site.id}/backups`} title={site.name} className={nameLine}>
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
            <Cell className="@max-[50rem]:order-3 @max-[50rem]:w-full">
                <NightRow states={states} label={rowWords(states)} />
            </Cell>
            <Cell className="flex flex-col gap-0.5 text-[12px] @max-[50rem]:order-4 @max-[50rem]:flex-row @max-[50rem]:gap-2">
                {site.last_good_at ? (
                    <Time at={site.last_good_at} mode="near" className="text-fg-2" />
                ) : (
                    <span className="text-fg-subtle">None yet</span>
                )}
                <LastWords site={site} />
            </Cell>
            {server && (
                <Cell className="font-mono text-[11.5px] text-fg-muted @max-[50rem]:order-5">
                    <Link
                        href={`/servers/${site.server_id}`}
                        title={site.server}
                        className="tap-compact relative z-[1] block rounded-sm [overflow-wrap:anywhere] hover:text-fg hover:underline @min-[50rem]:truncate"
                    >
                        {site.server}
                    </Link>
                </Cell>
            )}
            <Cell className="flex @max-[50rem]:order-1 @max-[50rem]:ml-auto">
                {canSet && canSchedule(site) && !site.needs_agent ? (
                    <Button
                        size="sm"
                        variant="default"
                        aria-haspopup="dialog"
                        aria-label={
                            site.every === 'off'
                                ? `Turn on the backups of ${site.name}`
                                : `Change the backups of ${site.name}: ${plan}`
                        }
                        title={plan}
                        className="relative z-[1]"
                        onClick={() => onPlan([site.id])}
                    >
                        {site.every === 'off' ? 'Turn on' : shortPlan(site)}
                    </Button>
                ) : (
                    <span className="text-[12px] text-fg-muted">{site.every === 'off' ? 'Off' : shortPlan(site)}</span>
                )}
            </Cell>
        </Row>
    );
});

/** Whether there is a night to draw. */
const hasNights = (states: NightState[]) => states.some((state) => state !== 'unknown');

const PhoneSite = memo(function PhoneSite({
    site,
    picked,
    onPick,
    onOpen,
}: Pick<SiteLineProps, 'site' | 'picked' | 'onPick'> & { onOpen: (site: BackupSite) => void }) {
    if (picked !== undefined) {
        return (
            <li className="has-checked:bg-accent-muted">
                <label
                    htmlFor={`pick-${site.id}`}
                    className="flex min-h-14 cursor-pointer items-center gap-3 px-4 py-2.5"
                >
                    <Checkbox id={`pick-${site.id}`} checked={picked} onCheckedChange={() => onPick(site.id)} />
                    <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                        <span className="truncate text-[14px] leading-5 font-medium text-fg">{site.name}</span>
                        <span className="truncate text-[12px] leading-[18px] text-fg-muted">{site.domain}</span>
                    </span>
                </label>
            </li>
        );
    }
    const states = nightsOf(site);
    return (
        <li>
            <PhoneRow
                title={site.name}
                end={site.last_good_at ? <Time at={site.last_good_at} mode="near" /> : 'None yet'}
                line={hasNights(states) ? <NightRow states={states} label={rowWords(states)} /> : site.domain}
                lineEnd={
                    site.other_database ? (
                        <span className="text-danger-fg">{filterLabels.other}</span>
                    ) : site.needs_agent ? (
                        <span className="text-attention-fg">Needs the agent</span>
                    ) : site.every === 'off' && groupOf(site) === 'unplanned' ? (
                        'No schedule'
                    ) : (
                        <LastWords site={site} />
                    )
                }
                onClick={() => onOpen(site)}
            />
        </li>
    );
});

/** All of one site on a phone. */
function SiteSheet({
    site,
    canSet,
    onClose,
    onPlan,
}: {
    site: BackupSite | null;
    canSet: boolean;
    onClose: () => void;
    onPlan: (id: PublicId) => void;
}) {
    const states = site ? nightsOf(site) : [];
    return (
        <Dialog open={site !== null} onClose={onClose} title={site?.name} description={site?.domain} closeButton>
            {site && (
                <>
                    {site.needs_agent && (
                        <p className="text-[13px] text-attention-fg">Its server needs the Sokmo agent first.</p>
                    )}
                    {site.reason && (
                        <p className="text-[13px] [overflow-wrap:anywhere] text-danger-fg">{site.reason}</p>
                    )}
                    {hasNights(states) && (
                        <div className="flex flex-col gap-2">
                            <p className="lbl">Last {states.length} nights</p>
                            <NightRow states={states} label={rowWords(states)} className="h-auto w-full" />
                            <NightLegend states={states} />
                        </div>
                    )}
                    <Facts>
                        <Fact name="Last copy">
                            {site.last_good_at ? <Time at={site.last_good_at} mode="near" /> : 'None yet'}
                            <span className="block text-[12px]">
                                <LastWords site={site} />
                            </span>
                        </Fact>
                        <Fact name="Schedule">{site.every === 'off' ? 'Off' : shortPlan(site)}</Fact>
                        <Fact name="Server">
                            <Link
                                href={`/servers/${site.server_id}`}
                                className="-my-3 inline-block py-3 text-accent-fg hover:underline"
                            >
                                {site.server}
                            </Link>
                        </Fact>
                    </Facts>
                    <div className="flex flex-wrap justify-end gap-2">
                        {canSet && canSchedule(site) && !site.needs_agent && (
                            <Button variant="default" aria-haspopup="dialog" onClick={() => onPlan(site.id)}>
                                {site.every === 'off' ? 'Turn on backups' : 'Change the schedule'}
                            </Button>
                        )}
                        <Button href={`/sites/${site.id}/backups`}>Open its backups</Button>
                    </div>
                </>
            )}
        </Dialog>
    );
}

/** "Daily, 14 days". */
const shortPlan = ({ every, keep_days }: BackupSite) =>
    `${every === 'daily' ? 'Daily' : 'Every 6 h'}, ${keep_days} days`;

/** The marks of a row in words. */
function rowWords(states: NightState[]): string {
    const count = (some: (state: NightState) => boolean) => states.filter(some).length;
    const parts = [
        `${plural(count(covered), 'night')} with a copy`,
        count((state) => state === 'failed') && `${count((state) => state === 'failed')} failed`,
        count((state) => state === 'missed') && `${count((state) => state === 'missed')} missed`,
    ];
    return `Last ${states.length} nights: ${parts.filter(Boolean).join(', ')}`;
}

/** Under the time of the last copy: its size, or what is wrong or still to come. */
function LastWords({ site }: { site: BackupSite }) {
    if (site.active === 'running') return <span className="text-info-fg">Backing up</span>;
    const group = groupOf(site);
    // On the first day there was no night yet.
    const when = site.first ? '' : ' last night';
    if (group === 'failed') return <span className="text-danger-fg">Failed{when}</span>;
    if (group === 'missed') return <span className="text-attention-fg">Missed{when}</span>;
    if (site.active === 'queued') return <span className="text-fg-muted">Waiting to start</span>;
    if (group === 'first' && site.next_run_at) {
        const which = site.last_good_at === null ? 'First ' : 'Next ';
        return <Time at={site.next_run_at} mode="near" prefix={which} className="text-fg-muted" />;
    }
    if (site.bytes === null) return null;
    return <span className="nums text-fg-muted">{formatBytes(site.bytes)}</span>;
}
