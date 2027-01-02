import { ConfirmIdentity } from '@/components/ConfirmIdentity';
import { Tip } from '@/components/Tip';
import { CameFrom, ReturnLink } from '@/components/PageHeader';
import { Link, router, usePage } from '@inertiajs/react';
import { ChecksStopped } from '@/components/ChecksStopped';
import { DemoLine } from '@/components/DemoLine';
import { useCallback, useEffect, useState, type ContextType, type ReactNode } from 'react';

import { Help, Search } from '@/components/icons';

import { DeployDialog } from '@/components/deploy/DeployDialog';
import { AppSidebar } from '@/components/AppSidebar';
import { isMenuPage } from '@/components/navigation';
import { settingsPage, settingsPages } from '@/components/SettingsNav';
import { SettingsBackLink } from './SettingsLayout';
import { CommandPalette, openPalette } from '@/components/CommandPalette';
import { Logo } from '@/components/Logo';
import { ToastViewport } from '@/components/Toast';
import { useSidebarCollapsed } from '@/hooks/useSidebarCollapsed';
import { ShortcutSheet, setShortcutSheet, useShortcutsChoice } from '@/components/ShortcutSheet';
import { useHotkey, useHotkeysOn } from '@/hooks/useHotkeys';
import { usePermissions } from '@/hooks/usePermissions';
import { cn } from '@/lib/cn';
import { plural } from '@/lib/format';
import { isFirstVisit, markVisited, trackInputModality } from '@/lib/motion';
import { useMenuColours } from '@/components/MenuColours';
import { MobileNavigation } from '@/components/MobileNavigation';
import { ariaKeys, dispatchHotkey, setHotkeysOn } from '@/lib/hotkeys';
import { useFleetCounts } from '@/hooks/useFleetCounts';
import { useShortcutLabel } from '@/components/CommandPalette';
import { ServerPlace } from '@/components/server/ServerPlace';
import { SitePlace } from '@/components/SitePlace';
import { TopbarSlot, MobileBackSlot, MobileNameSlot } from '@/components/TopbarSlot';
import type { ServerDetail } from '@/types/models';
import type { DeploymentShowPageProps, ServerShowPageProps, SiteShowPageProps } from '@/types/pages';
import { loadsSearchIndex } from '@/lib/searchIndex';
import { useShownTeam } from '@/lib/shownTeam';
import type { Tone } from '@/lib/status';
import { follow, pageOf, savedTrail, saveTrail, type Trail } from '@/lib/trail';

/** Pages of the menu that a site or a deploy sends you to for one step. */
const HELPERS = ['/notifications'];

const DESKTOP = '(min-width: 1024px)';

trackInputModality();

/**
 * The page's wrapper: fades in on a page change. On the page's first visit
 * since the app loaded it also carries data-intro, which lets its charts
 * draw in and its cells fade in; later visits show them as they are.
 */
function PageFrame({ component, children }: { component: string; children: ReactNode }) {
    const [intro] = useState(() => isFirstVisit(component));
    useEffect(() => markVisited(component), [component]);
    return (
        <div data-intro={intro ? '' : undefined} className="ui-page flex min-w-0 flex-col gap-3.5">
            {children}
        </div>
    );
}

