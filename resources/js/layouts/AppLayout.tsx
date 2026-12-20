import { ListOrigin } from '@/components/PageHeader';
import { Link, router, usePage } from '@inertiajs/react';
import { useCallback, useEffect, useRef, useState, type ContextType, type ReactNode, type RefObject } from 'react';

import { Help, Menu, Search } from '@/components/icons';

import { DeployDialog } from '@/components/deploy/DeployDialog';
import { AppSidebar } from '@/components/AppSidebar';
import { settingsPage, settingsPages } from '@/components/SettingsNav';
import { SettingsBackLink } from './SettingsLayout';
import { CommandPalette, openPalette } from '@/components/CommandPalette';
import { Logo } from '@/components/Logo';
import { ToastViewport } from '@/components/Toast';
import { useSidebarCollapsed } from '@/hooks/useSidebarCollapsed';
import { ShortcutSheet, setShortcutSheet } from '@/components/ShortcutSheet';
import { useHotkey } from '@/hooks/useHotkeys';
import { cn } from '@/lib/cn';
import { isFirstVisit, markVisited, trackInputModality } from '@/lib/motion';
import { trapTab } from '@/lib/focus';
import { dispatchHotkey } from '@/lib/hotkeys';
import { useFleetCounts } from '@/hooks/useFleetCounts';
import { useShortcutLabel } from '@/components/CommandPalette';
import { TopbarSlot } from '@/components/TopbarSlot';
import { Icon } from '@/components/Icon';
import type { IconName, Tone } from '@/lib/status';

const DESKTOP = '(min-width: 1024px)';

/**
 * The panel's frame, as direction E. From 1024px: a sidebar on the left that
 * folds to an icon rail (button or `[`, remembered per browser), and a top
 * bar with the breadcrumb, search (⌘K), the scope pill and help. Below that:
 * a compact bar (menu, logo, search) and a row of section tabs. Then the
 * page (a quick fade between pages), toasts and Cmd/Ctrl+K.
 */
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
    const {
        url,
        component,
        props: { auth, team },
    } = usePage();
    const workspace = auth?.user && team ? `${auth.user.id}:${team.id}` : null;
    const title = usePageTitle();
    const [settingsOrigin, setSettingsOrigin] = useState<ContextType<typeof SettingsBackLink>>(null);
    const [origin, setOrigin] = useState<ContextType<typeof ListOrigin>>(null);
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
                if (
                    (pathname === '/sites' || pathname === '/servers') &&
                    visit.url.pathname.startsWith(pathname + '/')
                ) {
                    setOrigin({
                        path: pathname,
                        href: pathname + search,
                        scroll: window.scrollY,
                        destination: visit.url.pathname,
                        workspace,
                    });
                } else setOrigin(null);
            }),
        [title, workspace],
    );
    const [collapsed, setCollapsed] = useSidebarCollapsed();
    const [drawerOpen, setDrawerOpen] = useState(false);
    const menuButton = useRef<HTMLButtonElement>(null);
    // Focus goes back to the Menu button by hand: Safari doesn't focus a
    // clicked button, so the dialog's own restore would land on <body>.
    const closeDrawer = useCallback(() => setDrawerOpen(false), []);
    const wasOpen = useRef(false);
    useEffect(() => {
        if (wasOpen.current && !drawerOpen) {
            menuButton.current?.focus({ preventScroll: true });
        }
        wasOpen.current = drawerOpen;
    }, [drawerOpen]);

    const toggleRail = useCallback(() => {
        if (window.matchMedia(DESKTOP).matches) setCollapsed(!collapsed);
    }, [collapsed, setCollapsed]);
    useHotkey('[', toggleRail, { description: 'Fold the sidebar', group: 'General' });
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

    return (
        <TopbarSlot.Provider value={crumbSlot}>
            <div className="min-h-dvh bg-canvas lg:flex">
                <a
                    href="#main"
                    className="fixed top-2 left-2 z-50 -translate-y-24 rounded-md bg-overlay px-3 py-2 text-sm font-medium shadow-overlay focus:translate-y-0"
                >
                    Skip to content
                </a>

                {/* Desktop sidebar */}
                <aside
                    aria-label="Sidebar"
                    className={cn(
                        // Pinned to the viewport at full height: the rule runs top to bottom and the
                        // account menu stays at the bottom while the page scrolls.
                        'sticky top-0 z-20 hidden h-dvh shrink-0 self-start overflow-y-auto overscroll-contain border-r border-line bg-sunken lg:block',
                        collapsed ? 'w-[52px]' : 'w-[232px]',
                    )}
                >
                    <AppSidebar variant="sidebar" rail={collapsed} onToggleRail={() => setCollapsed(!collapsed)} />
                </aside>

                <div className="flex min-w-0 flex-1 flex-col">
                    <TopBar slotRef={setCrumbSlot} title={title} />
                    <MobileBar title={title} />
                    <MobileTabs drawerOpen={drawerOpen} onOpen={() => setDrawerOpen(true)} menuButton={menuButton} />

                    <div id="connection-notice" className="px-3 empty:hidden" />
                    <main
                        id="main"
                        tabIndex={-1}
                        className="relative mx-auto flex w-full max-w-[1408px] flex-col gap-3.5 px-3.5 pt-4 pb-20 outline-none sm:px-6 sm:pt-[22px] lg:pb-12"
                    >
                        <PageFrame key={`${workspace}-${component}`} component={component}>
                            <ListOrigin.Provider
                                value={origin?.workspace === workspace && origin.destination === path ? origin : null}
                            >
                                <SettingsBackLink.Provider
                                    value={settingsOrigin?.workspace === workspace ? settingsOrigin : null}
                                >
                                    {children}
                                </SettingsBackLink.Provider>
                            </ListOrigin.Provider>
                        </PageFrame>
                    </main>
                </div>

                <Drawer open={drawerOpen} onClose={closeDrawer} />
                <ToastViewport key={`toast-${workspace}`} />
                {workspace && <CommandPalette key={workspace} />}
                {workspace && <DeployDialog key={`deploy-${workspace}`} />}
                <ShortcutSheet />
            </div>
        </TopbarSlot.Provider>
    );
}

