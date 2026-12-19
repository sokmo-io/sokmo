import { router, usePage } from '@inertiajs/react';
import { useEffect, useId, useMemo, useRef, useState, useSyncExternalStore, type KeyboardEvent } from 'react';

import { cn } from '@/lib/cn';
import { trapTab } from '@/lib/focus';
import { lookFor, siteStatus, type IconName } from '@/lib/oyen';
import type { Id } from '@/types/models';
import type { PaletteServer, PaletteSite } from '@/types/shared';

import { CornerDownLeft, LogOut, Monitor, Moon, Plus, Search, Sun } from 'lucide-react';

import { useTheme } from '@/hooks/useTheme';

import { Icon, type IconSource } from './Icon';
import { OyenIcon } from './Art';
import { notify } from './Toast';

/*
 * Cmd/Ctrl+K: jump to any page, site or server, or run an action such as
 * Deploy. Sites and servers come from the shared `palette` prop when the
 * backend sends it, and otherwise from every page visited this session.
 */

type Group = 'Go to' | 'Sites' | 'Servers' | 'Actions';

interface Command {
    id: string;
    group: Group;
    label: string;
    /** Shown after the label, e.g. the server a site runs on. */
    hint?: string;
    icon: IconSource;
    /** Extra words that should find it, e.g. "home dashboard" for Overview. */
    keywords?: string;
    run: () => void;
}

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

/** "⌘K" on Apple devices, "Ctrl K" elsewhere. Rendered after hydration only. */
export function useShortcutLabel(): string {
    return useSyncExternalStore(
        () => () => {},
        () => (/Mac|iPhone|iPad/.test(navigator.platform) ? '⌘K' : 'Ctrl K'),
        () => '',
    );
}

// ------------------------------------------------- what the palette knows

const seenSites = new Map<Id, PaletteSite>();
const seenServers = new Map<Id, PaletteServer>();

function isRecord(value: unknown): value is Record<string, unknown> {
    return typeof value === 'object' && value !== null;
}

function rememberSite(value: unknown, serverName?: string): void {
    if (isRecord(value) && typeof value.id === 'number' && typeof value.domain === 'string') {
        const before = seenSites.get(value.id);
        seenSites.set(value.id, {
            id: value.id,
            domain: value.domain,
            status: typeof value.status === 'string' ? value.status : before?.status,
            server_name:
                typeof value.server_name === 'string' ? value.server_name : (serverName ?? before?.server_name),
        });
    }
}

function rememberServer(value: unknown): void {
    if (isRecord(value) && typeof value.id === 'number' && typeof value.name === 'string') {
        seenServers.set(value.id, {
            id: value.id,
            name: value.name,
            status: typeof value.status === 'string' ? value.status : undefined,
        });
        if (Array.isArray(value.sites)) {
            value.sites.forEach((site) => rememberSite(site, value.name as string));
        }
    }
}

/** Picks sites and servers out of whatever page is showing. */
function harvest(props: Record<string, unknown>): void {
    if (Array.isArray(props.servers)) {
        props.servers.forEach(rememberServer);
    }
    if (Array.isArray(props.sites)) {
        const server = isRecord(props.server) && typeof props.server.name === 'string' ? props.server.name : undefined;
        props.sites.forEach((site) => rememberSite(site, server));
    }
    if (props.server) {
        rememberServer({ ...(props.server as object), sites: undefined });
    }
    if (props.site) {
        rememberSite(props.site);
    }
}

// ------------------------------------------------------------- matching

function normalise(text: string): string {
    return text.toLowerCase().normalize('NFKD');
}

/** Every word of the query must appear; a label that starts with it ranks first. */
function score(command: Command, words: string[]): number {
    if (words.length === 0) {
        return 1;
    }
    const label = normalise(command.label);
    const haystack = `${label} ${normalise(command.hint ?? '')} ${normalise(command.keywords ?? '')}`;
    let total = 0;
    for (const word of words) {
        const at = haystack.indexOf(word);
        if (at === -1) {
            return 0;
        }
        total += label.startsWith(word) ? 3 : at === 0 || haystack[at - 1] === ' ' || haystack[at - 1] === '.' ? 2 : 1;
    }
    return total;
}

const groupOrder: Group[] = ['Go to', 'Sites', 'Servers', 'Actions'];
/** With nothing typed, a long list of sites would bury the actions. */
const IDLE_LIMIT = 6;

// ------------------------------------------------------------ component

