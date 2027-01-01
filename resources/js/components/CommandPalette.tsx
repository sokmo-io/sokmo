import { Tip } from '@/components/Tip';
import { EmptyState } from '@/components/EmptyState';
import { router, usePage } from '@inertiajs/react';
import {
    Fragment,
    useEffect,
    useId,
    useMemo,
    useRef,
    useState,
    useSyncExternalStore,
    type KeyboardEvent,
    type ReactNode,
    type Ref,
} from 'react';

import { CornerDownLeft, Search, X, ArrowLeft } from '@/components/icons';
import { useFleetCounts } from '@/hooks/useFleetCounts';
import { usePermissions } from '@/hooks/usePermissions';
import { useTheme } from '@/hooks/useTheme';
import { cn } from '@/lib/cn';
import { firstLine } from '@/lib/commit';
import { enterDialog, leaveDialog } from '@/lib/dialogStack';
import { returnFocus, trapTab } from '@/lib/focus';
import { plural, shortSha } from '@/lib/format';
import { paletteResults, type Command, type Recent } from '@/lib/paletteResults';
import { loadSearchIndex, startSearchIndex, useSearchIndex } from '@/lib/searchIndex';
import { lookFor, serverStatus, siteStatus } from '@/lib/status';

import { useConnectionPages } from './navigation';
import { Icon } from './Icon';
import { copyText } from './Ident';
import { deploySite, paletteCommands, rollBackSite } from './paletteCommands';
import { Keys } from './Kbd';
import { SearchStatus } from './SearchStatus';
import { Skeleton } from './Skeleton';
import { SiteMark } from '@/components/SiteMark';
import { StatusMark } from './StatusLed';

/*
 * Cmd/Ctrl+K: jump anywhere or run a verb. With nothing typed it shows what
 * you visited last, what needs a look right now, then one row per area with
 * its G-then-X key. A site row takes modifiers: ⌘↵ deploys, ⌥↵ rolls back
 * (through the site's own confirm), ⇧↵ copies the domain. With no match it
 * offers to create a site by that name or search the diary for it.
 * With more than a few sites, "logs" or "restart" first asks which site.
 * Sites and servers come from the search index, which loads when this opens.
 */

// ---------------------------------------------------------------- open state

let isOpen = false;
let initialQuery = '';
const openListeners = new Set<() => void>();

function setOpen(next: boolean, query = ''): void {
    isOpen = next;
    initialQuery = query;
    openListeners.forEach((listener) => listener());
}

/** Opens the palette, optionally with a query typed in, e.g. "deploy ". */
export function openPalette(query = ''): void {
    setOpen(true, query);
}

function usePaletteOpen(): boolean {
    return useSyncExternalStore(
        (listener) => {
            openListeners.add(listener);
            return () => openListeners.delete(listener);
        },
        () => isOpen,
        () => false,
    );
}

function isApple(): boolean {
    return /Mac|iPhone|iPad/.test(navigator.platform);
}

/** "⌘K" on Apple devices, "Ctrl K" elsewhere. Rendered after hydration only. */
export function useShortcutLabel(): string {
    return useSyncExternalStore(
        () => () => {},
        () => (isApple() ? '⌘K' : 'Ctrl K'),
        () => '',
    );
}

// ------------------------------------------------------------------ recents