export default function AppLayout({ children }: { children: ReactNode }) {
    const [crumbSlot, setCrumbSlot] = useState<HTMLElement | null>(null);
    const { url, component, props } = usePage();
    const { auth, team, fleet, panel_updating, demo } = props;
    useShownTeam(team?.id);
    /** A place has a menu of its own. The main menu is a rail beside it, whatever this person chose elsewhere. */
    const server = component === 'Servers/Show' ? (props as unknown as ServerShowPageProps) : null;
    const site = component === 'Sites/Show' ? (props as unknown as SiteShowPageProps) : null;
    const deploy = component === 'Deployments/Show' ? (props as unknown as DeploymentShowPageProps) : null;
    const ofSite = (site ?? deploy)?.site;
    const place = Boolean(server?.tab || (ofSite && !ofSite.removing));
    const workspace = auth?.user && team ? `${auth.user.id}:${team.id}` : null;
    const title = usePageTitle();
    const [settingsOrigin, setSettingsOrigin] = useState<ContextType<typeof SettingsBackLink>>(null);
    const [trail, setTrail] = useState<Trail | null>(() => savedTrail(workspace));
    useEffect(() => saveTrail(trail), [trail]);
    // After signing out nothing of it stays.
    useEffect(() => () => saveTrail(null), []);
    const [task, setTask] = useState<{ href: string; label: string; scroll: number; to: string } | null>(null);
    const path = url.split(/[?#]/)[0];
    useEffect(
        () =>
            router.on('start', ({ detail: { visit } }) => {
                if (visit.method !== 'get' || visit.url.pathname === location.pathname) return;
                const { pathname, search, hash } = location;
                if (settingsPage(visit.url.pathname) && !settingsPage(pathname)) {
                    setSettingsOrigin({
                        href: pathname + search + hash,
                        label: title || 'previous page',
                        scroll: window.scrollY,
                        workspace,
                    });
                }
                setTask(
                    HELPERS.includes(visit.url.pathname) && /^\/(sites|deployments)\/./.test(pathname)
                        ? {
                              href: pathname + search + hash,
                              label: title || 'previous page',
                              scroll: window.scrollY,
                              to: visit.url.pathname,
                          }
                        : null,
                );
                const here = { href: pathname + search + hash, label: title || 'Overview', scroll: window.scrollY };
                setTrail((before) => follow(before, here, visit.url.pathname, workspace, isMenuPage));
            }),
        [title, workspace],
    );
    const [collapsed, setCollapsed] = useSidebarCollapsed();
    const rail = collapsed || place;
    const cameFrom =
        trail?.workspace === workspace && pageOf(trail.to) === pageOf(path) ? (trail.stops.at(-1) ?? null) : null;
    const [backSlot, setBackSlot] = useState<HTMLElement | null>(null);
    const [nameSlot, setNameSlot] = useState<HTMLElement | null>(null);
    const toggleRail = useCallback(() => {
        if (window.matchMedia(DESKTOP).matches && !place) setCollapsed(!collapsed);
    }, [collapsed, setCollapsed, place]);
    useHotkey('[', toggleRail, { description: 'Fold the sidebar', group: 'General', enabled: !place });
    useEffect(() => {
        function shortcut(event: KeyboardEvent) {
            if (
                event.defaultPrevented ||
                event.isComposing ||
                event.altKey ||
                event.shiftKey ||
                !(event.metaKey || event.ctrlKey) ||
                event.key.toLowerCase() !== 'b' ||
                !window.matchMedia(DESKTOP).matches ||
                document.querySelector('dialog[open]') ||
                (event.target instanceof HTMLElement && event.target.closest('input,textarea,[contenteditable]'))
            )
                return;
            event.preventDefault();
            if (!event.repeat) toggleRail();
        }
        window.addEventListener('keydown', shortcut);
        return () => window.removeEventListener('keydown', shortcut);
    }, [toggleRail]);
    useGlobalHotkeys();
    const menu = useMenuColours();

    return (
        <TopbarSlot.Provider value={crumbSlot}>
            <div className="app-height bg-canvas lg:flex">
                <a
                    href="#main"
                    className="fixed top-2 left-2 z-50 flex -translate-y-24 items-center rounded-md bg-overlay px-3 py-2 text-sm font-medium shadow-overlay focus:translate-y-0"
                >
                    Skip to content
                </a>

                {/* Desktop sidebar */}
                <aside
                    aria-label="Sidebar"
                    {...menu.props}
                    className={cn(
                        // Pinned to the viewport at full height: the rule runs top to bottom and the
                        // account menu stays at the bottom while the page scrolls.
                        'sticky top-0 z-20 hidden h-screen supports-[height:100dvh]:h-dvh shrink-0 self-start overflow-y-auto overscroll-contain border-r border-line bg-menu lg:block',
                        rail ? 'w-[52px]' : 'w-[232px]',
                        menu.own && 'own-colours',
                    )}
                >
                    <AppSidebar rail={rail} onToggleRail={place ? undefined : () => setCollapsed(!collapsed)} />
                </aside>
                {place && server && <ServerPlace page={server} back={cameFrom} />}
                {place && ofSite && <SitePlace site={ofSite} tab={site?.tab ?? null} back={cameFrom} />}

                <div className="flex min-w-0 flex-1 flex-col">
                    <TopBar slotRef={setCrumbSlot} />
                    <MobileBar
                        title={component === 'Overview' ? '' : title}
                        slotRef={setBackSlot}
                        nameRef={setNameSlot}
                    />
                    <div id="connection-notice" className="px-3 empty:hidden" />
                    {demo && <DemoLine />}
                    {panel_updating && path !== '/settings/about' && (
                        <p
                            role="status"
                            className="border-b border-info-line bg-info-muted px-3.5 py-2 text-[12.5px] text-fg sm:px-6"
                        >
                            <b className="font-semibold">Sokmo is updating.</b> New deploys and setups wait until it is
                            done. Your apps keep running.
                        </p>
                    )}
                    {fleet?.checks_stopped && <ChecksStopped since={fleet.checks_stopped.since} />}
                    <main
                        id="main"
                        tabIndex={-1}
                        className="relative mx-auto flex w-full max-w-[1408px] flex-col gap-3.5 px-3.5 pt-4 max-lg:pb-[var(--page-bottom)] outline-none sm:px-6 sm:pt-[22px] lg:pb-12"
                    >
                        <MobileBackSlot.Provider value={backSlot}>
                            <MobileNameSlot.Provider value={nameSlot}>
                                <PageFrame key={`${workspace}-${component}`} component={component}>
                                    <CameFrom.Provider value={cameFrom}>
                                        <SettingsBackLink.Provider
                                            value={settingsOrigin?.workspace === workspace ? settingsOrigin : null}
                                        >
                                            <ReturnLink.Provider value={task?.to === path ? task : null}>
                                                {children}
                                            </ReturnLink.Provider>
                                        </SettingsBackLink.Provider>
                                    </CameFrom.Provider>
                                </PageFrame>
                            </MobileNameSlot.Provider>
                        </MobileBackSlot.Provider>
                    </main>
                </div>

                <MobileNavigation />
                <ToastViewport key={`toast-${workspace}`} />
                {workspace && <CommandPalette key={workspace} />}
                {workspace && <DeployDialog key={`deploy-${workspace}`} />}
                <ShortcutSheet />
                <ConfirmIdentity />
            </div>
        </TopbarSlot.Provider>
    );
}

/** The keys that work on every page: `?` and G-then-X. */
function useGlobalHotkeys() {
    const { manage } = usePermissions();
    const [shortcuts] = useShortcutsChoice();
    useEffect(() => setHotkeysOn(shortcuts === 'on'), [shortcuts]);
    useEffect(() => {
        window.addEventListener('keydown', dispatchHotkey);
        // Live loops (spinning and pulsing glyphs) pause while the tab is hidden.
        const onVisibility = () => document.documentElement.toggleAttribute('data-hidden', document.hidden);
        document.addEventListener('visibilitychange', onVisibility);
        return () => {
            window.removeEventListener('keydown', dispatchHotkey);
            document.removeEventListener('visibilitychange', onVisibility);
        };
    }, []);

    useHotkey('?', () => setShortcutSheet(true), { description: 'Show these shortcuts', group: 'General' });
    useHotkey('g o', () => router.visit('/'), { description: 'Overview', group: 'Go to' });
    useHotkey('g s', () => router.visit('/sites'), { description: 'Sites', group: 'Go to' });
    useHotkey('g v', () => router.visit('/servers'), { description: 'Servers', group: 'Go to' });
    useHotkey('g p', () => router.visit('/deployments'), { description: 'Deployments', group: 'Go to' });
    useHotkey('g b', () => router.visit('/storage'), { description: 'Storage', group: 'Go to' });
    useHotkey('g h', () => router.visit('/github'), { description: 'GitHub', group: 'Go to', enabled: manage });
    useHotkey('g a', () => router.visit('/agents'), { description: 'AI clients', group: 'Go to' });
    useHotkey('g d', () => router.visit('/audit'), { description: 'Diary', group: 'Go to' });
    useHotkey('g ,', () => router.visit(settingsPages[0].href), {
        description: 'Settings',
        group: 'Go to',
    });
}

const pageTitles: Record<string, string> = {
    Overview: 'Overview',
    'Servers/Index': 'Servers',
    'Servers/Security': 'Security',
    'Projects/Index': 'Projects',
    'Projects/Show': 'Projects',
    'Servers/Create': 'Add a server',
    'Servers/CreateDroplet': 'Add a server',
    'Sites/Index': 'Sites',
    'Sites/Create': 'Create a site',
    'Sites/Protection': 'Protection',
    'Deployments/Index': 'Deployments',
    'Backups/Index': 'Backups',
    'Connections/Index': 'Connections',
    'Storage/Index': 'Storage',
    'GitHub/Show': 'GitHub',
    'Agents/Index': 'AI clients',
    'Audit/Index': 'Diary',
    'Notifications/Index': 'Notifications',
    'StatusPages/Index': 'Status pages',
    'StatusPages/Create': 'New status page',
};

/** The current page's name for the phone top bar: a site's name, a server's name, or the page. */
function usePageTitle(): string {
    const page = usePage();
    const props = page.props as Record<string, unknown>;
    const site = props.site as { name?: string } | undefined;
    const server = props.server as ServerDetail | undefined;
    const statusPage = props.page as { name?: string } | undefined;
    const deployment = props.deployment as { sha?: string } | undefined;
    if (page.component === 'Deployments/Show' && deployment?.sha) {
        return `Deploy ${deployment.sha.slice(0, 7)}`;
    }
    if (page.component === 'Sites/Environment') {
        return 'Environment';
    }
    if (page.component === 'Projects/Show') {
        return (props.project as { name: string }).name;
    }
    if (statusPage?.name && page.component === 'StatusPages/Show') {
        return statusPage.name;
    }
    if (statusPage?.name && page.component === 'StatusPages/Edit') {
        return `Edit ${statusPage.name}`;
    }
    if (site?.name && page.component.startsWith('Sites/')) {
        return site.name;
    }
    if (server?.name && page.component === 'Servers/Show') {
        if (
            server.status === 'waiting' &&
            (server.found?.asks ||
                (server.connection &&
                    !server.droplet &&
                    (!server.connection.reported || server.connection.failures.length)))
        )
            return 'Connect your server';
        return server.name;
    }
    return settingsPage(page.url)?.label ?? pageTitles[page.component] ?? '';
}

function MobileBar({
    title,
    slotRef,
    nameRef,
}: {
    title: string;
    slotRef: (node: HTMLElement | null) => void;
    nameRef: (node: HTMLElement | null) => void;
}) {
    return (
        <header className="mobile-header sticky top-0 z-30 flex items-center gap-1 border-b border-line bg-(--s-topbar) px-2 backdrop-blur-md sm:px-4 lg:hidden">
            <div ref={slotRef} className="flex shrink-0 empty:hidden" />
            {title ? (
                <p
                    title={title}
                    className={cn(
                        'min-w-0 px-1.5 font-semibold tracking-tight text-fg',
                        title.length > 22
                            ? 'line-clamp-2 text-[13.5px] leading-[18px] [overflow-wrap:anywhere]'
                            : 'truncate text-base',
                    )}
                >
                    {title}
                </p>
            ) : (
                <Link href="/" className="flex h-11 items-center px-1.5" aria-label="Sokmo, overview">
                    <Logo />
                </Link>
            )}
            <div ref={nameRef} className="flex shrink-0 empty:hidden" />
            <button
                type="button"
                {...loadsSearchIndex}
                onClick={() => openPalette()}
                aria-label="Search"
                aria-keyshortcuts="Meta+K Control+K"
                className="ml-auto grid size-11 shrink-0 place-items-center rounded-md text-fg-2"
            >
                <Search size={20} aria-hidden="true" />
            </button>
        </header>
    );
}

const scopeLook: Record<Tone, { dot: string; ring: string; word: (n: ReturnType<typeof useFleetCounts>) => string }> = {
    ok: {
        dot: 'bg-success-fg',
        ring: 'shadow-[0_0_0_3px_var(--color-success-muted)]',
        word: (f) => (f.known && f.sites === 0 ? 'no sites yet' : 'all up'),
    },
    info: {
        dot: 'bg-info-fg',
        ring: 'shadow-[0_0_0_3px_var(--color-info-muted)]',
        word: (f) => `${f.deploying} deploying`,
    },
    warn: {
        dot: 'bg-attention-fg',
        ring: 'shadow-[0_0_0_3px_var(--color-attention-muted)]',
        word: () => 'rolled back',
    },
    bad: {
        dot: 'bg-danger-fg',
        ring: 'shadow-[0_0_0_3px_var(--color-danger-muted)]',
        word: (f) =>
            f.down > 0
                ? `${f.down} down`
                : f.serversFailed > 0
                  ? `${plural(f.serversFailed, 'server')} failed`
                  : 'failing',
    },
    done: { dot: 'bg-done-emphasis', ring: '', word: () => 'all up' },
    neutral: { dot: 'bg-fg-subtle', ring: '', word: () => 'waiting' },
};

/**
 * Desktop only: the breadcrumb (the page portals it in), search, the scope
 * pill (the team and the fleet's state) and help.
 */
function TopBar({ slotRef }: { slotRef: (element: HTMLElement | null) => void }) {
    const shortcut = useShortcutLabel();
    useHotkeysOn();
    const page = usePage();
    // The overview says all of this itself.
    const team = page.component === 'Overview' ? null : (page.props.team ?? null);
    const fleet = useFleetCounts();
    const look = scopeLook[fleet.tone] ?? scopeLook.ok;
    const state = look.word(fleet);
    return (
        <header className="sticky top-0 z-30 hidden h-[52px] items-center gap-2.5 border-b border-line bg-(--s-topbar) px-6 backdrop-blur-md lg:flex">
            <div className="flex min-w-0 flex-1 items-center gap-2 text-[13px] text-fg-muted">
                <div ref={slotRef} className="min-w-0 empty:hidden" />
            </div>
            <button
                type="button"
                {...loadsSearchIndex}
                onClick={() => openPalette()}
                aria-keyshortcuts="Meta+K Control+K"
                className="ui-press flex h-8 w-[300px] shrink items-center gap-2 rounded-md border border-line bg-panel pr-1.5 pl-2.5 text-[12.5px] text-fg-muted hover:border-line-strong xl:w-[300px]"
            >
                <Search size={16} aria-hidden="true" className="text-fg-2" />
                <span className="trim-text truncate py-1">Search sites, servers, deploys…</span>
                {shortcut && (
                    <kbd className="ml-auto rounded-sm border border-line-strong/60 bg-subtle px-[5px] py-0.5 font-mono text-[10.5px] text-fg-muted">
                        {shortcut}
                    </kbd>
                )}
            </button>
            {team && (
                <Link
                    href="/"
                    className="tap-compact inline-flex h-8 max-w-[220px] items-center gap-[7px] rounded-md border border-accent-line bg-accent-muted px-2.5 text-[12px] whitespace-nowrap text-fg transition-colors duration-[120ms] hover:border-accent-fg"
                    aria-label={`${team.name}: ${state}. Open the overview`}
                >
                    <span aria-hidden="true" className={cn('size-1.5 shrink-0 rounded-full', look.dot, look.ring)} />
                    <span className="trim-text truncate py-1">{team.name}</span>
                    <span className="trim-text nums text-[11.5px] text-fg-muted">{state}</span>
                </Link>
            )}
            <Tip text="Keyboard shortcuts and help">
                <button
                    type="button"
                    onClick={() => setShortcutSheet(true)}
                    aria-label="Keyboard shortcuts and help"
                    aria-keyshortcuts={ariaKeys('?')}
                    className="touch-label ui-press grid size-8 place-items-center rounded-md border border-line bg-panel text-fg-2 hover:border-line-strong hover:text-fg"
                >
                    <Help size={16} aria-hidden="true" />
                    <span className="touch-only">Shortcuts and help</span>
                </button>
            </Tip>
        </header>
    );
}