export function CommandPalette() {
    const page = usePage();
    const open = usePaletteOpen();
    const [, setTheme] = useTheme();
    const dialogRef = useRef<HTMLDialogElement>(null);
    const inputRef = useRef<HTMLInputElement>(null);
    const listRef = useRef<HTMLDivElement>(null);
    const returnTo = useRef<HTMLElement | null>(null);
    const [query, setQuery] = useState('');
    const [active, setActive] = useState(0);
    const listId = useId();
    const shared = page.props.palette ?? null;

    useEffect(() => {
        harvest(page.props as Record<string, unknown>);
    }, [page.props]);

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
            setQuery(initialQuery);
            setActive(0);
            dialog.showModal();
            inputRef.current?.focus();
        } else if (!open && dialog.open) {
            dialog.close();
            returnTo.current?.focus();
        }
    }, [open]);

    // Close when a visit starts somewhere else (a link outside, the back button).
    useEffect(() => router.on('start', () => isOpen && setOpen(false)), []);

    const commands = useMemo<Command[]>(() => {
        if (!open) {
            return [];
        }
        // The shared index is the whole team, fresh on every visit, so it wins over what this
        // session saw (which may hold deleted sites). Without it, fall back to what was seen.
        const sites = shared?.sites ? new Map<Id, PaletteSite>() : new Map(seenSites);
        const servers = shared?.servers ? new Map<Id, PaletteServer>() : new Map(seenServers);
        shared?.sites?.forEach((site) => sites.set(site.id, site));
        shared?.servers?.forEach((server) => servers.set(server.id, server));

        const visit = (href: string) => () => router.visit(href);
        const list: Command[] = [
            {
                id: 'go-overview',
                group: 'Go to',
                label: 'Overview',
                icon: 'home',
                keywords: 'home dashboard',
                run: visit('/'),
            },
            { id: 'go-servers', group: 'Go to', label: 'Servers', icon: 'server', run: visit('/servers') },
            { id: 'go-sites', group: 'Go to', label: 'Sites', icon: 'site', run: visit('/sites') },
            {
                id: 'go-agents',
                group: 'Go to',
                label: 'Agents',
                icon: 'agent',
                keywords: 'mcp tokens',
                run: visit('/agents'),
            },
            {
                id: 'go-diary',
                group: 'Go to',
                label: 'Diary',
                icon: 'history',
                keywords: 'audit log history',
                run: visit('/audit'),
            },
            {
                id: 'go-github',
                group: 'Go to',
                label: 'GitHub settings',
                icon: 'github',
                keywords: 'settings github app webhook repositories install connect',
                run: visit('/settings/github'),
            },
            {
                id: 'go-security',
                group: 'Go to',
                label: 'Security settings',
                icon: 'firewall',
                keywords: 'settings two-factor 2fa totp authenticator recovery codes password',
                run: visit('/settings/security'),
            },
            {
                id: 'go-notifications',
                group: 'Go to',
                label: 'Notification settings',
                icon: 'toast-success',
                keywords: 'settings notifications alerts slack discord telegram email webhook channels',
                run: visit('/settings/notifications'),
            },
            {
                id: 'new-server',
                group: 'Actions',
                label: 'Add a server',
                icon: Plus,
                keywords: 'new create provision',
                run: visit('/servers/create'),
            },
            {
                id: 'new-site',
                group: 'Actions',
                label: 'Create a site',
                icon: Plus,
                keywords: 'new add',
                run: visit('/sites/create'),
            },
            {
                id: 'new-token',
                group: 'Actions',
                label: 'Make an agent token',
                icon: 'ssh-key',
                keywords: 'mcp new create',
                run: visit('/agents#make-title'),
            },
            {
                id: 'connect-github',
                group: 'Actions',
                label: 'Connect GitHub',
                icon: 'github',
                keywords: 'register install github app',
                run: visit('/settings/github'),
            },
            {
                id: 'two-factor',
                group: 'Actions',
                label: 'Set up two-factor sign-in',
                icon: 'firewall',
                keywords: '2fa totp authenticator security',
                run: visit('/settings/security'),
            },
            {
                id: 'add-channel',
                group: 'Actions',
                label: 'Add a notification channel',
                icon: Plus,
                keywords: 'alerts slack discord telegram email webhook notify',
                run: visit('/settings/notifications#add-channel-title'),
            },
        ];

        for (const site of sites.values()) {
            const status = site.status ? lookFor(siteStatus, site.status).label.toLowerCase() : undefined;
            list.push({
                id: `site-${site.id}`,
                group: 'Sites',
                label: site.domain,
                hint: [site.server_name, status].filter(Boolean).join(' · ') || undefined,
                icon: 'site',
                keywords: 'open site',
                run: visit(`/sites/${site.id}`),
            });
            list.push({
                id: `deploy-${site.id}`,
                group: 'Actions',
                label: `Deploy ${site.domain}`,
                icon: 'deploy',
                keywords: 'ship release',
                run: () =>
                    router.post(
                        `/sites/${site.id}/deploy`,
                        {},
                        {
                            preserveScroll: true,
                            onError: (errors) =>
                                notify(
                                    'error',
                                    errors.deploy ?? errors.sha ?? `Oyen couldn’t start a deploy of ${site.domain}.`,
                                ),
                        },
                    ),
            });
            list.push({
                id: `env-${site.id}`,
                group: 'Actions',
                label: `Environment of ${site.domain}`,
                icon: 'env',
                keywords: 'env keys secrets variables',
                run: visit(`/sites/${site.id}/environment`),
            });
        }
        for (const server of servers.values()) {
            list.push({
                id: `server-${server.id}`,
                group: 'Servers',
                label: server.name,
                hint:
                    server.status === 'provisioning'
                        ? 'setting up'
                        : server.status === 'failed'
                          ? 'setup failed'
                          : undefined,
                icon: 'server',
                keywords: 'open server',
                run: visit(`/servers/${server.id}`),
            });
        }
        list.push(
            {
                id: 'theme-light',
                group: 'Actions',
                label: 'Use the light theme',
                icon: Sun,
                keywords: 'theme appearance colour color mode',
                run: () => setTheme('light'),
            },
            {
                id: 'theme-dark',
                group: 'Actions',
                label: 'Use the dark theme',
                icon: Moon,
                keywords: 'theme appearance colour color mode night',
                run: () => setTheme('dark'),
            },
            {
                id: 'theme-system',
                group: 'Actions',
                label: 'Match the system theme',
                icon: Monitor,
                keywords: 'theme appearance colour color mode auto',
                run: () => setTheme('system'),
            },
            {
                id: 'logout',
                group: 'Actions',
                label: 'Log out',
                icon: LogOut,
                keywords: 'sign out',
                run: () => router.post('/logout'),
            },
        );
        return list;
    }, [open, shared, setTheme]);

    const results = useMemo(() => {
        const words = normalise(query).split(/\s+/).filter(Boolean);
        const scored = commands
            .map((command) => ({ command, score: score(command, words) }))
            .filter((entry) => entry.score > 0);
        const grouped = groupOrder
            .map((group) => {
                let items = scored.filter((entry) => entry.command.group === group);
                if (words.length > 0) {
                    items = [...items].sort((a, b) => b.score - a.score);
                } else if (group === 'Actions') {
                    // Per-site actions only show up once you type.
                    items = items.filter((entry) => !/^(deploy|env)-/.test(entry.command.id));
                }
                // The fixed pages always show; long lists of sites and servers are cut while idle.
                const limit = words.length > 0 ? 50 : group === 'Go to' ? items.length : IDLE_LIMIT;
                return {
                    group,
                    best: items[0]?.score ?? 0,
                    items: items.slice(0, limit).map((entry) => entry.command),
                    more: Math.max(items.length - limit, 0),
                };
            })
            .filter((section) => section.items.length > 0);
        if (words.length > 0) {
            // The section with the best match comes first; ties keep groupOrder.
            grouped.sort((a, b) => b.best - a.best);
        }
        return { sections: grouped, flat: grouped.flatMap((section) => section.items) };
    }, [commands, query]);

    const activeIndex = Math.min(active, Math.max(results.flat.length - 1, 0));
    const activeCommand = results.flat[activeIndex];

    useEffect(() => {
        if (!activeCommand) {
            return;
        }
        listRef.current
            ?.querySelector<HTMLElement>(`[data-command="${CSS.escape(activeCommand.id)}"]`)
            ?.scrollIntoView({ block: 'nearest' });
    }, [activeCommand]);

    function run(command: Command) {
        setOpen(false);
        command.run();
    }

    function onKeyDown(event: KeyboardEvent<HTMLInputElement>) {
        const count = results.flat.length;
        if (event.key === 'ArrowDown') {
            event.preventDefault();
            setActive(count === 0 ? 0 : (activeIndex + 1) % count);
        } else if (event.key === 'ArrowUp') {
            event.preventDefault();
            setActive(count === 0 ? 0 : (activeIndex - 1 + count) % count);
        } else if (event.key === 'Home' && event.ctrlKey) {
            setActive(0);
        } else if (event.key === 'End' && event.ctrlKey) {
            setActive(count - 1);
        } else if (event.key === 'Enter' && activeCommand) {
            event.preventDefault();
            run(activeCommand);
        }
    }

    const optionId = (command: Command) => `${listId}-${command.id}`;

    return (
        <dialog
            ref={dialogRef}
            aria-label="Command palette"
            onCancel={(event) => {
                event.preventDefault();
                setOpen(false);
            }}
            onKeyDown={(event) => trapTab(event, dialogRef.current)}
            onClick={(event) => event.target === event.currentTarget && setOpen(false)}
            className="ui-dialog ui-palette mx-auto mt-[12vh] mb-auto w-[min(640px,calc(100vw-1.5rem))] overflow-hidden rounded-xl border-0 bg-overlay p-0 text-fg shadow-overlay"
        >
            {open && (
                <div className="flex max-h-[min(560px,80dvh)] flex-col">
                    <div className="flex items-center gap-2.5 border-b border-line-muted px-4">
                        <Search size={16} strokeWidth={1.75} aria-hidden="true" className="shrink-0 text-fg-muted" />
                        <input
                            ref={inputRef}
                            role="combobox"
                            aria-expanded="true"
                            aria-controls={listId}
                            aria-autocomplete="list"
                            aria-activedescendant={activeCommand ? optionId(activeCommand) : undefined}
                            aria-label="Search pages, sites, servers and actions"
                            value={query}
                            onChange={(event) => {
                                setQuery(event.target.value);
                                setActive(0);
                            }}
                            onKeyDown={onKeyDown}
                            placeholder="Jump to a site, a server or an action…"
                            autoComplete="off"
                            autoCapitalize="none"
                            spellCheck={false}
                            className="h-12 min-w-0 flex-auto bg-transparent text-base outline-none sm:text-[15px]"
                        />
                        <kbd className="hidden rounded-sm border border-line px-1.5 font-sans text-[11px] text-fg-muted sm:inline">
                            esc
                        </kbd>
                    </div>

                    <div
                        ref={listRef}
                        id={listId}
                        role="listbox"
                        aria-label="Results"
                        className="min-h-0 flex-auto overflow-y-auto overscroll-contain p-1.5"
                    >
                        {results.flat.length === 0 ? (
                            <div className="flex flex-col items-center gap-2 px-4 py-8 text-center">
                                <OyenIcon name="face-curious" size={32} />
                                <p className="max-w-80 text-sm text-fg-muted [overflow-wrap:anywhere]">
                                    Oyen sniffed around but found nothing for “{query}”.
                                </p>
                            </div>
                        ) : (
                            results.sections.map((section) => (
                                <div
                                    key={section.group}
                                    role="group"
                                    aria-labelledby={`${listId}-${section.group}`}
                                    className="pb-1"
                                >
                                    <div
                                        id={`${listId}-${section.group}`}
                                        className="px-2.5 pt-2 pb-1 text-xs font-medium text-fg-muted"
                                    >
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
                                                onMouseMove={() =>
                                                    !selected && setActive(results.flat.indexOf(command))
                                                }
                                                onClick={() => run(command)}
                                                className={cn(
                                                    'relative flex min-h-9 cursor-pointer items-center gap-2.5 rounded-md px-2.5 py-1.5 pointer-coarse:min-h-11',
                                                    selected && 'bg-selected',
                                                )}
                                            >
                                                <Icon
                                                    name={command.icon}
                                                    size={16}
                                                    className={selected ? 'text-fg' : 'text-fg-muted'}
                                                />
                                                <span className="min-w-0 flex-auto truncate text-sm">
                                                    {command.label}
                                                </span>
                                                {command.hint && (
                                                    <span className="max-w-[40%] shrink-0 truncate text-xs text-fg-muted">
                                                        {command.hint}
                                                    </span>
                                                )}
                                                {selected && (
                                                    <CornerDownLeft
                                                        size={14}
                                                        aria-hidden="true"
                                                        className="shrink-0 text-fg-muted"
                                                    />
                                                )}
                                            </div>
                                        );
                                    })}
                                    {section.more > 0 && (
                                        <p className="px-2.5 py-1 text-xs text-fg-muted">
                                            {section.more} more. Type to narrow them down.
                                        </p>
                                    )}
                                </div>
                            ))
                        )}
                    </div>

                    <div className="flex flex-wrap items-center gap-x-4 gap-y-1 border-t border-line-muted bg-subtle px-4 py-2 text-xs text-fg-muted">
                        <span>
                            <kbd className={kbd}>↑↓</kbd> move
                        </span>
                        <span>
                            <kbd className={kbd}>↵</kbd> open
                        </span>
                        <span>
                            <kbd className={kbd}>esc</kbd> close
                        </span>
                        <span className="ml-auto" role="status">
                            {results.flat.length === 1 ? '1 result' : `${results.flat.length} results`}
                        </span>
                    </div>
                </div>
            )}
        </dialog>
    );
}

const kbd = 'mr-1 rounded-sm border border-line bg-canvas px-1 font-sans text-[11px] text-fg';
