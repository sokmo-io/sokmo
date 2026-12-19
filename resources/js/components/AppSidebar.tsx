import { Link, usePage } from '@inertiajs/react';
import { useCallback, useEffect, useState, type FocusEvent, type PointerEvent } from 'react';

import { LogOut as LogOutIcon, Monitor, Moon, PanelLeftClose, PanelLeftOpen, Search, Sun, X } from 'lucide-react';

import { useTheme, type ThemeChoice } from '@/hooks/useTheme';
import { cn } from '@/lib/cn';
import { initials, plural } from '@/lib/format';
import type { IconName } from '@/lib/oyen';

import { openPalette, useShortcutLabel } from './CommandPalette';
import { Icon } from './Icon';
import { OyenHead } from './OyenHead';
import { settingsPages } from './SettingsNav';
import { Spinner } from './Spinner';
import { TeamSwitcher } from './TeamSwitcher';

/*
 * The panel's navigation, quiet as Linear's: Oyen's small head and the
 * wordmark, the team, search and the grouped links with line icons. Drawn full width in the desktop sidebar and the phone
 * drawer, and as an icon rail when the desktop sidebar is collapsed.
 */

type Hint = 'sites' | 'servers';

interface NavLink {
    label: string;
    href: string;
    icon: IconName;
    /** URL prefixes that mark this link as the current page. */
    match: string[];
    /** Skip hover prefetch: settings pages make a one-time form state on every load. */
    noPrefetch?: boolean;
    /** Which status hint this link carries. */
    hint?: Hint;
}

interface NavGroup {
    label: string | null;
    links: NavLink[];
}

// Deployments and databases have no list pages yet: deployments open from a
// site, so /deployments/* lights up Sites. Add them here when the pages land.
const groups: NavGroup[] = [
    { label: null, links: [{ label: 'Overview', href: '/', icon: 'home', match: [] }] },
    {
        label: 'Infrastructure',
        links: [
            { label: 'Servers', href: '/servers', icon: 'server', match: ['/servers'], hint: 'servers' },
            { label: 'Sites', href: '/sites', icon: 'site', match: ['/sites', '/deployments'], hint: 'sites' },
        ],
    },
    {
        label: 'Activity',
        links: [
            { label: 'Agents', href: '/agents', icon: 'agent', match: ['/agents'] },
            { label: 'Diary', href: '/audit', icon: 'history', match: ['/audit'] },
        ],
    },
    {
        label: 'Settings',
        links: settingsPages.map((page) => ({
            label: page.label,
            href: page.href,
            icon: page.icon,
            match: [page.href],
            noPrefetch: true,
        })),
    },
];

function isCurrent(link: NavLink, path: string): boolean {
    if (link.href === '/') {
        return path === '/';
    }
    return link.match.some((prefix) => path === prefix || path.startsWith(`${prefix}/`));
}

interface StatusHint {
    tone: 'bad' | 'warn';
    /** Short text for the pill, e.g. "1 down". */
    short: string;
    /** Spoken after the link name. */
    spoken: string;
}

/** Red when something is broken, yellow when something is moving. Quiet when all is well. */
function useHints(): Record<Hint, StatusHint | null> {
    const { palette, oyen } = usePage().props;
    const sites = palette?.sites ?? [];
    const servers = palette?.servers ?? [];

    const down = sites.filter((site) => site.status === 'down').length;
    const deploying = sites.filter((site) => site.status === 'deploying').length;
    const failed = servers.filter((server) => server.status === 'failed').length;
    const settingUp = servers.filter((server) => server.status === 'provisioning').length;

    let sitesHint: StatusHint | null = null;
    if (down > 0) {
        sitesHint = { tone: 'bad', short: `${down} down`, spoken: `${plural(down, 'site')} down` };
    } else if (!palette && oyen?.mood === 'shocked') {
        // No palette index: fall back to Oyen's mood, which turns shocked when a site fails.
        sitesHint = { tone: 'bad', short: 'down', spoken: 'a site is failing' };
    } else if (deploying > 0) {
        sitesHint = { tone: 'warn', short: 'shipping', spoken: `${plural(deploying, 'site')} deploying` };
    }

    let serversHint: StatusHint | null = null;
    if (failed > 0) {
        serversHint = {
            tone: 'bad',
            short: `${failed} failed`,
            spoken: `${plural(failed, 'server')} failed to set up`,
        };
    } else if (settingUp > 0) {
        serversHint = { tone: 'warn', short: 'setting up', spoken: `${plural(settingUp, 'server')} setting up` };
    }

    return { sites: sitesHint, servers: serversHint };
}