// This instance belongs to one authenticated user and team. Unmounting discards all metadata.
function workspaceHistory() {
    let history: Recent[] = [];
    function recordRecent(item: Recent) {
        history = [item, ...history.filter((old) => old.key !== item.key)].slice(0, 5);
    }

    function isRecord(value: unknown): value is Record<string, unknown> {
        return typeof value === 'object' && value !== null;
    }

    function str(value: unknown): string | undefined {
        return typeof value === 'string' ? value : undefined;
    }

    /** Notes the entity this page is about, for "Recent". */
    function noteVisit(component: string, props: Record<string, unknown>): void {
        const site = isRecord(props.site) ? props.site : null;
        const server = isRecord(props.server) ? props.server : null;
        const deployment = isRecord(props.deployment) ? props.deployment : null;
        if (component === 'Sites/Show' && site && typeof site.id === 'string' && typeof site.domain === 'string') {
            recordRecent({
                key: `site-${site.id}`,
                kind: 'site',
                label: str(site.name) ?? site.domain,
                hint: site.domain,
                href: `/sites/${site.id}`,
                tone: lookFor(siteStatus, str(site.status)).tone,
            });
        } else if (
            component === 'Servers/Show' &&
            server &&
            typeof server.id === 'string' &&
            typeof server.name === 'string'
        ) {
            recordRecent({
                key: `server-${server.id}`,
                kind: 'server',
                label: server.name,
                hint: str(server.ip_address),
                href: `/servers/${server.id}`,
                tone: lookFor(serverStatus, str(server.status)).tone,
            });
        } else if (component === 'Deployments/Show' && deployment && typeof deployment.id === 'string') {
            const name = str(site?.name) ?? 'a site';
            recordRecent({
                key: `deployment-${deployment.id}`,
                kind: 'deployment',
                label: `Deploy ${shortSha(str(deployment.sha))} of ${name}`,
                hint: [site?.domain, firstLine(str(deployment.message))].filter(Boolean).join(' · '),
                href: `/deployments/${deployment.id}`,
            });
        }
    }

    return { noteVisit, readRecents: () => history };
}

function Highlighted({ text, hits }: { text: string; hits: Set<number> }) {
    if (hits.size === 0) {
        return <>{text}</>;
    }
    const parts: ReactNode[] = [];
    let run = '';
    let runHit = hits.has(0);
    for (let i = 0; i < text.length; i++) {
        const hit = hits.has(i);
        if (hit !== runHit) {
            parts.push(
                runHit ? (
                    <span key={i} className="font-medium text-fg">
                        {run}
                    </span>
                ) : (
                    <Fragment key={i}>{run}</Fragment>
                ),
            );
            run = '';
            runHit = hit;
        }
        run += text[i];
    }
    parts.push(
        runHit ? (
            <span key="end" className="font-medium text-fg">
                {run}
            </span>
        ) : (
            <Fragment key="end">{run}</Fragment>
        ),
    );
    return <span className="text-fg-muted">{parts}</span>;
}

interface Modifiers {
    mod: boolean;
    alt: boolean;
    shift: boolean;
}

// ------------------------------------------------------------ component