/** The keys that work on every page: `?` and G-then-X. */
function useGlobalHotkeys() {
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
    useHotkey('g a', () => router.visit('/agents'), { description: 'Agents', group: 'Go to' });
    useHotkey('g d', () => router.visit('/audit'), { description: 'Diary', group: 'Go to' });
    useHotkey('g ,', () => router.visit(settingsPages[0].href), {
        description: 'Settings',
        group: 'Go to',
    });
}

const pageTitles: Record<string, string> = {
    Overview: 'Overview',
    'Servers/Index': 'Servers',
    'Servers/Create': 'Add a server',
    'Sites/Index': 'Sites',
    'Sites/Create': 'Create a site',
    'Audit/Index': 'Diary',
};

/** The current page's name for the phone top bar: a site's domain, a server's name, or the page. */
function usePageTitle(): string {
    const page = usePage();
    const props = page.props as Record<string, unknown>;
    const site = props.site as { domain?: string } | undefined;
    const server = props.server as { name?: string } | undefined;
    const deployment = props.deployment as { sha?: string } | undefined;
    if (page.component === 'Deployments/Show' && deployment?.sha) {
        return `Deploy ${deployment.sha.slice(0, 7)}`;
    }
    if (page.component === 'Sites/Environment') {
        return 'Environment';
    }
    if (site?.domain && page.component.startsWith('Sites/')) {
        return site.domain;
    }
    if (server?.name && page.component === 'Servers/Show') {
        return server.name;
    }
    return settingsPage(page.url)?.label ?? pageTitles[page.component] ?? '';
}