// ------------------------------------------------------------------ tooltip

interface Tip {
    label: string;
    top: number;
    left: number;
}

/**
 * One tooltip for the whole rail, drawn fixed so the rail's scroll area
 * can't clip it. Visual only: every rail control has its own accessible name.
 */
function useRailTip(enabled: boolean) {
    const [tip, setTip] = useState<Tip | null>(null);

    useEffect(() => {
        if (!enabled) {
            setTip(null);
            return;
        }
        const hide = () => setTip(null);
        window.addEventListener('scroll', hide, true);
        window.addEventListener('resize', hide);
        return () => {
            window.removeEventListener('scroll', hide, true);
            window.removeEventListener('resize', hide);
        };
    }, [enabled]);

    const bind = useCallback(
        (label: string) => {
            if (!enabled) {
                return {};
            }
            const show = (element: HTMLElement) => {
                const box = element.getBoundingClientRect();
                setTip({ label, top: box.top + box.height / 2, left: box.right + 8 });
            };
            return {
                onPointerEnter: (event: PointerEvent<HTMLElement>) => show(event.currentTarget),
                onPointerLeave: () => setTip(null),
                onFocus: (event: FocusEvent<HTMLElement>) => {
                    if (event.currentTarget.matches(':focus-visible')) {
                        show(event.currentTarget);
                    }
                },
                onBlur: () => setTip(null),
            };
        },
        [enabled],
    );

    const node = tip ? (
        <div
            aria-hidden="true"
            className="pointer-events-none fixed z-50 -translate-y-1/2 rounded-md bg-neutral-emphasis px-2 py-1 text-xs font-medium whitespace-nowrap text-fg-on-emphasis shadow-sm dark:bg-overlay dark:text-fg dark:shadow-overlay"
            style={{ top: tip.top, left: tip.left }}
        >
            {tip.label}
        </div>
    ) : null;

    return { bind, node };
}

// ------------------------------------------------------------------ sidebar

type AppSidebarProps =
    | {
          /** The desktop sidebar: full, or folded to an icon rail. */
          variant: 'sidebar';
          rail: boolean;
          onToggleRail: () => void;
      }
    | {
          /** The phone and tablet drawer. */
          variant: 'drawer';
          onClose: () => void;
      };