export function CommandPalette() {
    const page = usePage();
    const [{ noteVisit, readRecents }] = useState(workspaceHistory);
    const { manage, deploy } = usePermissions();
    const connectionPages = useConnectionPages();
    const open = usePaletteOpen();
    const [theme, setTheme] = useTheme();
    const dialogRef = useRef<HTMLDialogElement>(null);
    const inputRef = useRef<HTMLInputElement>(null);
    const listRef = useRef<HTMLDivElement>(null);
    const returnTo = useRef<HTMLElement | null>(null);
    const [query, setQuery] = useState('');
    /** The row chosen with the arrows or the pointer. Without one it is the best match, the first. */
    const [picked, setPicked] = useState<string | null>(null);
    /** What is asked for a site or server, and what was typed to get there. */
    const [asking, setAsking] = useState<{ key: string; query: string } | null>(null);
    /** Enter came before the sites did. */
    const [waiting, setWaiting] = useState<Modifiers | null>(null);
    const [recents, setRecents] = useState<Recent[]>([]);
    const listId = useId();
    const { index, problem } = useSearchIndex();
    const loading = !index && !problem;
    const fleet = useFleetCounts();
    const teams = page.props.teams ?? [];
    const team = page.props.team ?? null;
    const projects = page.props.projects;

    const teamId = team?.id ?? null;
    useEffect(() => {
        startSearchIndex(teamId);
        return () => {
            startSearchIndex(null);
            setOpen(false);
        };
    }, [teamId]);

    useEffect(() => {
        noteVisit(page.component, page.props as Record<string, unknown>);
    }, [page.component, page.props]);

    useEffect(() => {
        function onKey(event: globalThis.KeyboardEvent) {
            if ((event.metaKey || event.ctrlKey) && !event.altKey && event.key.toLowerCase() === 'k') {
                event.preventDefault();
                setOpen(!isOpen);
            }
        }
        window.addEventListener('keydown', onKey);
        return () => window.removeEventListener('keydown', onKey);
    }, []);

    useEffect(() => {
        const dialog = dialogRef.current;
        if (!dialog) {
            return;
        }
        if (open && !dialog.open) {
            returnTo.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
            void loadSearchIndex();
            setQuery(initialQuery);
            setPicked(null);
            setAsking(null);
            setWaiting(null);
            // The current page is not a "recent" place to go.
            setRecents(readRecents().filter((item) => item.href !== page.url.split('?')[0]));
            enterDialog(dialog);
            dialog.showModal();
            inputRef.current?.focus();
        } else if (!open && dialog.open) {
            leaveDialog(dialog);
            dialog.close();
            returnFocus(returnTo.current);
        }
    }, [open, page.url]);

    // Another team replaces the open palette without closing it.
    useEffect(() => {
        const dialog = dialogRef.current;
        return () => (dialog ? leaveDialog(dialog) : undefined);
    }, []);

    // Close when a visit starts somewhere else (a link outside, the back button), not when the page polls.
    useEffect(
        () => router.on('start', ({ detail }) => (isOpen && !detail.visit.async ? setOpen(false) : undefined)),
        [],
    );

    const { commands, perItem } = useMemo(() => {
        if (!open) return { commands: [], perItem: [] };
        return paletteCommands({ index, setTheme, theme, recents, teams, team, projects, connectionPages });
    }, [open, index, setTheme, theme, recents, teams, team, projects, connectionPages]);

    const results = useMemo(
        () =>
            paletteResults({
                commands,
                perItem,
                asking: asking?.key,
                recents,
                query,
                manage,
                deploy,
                loaded: Boolean(index),
                loading,
                fleet,
                visit: (href) => router.visit(href),
            }),
        [commands, perItem, asking, recents, query, manage, deploy, index, loading, fleet],
    );
    const { asked } = results;

    const activeIndex = Math.max(
        results.flat.findIndex((command) => command.id === picked),
        0,
    );
    const activeCommand = results.flat[activeIndex];

    useEffect(() => {
        if (!activeCommand) {
            return;
        }
        listRef.current
            ?.querySelector<HTMLElement>(`[data-command="${CSS.escape(activeCommand.id)}"]`)
            ?.scrollIntoView({ block: 'nearest' });
    }, [activeCommand]);

    // What a person types and enters must do the same before and after the sites are here.
    useEffect(() => {
        if (!waiting || loading) return;
        setWaiting(null);
        if (activeCommand && index) run(activeCommand, waiting);
    }, [waiting, loading, index, activeCommand]);

    function ask(next: { key: string; query: string } | null) {
        setQuery(next ? '' : (asking?.query ?? ''));
        setAsking(next);
        setPicked(null);
        inputRef.current?.focus();
    }

    function run(command: Command, modifiers?: Modifiers) {
        if (command.asks) {
            ask({ key: command.asks, query });
            return;
        }
        // Once an action waits for its site, the keys that act on a site have nothing to add.
        const site = asked ? undefined : command.site;
        setOpen(false);
        const canRun = deploy && site?.runtime !== 'unknown';
        if (site && canRun && modifiers?.mod) {
            deploySite(site);
        } else if (site && canRun && modifiers?.alt) {
            rollBackSite(site);
        } else if (site && modifiers?.shift) {
            copyText(site.domain, site.domain);
        } else {
            command.run();
        }
    }

    function onKeyDown(event: KeyboardEvent<HTMLInputElement>) {
        const count = results.flat.length;
        const pick = (at: number) => setPicked(results.flat[at]?.id ?? null);
        if (asking && event.key === 'Backspace' && query === '') {
            event.preventDefault();
            ask(null);
        } else if (event.key === 'ArrowDown') {
            event.preventDefault();
            pick((activeIndex + 1) % count);
        } else if (event.key === 'ArrowUp') {
            event.preventDefault();
            pick((activeIndex - 1 + count) % count);
        } else if (event.key === 'Home' && event.ctrlKey) {
            pick(0);
        } else if (event.key === 'End' && event.ctrlKey) {
            pick(count - 1);
        } else if (event.key === 'Enter') {
            event.preventDefault();
            const modifiers = {
                mod: isApple() ? event.metaKey : event.ctrlKey,
                alt: event.altKey,
                shift: event.shiftKey,
            };
            if (loading && query.trim() && !picked) {
                setWaiting(modifiers);
            } else if (activeCommand) {
                run(activeCommand, modifiers);
            }
        }
    }

    const optionId = (command: Command) => `${listId}-${command.id}`;

    return (
        <dialog
            ref={dialogRef}
            aria-label="Command palette"
            onCancel={(event) => {
                event.preventDefault();
                if (asking) ask(null);
                else setOpen(false);
            }}
            onKeyDown={(event) => trapTab(event, dialogRef.current)}
            onClick={(event) => event.target === event.currentTarget && setOpen(false)}
            className="ui-dialog ui-palette mobile-sheet mx-auto mt-[12vh] mb-auto w-[min(640px,calc(100vw-1.5rem))] overflow-hidden rounded-lg border border-line-strong bg-overlay p-0 text-fg shadow-[0_24px_60px_-12px_var(--s-shadow-strong)]"
        >
            {open && (
                <div className="flex max-h-[min(560px,80dvh)] flex-col">
                    <div className="flex items-center gap-2.5 border-b border-line px-3.5 has-[input:focus-visible]:border-(--color-ring)">
                        {asked ? (
                            <Tip text="Back to search">
                                <button
                                    type="button"
                                    aria-label="Back to search"
                                    onClick={() => ask(null)}
                                    className="tap-compact -ml-1.5 flex h-8 max-w-[60%] shrink-0 cursor-pointer items-center gap-1.5 rounded-md bg-subtle px-2 text-[12.5px] font-medium text-fg-2 hover:text-fg pointer-coarse:h-11"
                                >
                                    <ArrowLeft size={14} aria-hidden="true" className="shrink-0" />
                                    <span className="truncate">{asked.label}…</span>
                                </button>
                            </Tip>
                        ) : (
                            <Search size={16} aria-hidden="true" className="shrink-0 text-fg-2" />
                        )}
                        <input
                            ref={inputRef}
                            role="combobox"
                            aria-expanded="true"
                            aria-controls={listId}
                            aria-autocomplete="list"
                            aria-activedescendant={activeCommand ? optionId(activeCommand) : undefined}
                            aria-label={
                                asked
                                    ? `${asked.label} which ${asked.kind}?`
                                    : 'Search pages, sites, servers and actions'
                            }
                            aria-describedby={`${listId}-keys`}
                            value={query}
                            onChange={(event) => {
                                setQuery(event.target.value);
                                setPicked(null);
                                setWaiting(null);
                            }}
                            onKeyDown={onKeyDown}
                            placeholder={asked ? `Which ${asked.kind}?` : 'Search sites, servers and actions'}
                            autoComplete="off"
                            autoCapitalize="none"
                            spellCheck={false}
                            className="h-12 min-w-0 flex-auto bg-transparent text-base outline-none placeholder:text-fg-subtle sm:text-[13.5px]"
                        />
                        <kbd className={cn(cap, 'shrink-0 max-lg:hidden pointer-coarse:hidden')}>esc</kbd>
                        <Tip text="Close search">
                            <button
                                type="button"
                                aria-label="Close search"
                                onClick={() => setOpen(false)}
                                className="touch-label grid size-11 shrink-0 place-items-center rounded-md text-fg-2 lg:hidden"
                            >
                                <X size={18} />
                                <span className="touch-only">Close</span>
                            </button>
                        </Tip>
                    </div>

                    {problem && (
                        <div className="border-b border-line px-1.5 py-0.5">
                            <SearchStatus rows={0} />
                        </div>
                    )}

                    <PaletteList
                        listRef={listRef}
                        listId={listId}
                        query={query}
                        results={results}
                        activeCommand={activeCommand}
                        optionId={optionId}
                        run={run}
                        setPicked={setPicked}
                        loading={loading}
                    />
                    <PaletteKeys
                        listId={listId}
                        results={results}
                        activeCommand={activeCommand}
                        deploy={deploy}
                        loading={loading}
                    />
                </div>
            )}
        </dialog>
    );
}