function MobileBar({ title }: { title: string }) {
    return (
        <header className="sticky top-0 z-30 flex h-[52px] items-center gap-1 border-b border-line bg-(--s-topbar) px-2 backdrop-blur-md sm:px-4 lg:hidden">
            <Link
                href="/"
                className="flex h-10 shrink-0 items-center gap-2 rounded-md px-1.5"
                aria-label="Sokmo, overview"
            >
                <Logo wordmark={!title} />
            </Link>
            {title && (
                <p className="min-w-0 flex-1 truncate text-center text-[13px] font-medium text-fg" aria-hidden="true">
                    {title}
                </p>
            )}
            <button
                type="button"
                onClick={() => openPalette()}
                aria-label="Search"
                aria-keyshortcuts="Meta+K Control+K"
                className="ml-auto grid size-9 place-items-center rounded-md border border-line bg-panel text-fg-muted hover:border-line-strong hover:text-fg"
            >
                <Search size={16} aria-hidden="true" />
            </button>
        </header>
    );
}

/**
 * The navigation as a modal drawer from the left. A native <dialog> makes the
 * page behind it inert and handles Escape; Tab wraps inside it. It closes on
 * any visit, on a click on the dimmed page, and when the window grows into
 * the desktop layout. Closing hands focus back to the Menu button.
 */
function Drawer({ open, onClose }: { open: boolean; onClose: () => void }) {
    const ref = useRef<HTMLDialogElement>(null);

    useEffect(() => {
        const dialog = ref.current;
        if (!dialog) {
            return;
        }
        if (open && !dialog.open) {
            dialog.showModal();
            // Start on Close rather than the first link, so opening the menu
            // doesn't land on (and prefetch) a page by accident.
            dialog.querySelector<HTMLElement>('[data-autofocus]')?.focus();
        } else if (!open && dialog.open) {
            dialog.close();
        }
    }, [open]);

    useEffect(() => router.on('start', () => onClose()), [onClose]);

    useEffect(() => {
        const media = window.matchMedia(DESKTOP);
        const onChange = () => media.matches && onClose();
        media.addEventListener('change', onChange);
        return () => media.removeEventListener('change', onChange);
    }, [onClose]);

    return (
        <dialog
            ref={ref}
            aria-label="Menu"
            className="ui-drawer bg-sunken text-fg shadow-overlay"
            onClose={onClose}
            onKeyDown={(event) => trapTab(event, ref.current)}
            onClick={(event) => {
                // The dialog box itself is only hit outside the panel: the dimmed page.
                if (event.target === ref.current) {
                    onClose();
                }
            }}
        >
            <div className="h-full overflow-hidden border-r border-line">
                <AppSidebar variant="drawer" onClose={onClose} />
            </div>
        </dialog>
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
            f.down > 0 ? `${f.down} down` : f.serversFailed > 0 ? `${f.serversFailed} server failed` : 'failing',
    },
    done: { dot: 'bg-done-emphasis', ring: '', word: () => 'all up' },
    neutral: { dot: 'bg-fg-subtle', ring: '', word: () => 'waiting' },
};

/**
 * Desktop only: the breadcrumb (the page portals it in), search, the scope
 * pill (the team and the fleet's state) and help.
 */