export function AppSidebar(props: AppSidebarProps) {
    const rail = props.variant === 'sidebar' && props.rail;
    const idPrefix = props.variant;
    const page = usePage();
    const path = page.url.split('?')[0];
    const user = page.props.auth?.user ?? null;
    const team = page.props.team ?? null;
    const mood = page.props.oyen?.mood ?? 'sleepy';
    const shortcut = useShortcutLabel();
    const hints = useHints();
    const { bind, node: tipNode } = useRailTip(rail);

    return (
        <div className="flex h-full min-h-0 flex-col">
            {/* Oyen and the wordmark */}
            <div className={cn('flex h-12 shrink-0 items-center gap-1', rail ? 'justify-center px-2' : 'pr-2 pl-3')}>
                <Link
                    href="/"
                    className={cn(
                        'flex h-8 min-w-0 items-center gap-2 rounded-md',
                        rail ? 'w-8 justify-center' : 'flex-1 px-1',
                    )}
                    aria-label="Sokmo, overview"
                    {...bind('Overview')}
                >
                    <OyenHead size={22} alert={mood === 'shocked'} />
                    {!rail && <span className="text-[15px] font-semibold tracking-[-0.01em] text-fg">sokmo</span>}
                </Link>
                {props.variant === 'drawer' && (
                    <button
                        type="button"
                        data-autofocus
                        onClick={props.onClose}
                        aria-label="Close menu"
                        className={iconButton}
                    >
                        <X size={16} aria-hidden="true" />
                    </button>
                )}
            </div>

            {/* Team */}
            {team && <TeamSwitcher rail={rail} tip={bind(`Team: ${team.name}`)} />}

            {/* Search */}
            <div className={cn('mt-2 shrink-0', rail ? 'flex justify-center px-2' : 'px-2')}>
                <button
                    type="button"
                    onClick={() => openPalette()}
                    aria-keyshortcuts="Meta+K Control+K"
                    aria-label={rail ? 'Search' : undefined}
                    className={cn(
                        'flex h-8 items-center gap-2 rounded-md text-[13px] text-fg-muted transition-colors duration-100 hover:text-fg pointer-coarse:h-10',
                        rail
                            ? 'w-8 justify-center hover:bg-hover'
                            : 'w-full border border-line bg-canvas px-2 shadow-xs hover:border-line-strong',
                    )}
                    {...bind(shortcut ? `Search  ${shortcut}` : 'Search')}
                >
                    <Search size={15} strokeWidth={1.75} aria-hidden="true" className="shrink-0" />
                    {!rail && (
                        <>
                            <span>Search…</span>
                            {shortcut && (
                                <kbd className="ml-auto rounded-sm border border-line px-1 font-sans text-[11px] text-fg-subtle pointer-coarse:hidden">
                                    {shortcut}
                                </kbd>
                            )}
                        </>
                    )}
                </button>
            </div>

            {/* Links */}
            <nav
                aria-label="Main"
                className="mt-1 min-h-0 flex-1 overflow-x-hidden overflow-y-auto overscroll-contain px-2 pb-3"
            >
                {groups.map((group, index) => {
                    const headingId = `${idPrefix}-group-${index}`;
                    return (
                        <div key={group.label ?? 'top'} className="mt-4 first:mt-2">
                            {group.label &&
                                (rail ? (
                                    <div aria-hidden="true" className="mx-auto mb-2 h-px w-5 bg-line" />
                                ) : (
                                    <p id={headingId} className="px-2 pb-1 text-xs font-medium text-fg-muted">
                                        {group.label}
                                    </p>
                                ))}
                            <ul
                                className="flex flex-col gap-px"
                                aria-labelledby={group.label && !rail ? headingId : undefined}
                                aria-label={group.label && rail ? group.label : undefined}
                            >
                                {group.links.map((link) => {
                                    const current = isCurrent(link, path);
                                    const hint = link.hint ? hints[link.hint] : null;
                                    return (
                                        <li key={link.href}>
                                            <Link
                                                href={link.href}
                                                prefetch={!link.noPrefetch}
                                                aria-current={current ? 'page' : undefined}
                                                className={cn(
                                                    'relative flex h-8 items-center rounded-md text-sm transition-colors duration-100 pointer-coarse:h-10',
                                                    rail ? 'mx-auto w-8 justify-center' : 'gap-2 px-2',
                                                    current
                                                        ? 'bg-selected font-medium text-fg'
                                                        : 'text-fg-muted hover:bg-hover hover:text-fg',
                                                )}
                                                {...bind(hint ? `${link.label} · ${hint.short}` : link.label)}
                                            >
                                                <Icon
                                                    name={link.icon}
                                                    size={16}
                                                    className={current ? 'text-fg' : 'text-fg-muted'}
                                                />
                                                <span className={cn('min-w-0 truncate', rail && 'sr-only')}>
                                                    {link.label}
                                                    {hint && <span className="sr-only">, {hint.spoken}</span>}
                                                </span>
                                                {hint &&
                                                    (rail ? (
                                                        <HintDot tone={hint.tone} className="absolute top-1 right-1" />
                                                    ) : (
                                                        <span
                                                            aria-hidden="true"
                                                            className={cn(
                                                                'ml-auto flex shrink-0 items-center gap-1.5 text-xs font-medium',
                                                                hint.tone === 'bad'
                                                                    ? 'text-danger-fg'
                                                                    : 'text-attention-fg',
                                                            )}
                                                        >
                                                            <HintDot tone={hint.tone} />
                                                            {hint.short}
                                                        </span>
                                                    ))}
                                            </Link>
                                        </li>
                                    );
                                })}
                            </ul>
                        </div>
                    );
                })}
            </nav>

            {/* Who is signed in, the theme and the rail toggle */}
            {user && (
                <div
                    className={cn(
                        'flex shrink-0 items-center gap-0.5 border-t border-line-muted py-2',
                        rail ? 'flex-col px-2' : 'px-2',
                    )}
                >
                    <span
                        className={cn('flex min-w-0 items-center gap-2', !rail && 'flex-1 px-1')}
                        {...bind(user.name)}
                    >
                        <span
                            aria-hidden="true"
                            className="grid size-6 shrink-0 place-items-center rounded-full bg-neutral-emphasis text-[10px] font-semibold text-fg-on-emphasis"
                        >
                            {initials(user.name)}
                        </span>
                        <span className="sr-only">Signed in as {user.name}</span>
                        {!rail && (
                            <span aria-hidden="true" className="flex min-w-0 flex-1 flex-col leading-tight">
                                <span className="truncate text-[13px] font-medium text-fg">{user.name}</span>
                                <span className="truncate text-xs text-fg-muted">{user.email}</span>
                            </span>
                        )}
                    </span>
                    <ThemeButton bind={bind} />
                    <LogOut bind={bind('Log out')} />
                    {props.variant === 'sidebar' && (
                        <button
                            type="button"
                            onClick={props.onToggleRail}
                            aria-label={rail ? 'Expand sidebar' : 'Collapse sidebar'}
                            aria-expanded={!rail}
                            aria-keyshortcuts="["
                            title={rail ? undefined : 'Collapse sidebar  ['}
                            className={iconButton}
                            {...bind('Expand sidebar  [')}
                        >
                            {rail ? (
                                <PanelLeftOpen size={16} strokeWidth={1.75} aria-hidden="true" />
                            ) : (
                                <PanelLeftClose size={16} strokeWidth={1.75} aria-hidden="true" />
                            )}
                        </button>
                    )}
                </div>
            )}
            {tipNode}
        </div>
    );
}