interface ResultProps {
    listId: string;
    results: ReturnType<typeof paletteResults>;
    activeCommand: Command | undefined;
    loading: boolean;
}

interface ListProps extends ResultProps {
    listRef: Ref<HTMLDivElement>;
    query: string;
    optionId: (command: Command) => string;
    run: (command: Command, modifiers?: Modifiers) => void;
    setPicked: (id: string) => void;
}

function PaletteList({ listRef, listId, query, results, activeCommand, optionId, run, setPicked, loading }: ListProps) {
    const { asked } = results;
    return (
        <div
            ref={listRef}
            id={listId}
            role="listbox"
            aria-label="Results"
            className="min-h-0 flex-auto overflow-y-auto overscroll-contain p-1.5"
        >
            {asked && results.flat.length === 0 && (
                <p className="px-2.5 py-6 text-center text-[13px] text-fg-muted">
                    No {asked.kind} matches “{query.trim()}”.
                </p>
            )}
            {activeCommand?.id === 'search-diary-for' && <HelpLines lines={results.help} />}
            {activeCommand?.group === 'Nothing found' ? (
                <div
                    id={optionId(activeCommand)}
                    data-command={activeCommand.id}
                    role="option"
                    aria-selected="true"
                    onClick={() => run(activeCommand)}
                    className="cursor-pointer rounded-md bg-selected"
                >
                    <EmptyState
                        bare
                        art="search"
                        title="Nothing found"
                        action={
                            <span className="px-2.5 text-xs font-medium text-fg-2 underline underline-offset-4">
                                {activeCommand.label}
                            </span>
                        }
                    >
                        No results for “{query.trim()}”.
                    </EmptyState>
                </div>
            ) : (
                results.sections.map((section) => (
                    <div
                        key={section.group}
                        role="group"
                        aria-labelledby={`${listId}-${section.group}`}
                        className="pb-1"
                    >
                        <div id={`${listId}-${section.group}`} className="lbl px-2.5 pt-3 pb-1.5">
                            {section.group}
                        </div>
                        {section.items.map((command) => {
                            const selected = command === activeCommand;
                            return (
                                <div
                                    key={command.id}
                                    id={optionId(command)}
                                    data-command={command.id}
                                    role="option"
                                    aria-selected={selected}
                                    onMouseMove={() => !selected && setPicked(command.id)}
                                    onClick={(event) =>
                                        run(command, {
                                            mod: event.metaKey || event.ctrlKey,
                                            alt: event.altKey,
                                            shift: event.shiftKey,
                                        })
                                    }
                                    className={cn(
                                        'relative flex min-h-9 cursor-pointer items-center gap-2.5 rounded-md px-2.5 py-1.5 pointer-coarse:min-h-11',
                                        selected && 'bg-selected',
                                    )}
                                >
                                    <span className="grid w-4 shrink-0 place-items-center">
                                        {command.tone ? (
                                            <StatusMark tone={command.tone} size={9} />
                                        ) : command.icon ? (
                                            <Icon
                                                name={command.icon}
                                                size={16}
                                                className={selected ? 'text-accent-fg' : 'text-fg-2'}
                                            />
                                        ) : null}
                                    </span>
                                    {command.site?.runtime && command.tone && (
                                        <SiteMark
                                            site={{
                                                runtime: command.site.runtime,
                                                favicon_url: command.site.favicon_url,
                                            }}
                                        />
                                    )}
                                    <span title={command.label} className="min-w-0 flex-auto truncate text-[13px]">
                                        <Highlighted
                                            text={command.label}
                                            hits={results.hits.get(command.id) ?? new Set()}
                                        />
                                    </span>
                                    {command.hint && (
                                        <span
                                            title={command.hint}
                                            className="max-w-[40%] shrink-0 truncate font-mono text-[11px] text-fg-subtle"
                                        >
                                            {command.hint}
                                        </span>
                                    )}
                                    {command.shortcut && <Keys keys={command.shortcut} />}
                                    {selected && !command.shortcut && (
                                        <CornerDownLeft size={14} aria-hidden="true" className="shrink-0 text-fg-2" />
                                    )}
                                </div>
                            );
                        })}
                        <ComingRows count={section.coming} />
                        {section.more > 0 && (
                            <p className="px-2.5 py-1 font-mono text-[11px] text-fg-subtle">
                                {section.more} more. Type to narrow them down.
                            </p>
                        )}
                    </div>
                ))
            )}
            {activeCommand?.id !== 'search-diary-for' && <HelpLines lines={results.help} />}
            {loading && query.trim() && <ComingRows count={3} />}
        </div>
    );
}

