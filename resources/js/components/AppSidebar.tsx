import { Link, usePage } from '@inertiajs/react';
import { useCallback, useEffect, useState, type FocusEvent, type PointerEvent } from 'react';

import { LogOut as LogOutIcon, Monitor, Moon, PanelLeftClose, PanelLeftOpen, Search, Sun, X } from '@/components/icons';

import { useFleetCounts } from '@/hooks/useFleetCounts';
import { useTheme, type ThemeChoice } from '@/hooks/useTheme';
import { cn } from '@/lib/cn';
import { initials, plural } from '@/lib/format';
import { keyCaps, withShortcut } from '@/lib/hotkeys';
import type { IconName } from '@/lib/status';

import { openPalette, useShortcutLabel } from './CommandPalette';
import { Icon } from './Icon';
import { Logo } from './Logo';
import { settingsPages } from './SettingsNav';
import { Spinner } from './Spinner';
import { TeamSwitcher } from './TeamSwitcher';
import { Tooltip } from './Tooltip';

/*
 * The panel's navigation, as direction E: the logo, the team, then tiny mono
 * uppercase section labels (Fleet, Record, Panel) over links with 1.5px line
 * icons, counts and a red badge when something is broken. Drawn full width
 * in the desktop sidebar and the phone drawer, and as an icon rail when the
 * desktop sidebar is collapsed. Search lives in the top bar (⌘K).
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
    /** Which status hint and count this link carries. */
    hint?: Hint;
    /** Its G-then-X shortcut. */
    keys?: string;
}

interface NavGroup {
    label: string | null;
    links: NavLink[];
}

// There is no deploys list page yet: Deploys opens the diary filtered to deploys,
// and a single deploy (/deployments/*) lights it up.
const groups: NavGroup[] = [
    { label: null, links: [{ label: 'Overview', href: '/', icon: 'overview', match: [], keys: 'g o' }] },
    {
        label: 'Fleet',
        links: [
            { label: 'Sites', href: '/sites', icon: 'site', match: ['/sites'], hint: 'sites', keys: 'g s' },
            { label: 'Servers', href: '/servers', icon: 'server', match: ['/servers'], hint: 'servers', keys: 'g v' },
            { label: 'Deploys', href: '/audit?q=deploy', icon: 'deploy', match: ['/deployments'] },
        ],
    },
    {
        label: 'Record',
        links: [
            { label: 'Diary', href: '/audit', icon: 'diary', match: ['/audit'], keys: 'g d' },
            { label: 'Agents', href: '/agents', icon: 'agent', match: ['/agents'], keys: 'g a' },
        ],
    },
    {
        label: 'Panel',
        links: [
            {
                label: 'Settings',
                href: settingsPages[0].href,
                icon: 'settings',
                match: ['/settings'],
                noPrefetch: true,
                keys: 'g ,',
            },
        ],
    },
];

function isCurrent(link: NavLink, path: string, query: string): boolean {
    if (link.href === '/') {
        return path === '/';
    }
    // The Deploys link is the diary filtered to deploys: Diary is current only without that filter.
    if (link.href === '/audit' && new URLSearchParams(query).get('q') === 'deploy') {
        return false;
    }
    if (link.href.startsWith('/audit?')) {
        if (path === '/audit' && new URLSearchParams(query).get('q') === 'deploy') {
            return true;
        }
    }
    return link.match.some((prefix) => path === prefix || path.startsWith(`${prefix}/`));
}

interface StatusHint {
    tone: 'bad' | 'info' | 'neutral';
    /** The badge text, e.g. "3". */
    short: string;
    /** Spoken after the link name. */
    spoken: string;
}