function TopBar({ slotRef, title }: { slotRef: (element: HTMLElement | null) => void; title: string }) {
    const shortcut = useShortcutLabel();
    const page = usePage();
    const team = page.props.team ?? null;
    const fleet = useFleetCounts();
    const look = scopeLook[fleet.tone] ?? scopeLook.ok;
    const state = look.word(fleet);
    return (
        <header className="sticky top-0 z-30 hidden h-[52px] items-center gap-2.5 border-b border-line bg-(--s-topbar) px-6 backdrop-blur-md lg:flex">
            <div className="flex min-w-0 flex-1 items-center gap-2 text-[13px] text-fg-muted">
                <div ref={slotRef} className="min-w-0 empty:hidden" />
                <b className="truncate font-medium text-fg [div:not(:empty)+&]:hidden">{title}</b>
            </div>
            <button
                type="button"
                onClick={() => openPalette()}
                aria-keyshortcuts="Meta+K Control+K"
                className="ui-press flex h-8 w-[300px] shrink items-center gap-2 rounded-md border border-line bg-panel pr-1.5 pl-2.5 text-[12.5px] text-fg-muted hover:border-line-strong xl:w-[300px]"
            >
                <Search size={16} aria-hidden="true" className="text-fg-2" />
                <span className="truncate">Search sites, servers, deploys…</span>
                {shortcut && (
                    <kbd className="ml-auto rounded-[4px] border border-line-strong/60 bg-subtle px-[5px] py-0.5 font-mono text-[10.5px] text-fg-muted">
                        {shortcut}
                    </kbd>
                )}
            </button>
            {team && (
                <Link
                    href="/"
                    className="inline-flex h-8 max-w-[220px] items-center gap-[7px] rounded-md border border-accent-line bg-accent-muted px-2.5 text-[12px] whitespace-nowrap text-fg transition-colors duration-[120ms] hover:border-accent-fg"
                    aria-label={`${team.name}: ${state}. Open the overview`}
                >
                    <span aria-hidden="true" className={cn('size-1.5 shrink-0 rounded-full', look.dot, look.ring)} />
                    <span className="truncate">{team.name}</span>
                    <span className="num text-[11px] text-fg-muted">{state}</span>
                </Link>
            )}
            <button
                type="button"
                onClick={() => setShortcutSheet(true)}
                aria-label="Keyboard shortcuts and help"
                aria-keyshortcuts="?"
                className="ui-press grid size-8 place-items-center rounded-md border border-line bg-panel text-fg-2 hover:border-line-strong hover:text-fg"
            >
                <Help size={16} aria-hidden="true" />
            </button>
        </header>
    );
}

const tabs: Array<{ label: string; href: string; icon: IconName; match: string[] }> = [
    { label: 'Overview', href: '/', icon: 'overview', match: [] },
    { label: 'Sites', href: '/sites', icon: 'site', match: ['/sites'] },
    { label: 'Servers', href: '/servers', icon: 'server', match: ['/servers'] },
    { label: 'Deploys', href: '/audit?q=deploy', icon: 'deploy', match: ['/deployments'] },
];

function MobileTabs({
    drawerOpen,
    onOpen,
    menuButton,
}: {
    drawerOpen: boolean;
    onOpen: () => void;
    menuButton: RefObject<HTMLButtonElement | null>;
}) {
    const page = usePage();
    const [path, query = ''] = page.url.split('?');
    const deploysFilter = path === '/audit' && new URLSearchParams(query).get('q') === 'deploy';
    return (
        <nav aria-label="Sections" className="grid grid-cols-5 border-b border-line px-1 py-1 lg:hidden">
            {tabs.map((tab) => {
                let current =
                    tab.href === '/'
                        ? path === '/'
                        : tab.match.some((prefix) => path === prefix || path.startsWith(`${prefix}/`));
                if (tab.label === 'Deploys') current = current || deploysFilter;

                return (
                    <Link
                        key={tab.label}
                        href={tab.href}
                        aria-current={current ? 'page' : undefined}
                        className={cn(
                            'flex min-h-11 flex-col items-center justify-center gap-1 rounded-md text-[11px] sm:flex-row sm:text-ui transition-colors duration-[120ms]',
                            current ? 'bg-accent-muted text-fg' : 'text-fg-2 hover:bg-hover hover:text-fg',
                        )}
                    >
                        <Icon name={tab.icon} size={16} className={current ? 'text-accent-fg' : 'text-fg-2'} />
                        {tab.label}
                    </Link>
                );
            })}
            <button
                ref={menuButton}
                type="button"
                onClick={onOpen}
                aria-haspopup="dialog"
                aria-expanded={drawerOpen}
                className={cn(
                    'flex min-h-11 flex-col items-center justify-center gap-1 rounded-md text-[11px] sm:flex-row sm:text-ui',
                    path.startsWith('/settings') || path === '/agents' || (path === '/audit' && !deploysFilter)
                        ? 'bg-accent-muted text-fg'
                        : 'text-fg-2 hover:bg-hover',
                )}
            >
                <Menu size={16} />
                More
            </button>
        </nav>
    );
}