function PaletteKeys({ listId, results, activeCommand, deploy, loading }: ResultProps & { deploy: boolean }) {
    const { asked } = results;
    const mod = typeof navigator !== 'undefined' && isApple() ? '⌘' : 'Ctrl';
    return (
        <div
            id={`${listId}-keys`}
            className="max-lg:sr-only flex flex-wrap items-center gap-x-4 gap-y-1 border-t border-line bg-sunken px-3.5 py-2 font-mono text-[11px] text-fg-subtle"
        >
            {activeCommand?.site && !asked ? (
                <>
                    <span>
                        <kbd className={kbd}>↵</kbd> open
                    </span>
                    {deploy && activeCommand.site.runtime !== 'unknown' && (
                        <>
                            <span>
                                <kbd className={kbd}>{mod}↵</kbd> deploy
                            </span>
                            <span>
                                <kbd className={kbd}>⌥↵</kbd> roll back
                            </span>
                        </>
                    )}
                    <span>
                        <kbd className={kbd}>⇧↵</kbd> copy domain
                    </span>
                </>
            ) : (
                <>
                    <span>
                        <kbd className={kbd}>↑↓</kbd> move
                    </span>
                    <span>
                        <kbd className={kbd}>↵</kbd> open
                    </span>
                    <span>
                        <kbd className={kbd}>esc</kbd> {asked ? 'back' : 'close'}
                    </span>
                </>
            )}
            <span className="ml-auto" role="status">
                {loading ? 'Loading sites and servers…' : plural(results.flat.length, 'result')}
                {results.help.length > 0 && <span className="sr-only">. {results.help.join(' ')}</span>}
            </span>
        </div>
    );
}

/** What Sokmo does by itself or does not have. The status line below reads it out. */
function HelpLines({ lines }: { lines: string[] }) {
    return lines.map((line) => (
        <p
            key={line}
            aria-hidden="true"
            className="flex gap-2.5 px-2.5 py-2 text-[12.5px] leading-relaxed text-fg-muted"
        >
            <Icon name="help" size={16} className="mt-0.5 shrink-0 text-fg-2" />
            <span className="min-w-0">{line}</span>
        </p>
    ));
}

/** Rows of sites or servers that are still on their way. */
function ComingRows({ count }: { count: number }) {
    return Array.from({ length: count }, (_, row) => (
        <div
            key={row}
            aria-hidden="true"
            className="flex min-h-9 items-center px-2.5 text-[13px] pointer-coarse:min-h-11"
        >
            <Skeleton className={['w-40', 'w-56', 'w-32'][row % 3]} />
        </div>
    ));
}

const cap =
    'inline-grid h-[18px] min-w-[18px] place-items-center rounded-sm border border-line-strong/70 bg-subtle px-[5px] font-mono text-[10.5px] leading-none font-medium text-fg-muted';
const kbd = cn(cap, 'mr-1.5');