/** A red count when something is broken, a blue one when something is moving. Quiet when all is well. */
function useHints(): { hints: Record<Hint, StatusHint | null>; counts: Record<Hint, number | null> } {
    const fleet = useFleetCounts();
    const { down, deploying, serversFailed: failed, serversSettingUp: settingUp } = fleet;

    let sitesHint: StatusHint | null = null;
    if (down > 0) {
        sitesHint = { tone: 'bad', short: String(down), spoken: `${plural(down, 'site')} down` };
    } else if (!fleet.known && fleet.overall === 'failing') {
        // No list of sites anywhere: fall back to the fleet's overall state, which turns failing when a site fails.
        sitesHint = { tone: 'bad', short: '!', spoken: 'a site is failing' };
    } else if (deploying > 0) {
        sitesHint = { tone: 'info', short: String(deploying), spoken: `${plural(deploying, 'site')} deploying` };
    }

    let serversHint: StatusHint | null = null;
    if (failed > 0) {
        serversHint = { tone: 'bad', short: String(failed), spoken: `${plural(failed, 'server')} failed to set up` };
    } else if (settingUp > 0) {
        serversHint = { tone: 'info', short: String(settingUp), spoken: `${plural(settingUp, 'server')} setting up` };
    } else if (fleet.serversWaiting) {
        serversHint = {
            tone: 'neutral',
            short: `${fleet.serversWaiting} waiting`,
            spoken: `${plural(fleet.serversWaiting, 'server')} waiting for a key`,
        };
    }

    return {
        hints: { sites: sitesHint, servers: serversHint },
        counts: { sites: fleet.known ? fleet.sites : null, servers: fleet.servers },
    };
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

    // The first tip waits 400 ms; moving along the rail shows the next at once (see Tooltip).
    const node = tip ? (
        <Tooltip
            key={tip.label}
            origin="left"
            delay={400}
            className="pointer-events-none fixed z-50 -translate-y-1/2 rounded-md border border-line-strong bg-overlay px-2 py-1 text-xs font-medium whitespace-nowrap text-fg shadow-popover"
            style={{ top: tip.top, left: tip.left }}
        >
            {tip.label}
        </Tooltip>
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
    const [path, query = ''] = page.url.split('?');
    const user = page.props.auth?.user ?? null;
    const team = page.props.team ?? null;

    const shortcut = useShortcutLabel();
    const { hints, counts } = useHints();
    const { bind, node: tipNode } = useRailTip(rail);

    return (
        <div className="flex h-full min-h-0 flex-col bg-sunken">
            {/* The logo */}
            <div
                className={cn(
                    'flex h-[52px] shrink-0 items-center gap-1 border-b border-line',
                    rail ? 'justify-center px-2' : 'pr-2 pl-4',
                )}
            >
                <Link
                    href="/"
                    className={cn(
                        'flex h-8 min-w-0 items-center gap-2 rounded-md',
                        rail ? 'w-8 justify-center' : 'flex-1 px-0.5',
                    )}
                    aria-label="Sokmo, overview"
                    {...bind('Overview')}
                >
                    <Logo wordmark={!rail} size={22} />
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
            {team && (
                <div className="mt-2.5 shrink-0">
                    <TeamSwitcher rail={rail} tip={bind(`Team: ${team.name}`)} />
                </div>
            )}

            {/* Search: only in the drawer and the rail; the full sidebar has it in the top bar */}
            {(props.variant === 'drawer' || rail) && (
                <div className={cn('mt-2 shrink-0', rail ? 'flex justify-center px-2' : 'px-2.5')}>
                    <button
                        type="button"
                        onClick={() => openPalette()}
                        aria-keyshortcuts="Meta+K Control+K"
                        aria-label={rail ? 'Search' : undefined}
                        className={cn(
                            'ui-press flex h-8 items-center gap-2 rounded-md border border-line bg-panel text-[12.5px] text-fg-muted hover:border-line-strong hover:text-fg-2 pointer-coarse:h-10',
                            rail ? 'w-8 justify-center border-transparent bg-transparent' : 'w-full px-2.5',
                        )}
                        {...bind(shortcut ? `Search  ${shortcut}` : 'Search')}
                    >
                        <Search size={16} aria-hidden="true" className="shrink-0 text-fg-2" />
                        {!rail && (
                            <>
                                <span>Search sites, servers, deploys…</span>
                                {shortcut && (
                                    <kbd className="ml-auto rounded-[4px] border border-line-strong/60 bg-subtle px-1.5 py-0.5 font-mono text-[10.5px] text-fg-muted pointer-coarse:hidden">
                                        {shortcut}
                                    </kbd>
                                )}
                            </>
                        )}
                    </button>
                </div>
            )}

            {/* Links */}
            <nav
                aria-label="Main"
                className="mt-2 min-h-0 flex-1 overflow-x-hidden overflow-y-auto overscroll-contain px-2.5 pb-3"
            >
                {groups.map((group, index) => {
                    const headingId = `${idPrefix}-group-${index}`;
                    return (
                        <div key={group.label ?? 'top'} className={cn(group.label && 'mt-3.5')}>
                            {group.label &&
                                (rail ? (
                                    <div aria-hidden="true" className="mx-auto mb-2 h-px w-5 bg-line" />
                                ) : (
                                    <p id={headingId} className="lbl mx-2 mb-1.5">
                                        {group.label}
                                    </p>
                                ))}
                            <ul
                                className="flex flex-col gap-px"
                                aria-labelledby={group.label && !rail ? headingId : undefined}
                                aria-label={group.label && rail ? group.label : undefined}
                            >
                                {group.links.map((link) => {
                                    const current = isCurrent(link, path, query);
                                    const hint = link.hint ? hints[link.hint] : null;
                                    const count = link.hint ? counts[link.hint] : null;
                                    return (
                                        <li key={link.href}>
                                            <Link
                                                href={link.href}
                                                prefetch={!link.noPrefetch}
                                                aria-current={current ? 'page' : undefined}
                                                className={cn(
                                                    'relative flex h-[30px] items-center rounded-md text-[13px] transition-colors duration-[120ms] pointer-coarse:h-10',
                                                    rail ? 'mx-auto w-8 justify-center' : 'gap-2.5 px-2',
                                                    current
                                                        ? 'bg-accent-muted text-fg before:absolute before:top-[7px] before:bottom-[7px] before:-left-2.5 before:w-0.5 before:rounded-sm before:bg-accent-fg'
                                                        : 'text-fg-2 hover:bg-hover hover:text-fg',
                                                    rail && current && 'before:-left-2',
                                                )}
                                                title={
                                                    !rail && link.keys ? withShortcut(link.label, link.keys) : undefined
                                                }
                                                {...bind(
                                                    [
                                                        link.label,
                                                        hint?.spoken,
                                                        link.keys && keyCaps(link.keys).join(' '),
                                                    ]
                                                        .filter(Boolean)
                                                        .join(' · '),
                                                )}
                                            >
                                                <Icon
                                                    name={link.icon}
                                                    size={16}
                                                    className={current ? 'text-accent-fg' : 'text-fg-2'}
                                                />
                                                <span className={cn('min-w-0 truncate', rail && 'sr-only')}>
                                                    {link.label}
                                                    {hint && <span className="sr-only">, {hint.spoken}</span>}
                                                </span>
                                                {rail
                                                    ? hint && (
                                                          <span
                                                              aria-hidden="true"
                                                              className={cn(
                                                                  'absolute top-1 right-1 size-1.5 rounded-full',
                                                                  hint.tone === 'bad'
                                                                      ? 'bg-danger-fg'
                                                                      : hint.tone === 'neutral'
                                                                        ? 'bg-fg-subtle'
                                                                        : 'bg-info-fg',
                                                              )}
                                                          />
                                                      )
                                                    : (hint || count !== null) && (
                                                          <span
                                                              aria-hidden="true"
                                                              className={cn(
                                                                  'num ml-auto shrink-0 text-[10.5px] font-medium',
                                                                  hint
                                                                      ? cn(
                                                                            'rounded-full px-1.5 py-0.5',
                                                                            hint.tone === 'bad'
                                                                                ? 'bg-danger-muted text-danger-fg'
                                                                                : hint.tone === 'neutral'
                                                                                  ? 'bg-raised text-fg-2'
                                                                                  : 'bg-info-muted text-info-fg',
                                                                        )
                                                                      : 'text-fg-subtle',
                                                              )}
                                                          >
                                                              {hint ? hint.short : count}
                                                          </span>
                                                      )}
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
                        'flex shrink-0 items-center gap-0.5 border-t border-line py-2.5',
                        rail ? 'flex-col px-2' : 'pr-2 pl-3',
                    )}
                >
                    <span
                        className={cn('flex min-w-0 items-center gap-2.5', !rail && 'flex-1 px-1')}
                        {...bind(user.name)}
                    >
                        <span
                            aria-hidden="true"
                            className="grid size-[22px] shrink-0 place-items-center rounded-full bg-gradient-to-br from-raised to-line-strong font-mono text-[10px] font-medium text-fg"
                        >
                            {initials(user.name)}
                        </span>
                        <span className="sr-only">Signed in as {user.name}</span>
                        {!rail && (
                            <span aria-hidden="true" className="flex min-w-0 flex-1 flex-col leading-tight">
                                <span className="truncate text-[12px] text-fg-2">{user.name}</span>
                                <span className="truncate font-mono text-[10.5px] text-fg-subtle">{user.email}</span>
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
                                <PanelLeftOpen size={16} aria-hidden="true" />
                            ) : (
                                <PanelLeftClose size={16} aria-hidden="true" />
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
    'ui-press grid size-8 shrink-0 place-items-center rounded-md text-fg-2 hover:bg-hover hover:text-fg pointer-coarse:size-10';

const themeOrder: ThemeChoice[] = ['dark', 'light', 'system'];
const themeName: Record<ThemeChoice, string> = { system: 'System', light: 'Light', dark: 'Dark' };

/** Cycles the theme: dark, light, system. Says which one is on and which comes next. */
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
            <ThemeIcon size={16} aria-hidden="true" />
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
            {pending ? <Spinner size={16} /> : <LogOutIcon size={16} aria-hidden="true" />}
        </Link>
    );
}