const iconButton =
    'grid size-8 shrink-0 place-items-center rounded-md text-fg-muted transition-colors duration-100 hover:bg-hover hover:text-fg pointer-coarse:size-10';

function HintDot({ tone, className }: { tone: 'bad' | 'warn'; className?: string }) {
    return (
        <span
            aria-hidden="true"
            className={cn(
                'block size-1.5 rounded-full',
                tone === 'bad' ? 'bg-danger-emphasis' : 'bg-attention-emphasis motion-safe:animate-pulse-dot',
                className,
            )}
        />
    );
}

const themeOrder: ThemeChoice[] = ['system', 'light', 'dark'];
const themeName: Record<ThemeChoice, string> = { system: 'System', light: 'Light', dark: 'Dark' };

/** Cycles the theme: system, light, dark. Says which one is on and which comes next. */
function ThemeButton({ bind }: { bind: (label: string) => object }) {
    const [theme, setTheme] = useTheme();
    const next = themeOrder[(themeOrder.indexOf(theme) + 1) % themeOrder.length];
    const ThemeIcon = theme === 'light' ? Sun : theme === 'dark' ? Moon : Monitor;
    const label = `Theme: ${themeName[theme]}. Switch to ${themeName[next].toLowerCase()}`;
    return (
        <button
            type="button"
            onClick={() => setTheme(next)}
            aria-label={label}
            title={label}
            className={iconButton}
            {...bind(`Theme: ${themeName[theme]}`)}
        >
            <ThemeIcon size={16} strokeWidth={1.75} aria-hidden="true" />
        </button>
    );
}

function LogOut({ bind }: { bind: object }) {
    const [pending, setPending] = useState(false);
    return (
        <Link
            href="/logout"
            method="post"
            as="button"
            disabled={pending}
            aria-busy={pending || undefined}
            aria-label="Log out"
            onStart={() => setPending(true)}
            onFinish={() => setPending(false)}
            className={cn(iconButton, 'disabled:opacity-60')}
            {...bind}
        >
            {pending ? <Spinner size={16} /> : <LogOutIcon size={16} strokeWidth={1.75} aria-hidden="true" />}
        </Link>
    );
}
