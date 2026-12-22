import { Link, usePage } from '@inertiajs/react';
import { useCallback, useEffect, useMemo, useRef, useState, type FocusEvent, type PointerEvent } from 'react';

import { PanelLeftClose, PanelLeftOpen, Search } from '@/components/icons';
import { AccountMenu } from './AccountMenu';
import { useFleetCounts } from '@/hooks/useFleetCounts';
import { useHotkeysOn } from '@/hooks/useHotkeys';
import { usePermissions } from '@/hooks/usePermissions';
import { useSurface } from '@/hooks/useSurface';
import { cn } from '@/lib/cn';
import { plural } from '@/lib/format';
import { keyCaps, withShortcut } from '@/lib/hotkeys';
import { loadsSearchIndex } from '@/lib/searchIndex';
import type { IconName } from '@/lib/status';

import { openPalette, useShortcutLabel } from './CommandPalette';
import { Icon } from './Icon';
import { Logo } from './Logo';
import { settingsPages } from './SettingsNav';
import { TeamSwitcher } from './TeamSwitcher';
import { Tooltip } from './Tooltip';

/*
 * The panel's navigation, as direction E: the logo, the team, then links with
 * 1.5px line icons, counts and a red badge when something is broken. What people
 * use every day has no heading; what they set up once is under "Set up". Drawn full width
 * in the desktop sidebar, and as an icon rail when the
 * desktop sidebar is collapsed. The phone's tabs and More, and search (⌘K),
 * list the same groups in the same order.
 */

type Hint = 'sites' | 'servers';

interface NavLink {
    label: string;
    href: string;
    icon: IconName;
    /** URL prefixes that mark this link as the current page. */
    match: string[];
    /** Skip hover prefetch: the GitHub page makes a new one-time install link on every load. */
    noPrefetch?: boolean;
    /** Which status hint and count this link carries. */
    hint?: Hint;
    /** Its G-then-X shortcut. */
    keys?: string;
    /** Extra words that find it in search. */
    keywords?: string;
    /** Only owners and admins may open it. */
    requiresManage?: boolean;
}

interface NavGroup {
    label: string | null;
    links: NavLink[];
}

const groups: NavGroup[] = [
    {
        label: null,
        links: [{ label: 'Overview', href: '/', icon: 'overview', match: [], keys: 'g o', keywords: 'home dashboard' }],
    },
    {
        label: null,
        links: [
            { label: 'Sites', href: '/sites', icon: 'site', match: ['/sites'], hint: 'sites', keys: 'g s' },
            {
                label: 'Servers',
                href: '/servers',
                icon: 'server',
                match: ['/servers'],
                hint: 'servers',
                keys: 'g v',
                keywords: 'firewall',
            },
            { label: 'Projects', href: '/projects', icon: 'folder', match: ['/projects'] },
            {
                label: 'Deploys',
                href: '/deployments',
                icon: 'deploy',
                match: ['/deployments'],
                keys: 'g p',
                keywords: 'deployments releases running failed rolled back',
            },
            {
                label: 'Backups',
                href: '/backups',
                icon: 'history',
                match: ['/backups'],
                keywords: 'database dump restore encryption key',
            },
        ],
    },
    {
        label: 'Set up',
        links: [
            {
                label: 'Storage',
                href: '/storage',
                icon: 'backup',
                match: ['/storage'],
                keys: 'g b',
                keywords: 's3 bucket object storage files endpoint access key',
            },
            {
                label: 'GitHub',
                href: '/github',
                icon: 'github',
                match: ['/github'],
                noPrefetch: true,
                keys: 'g h',
                keywords: 'github app webhook repositories install',
                requiresManage: true,
            },
            {
                label: 'AI clients',
                href: '/agents',
                icon: 'agent',
                match: ['/agents'],
                keys: 'g a',
                keywords: 'agents mcp token api ai assistant',
            },
            {
                label: 'Notifications',
                href: '/notifications',
                icon: 'bell',
                match: ['/notifications'],
                keywords: 'alert email slack discord telegram webhook notify channel monitoring',
            },
            {
                label: 'Status pages',
                href: '/status-pages',
                icon: 'health',
                match: ['/status-pages'],
                keywords: 'public uptime monitoring incident outage visitor badge',
            },
        ],
    },
    {
        label: null,
        links: [
            {
                label: 'Diary',
                href: '/audit',
                icon: 'diary',
                match: ['/audit'],
                keys: 'g d',
                keywords: 'audit log history activity',
            },
            {
                label: 'Settings',
                href: settingsPages[0].href,
                icon: 'settings',
                match: ['/settings'],
                keys: 'g ,',
                keywords: 'preferences account',
            },
        ],
    },
];

/** A page of its own in the menu, not one below it. */
export function isMenuPage(path: string): boolean {
    return groups.some((group) => group.links.some((link) => link.href === path));
}

export function isCurrent(link: NavLink, path: string): boolean {
    if (link.href === '/') {
        return path === '/';
    }
    return link.match.some((prefix) => path === prefix || path.startsWith(`${prefix}/`));
}

/** The groups this person may open, for the sidebar, the phone and search. */
export function useMainMenu(): NavGroup[] {
    const { manage } = usePermissions();
    return useMemo(
        () => groups.map(({ label, links }) => ({ label, links: links.filter((l) => manage || !l.requiresManage) })),
        [manage],
    );
}

/** The phone's tabs: Overview and the daily pages. More holds the rest. */
export const mainTabs = groups
    .slice(0, 2)
    .flatMap((group) => group.links)
    .filter((link) => !['/backups', '/projects'].includes(link.href));

interface StatusHint {
    tone: 'bad' | 'info' | 'neutral';
    /** The badge text, e.g. "3". */
    short: string;
    /** Spoken after the link name. */
    spoken: string;
}

/** A red count when something is broken, a blue one when something is moving. Quiet when all is well. */
export function useHints(): { hints: Record<Hint, StatusHint | null>; counts: Record<Hint, number | null> } {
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
            spoken: `${plural(fleet.serversWaiting, 'server')} waiting for setup`,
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
    const ref = useRef<HTMLDivElement>(null);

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
                onPointerEnter: (event: PointerEvent<HTMLElement>) => {
                    if (event.pointerType !== 'touch') show(event.currentTarget);
                },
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

    // The first tip waits; moving along the rail shows the next at once (see Tooltip).
    const node = useSurface(
        ref,
        tip && (
            <Tooltip
                ref={ref}
                key={tip.label}
                origin="left"
                className="pointer-events-none fixed z-50 -translate-y-1/2 rounded-md border border-line-strong bg-overlay px-2 py-1 text-xs font-medium whitespace-nowrap text-fg shadow-popover"
                style={{ top: tip.top, left: tip.left }}
            >
                {tip.label}
            </Tooltip>
        ),
    );

    return { bind, node };
}

// ------------------------------------------------------------------ sidebar

export function AppSidebar({
    rail,
    onToggleRail,
}: {
    rail: boolean;
    /** Missing beside the menu of a place, where it is always a rail. */
    onToggleRail?: () => void;
}) {
    const page = usePage();
    const [path] = page.url.split('?');
    const user = page.props.auth?.user ?? null;
    const team = page.props.team ?? null;

    const shortcut = useShortcutLabel();
    const hotkeysOn = useHotkeysOn();
    const menu = useMainMenu();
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
                {(!rail || !onToggleRail) && (
                    <Link
                        href="/"
                        className="flex h-8 min-w-0 flex-1 items-center justify-center gap-2 rounded-md px-0.5 not-only:justify-start"
                        aria-label="Sokmo, overview"
                    >
                        <Logo size={22} wordmark={!rail} />
                    </Link>
                )}

                {onToggleRail && (
                    <button
                        type="button"
                        className={iconButton}
                        onClick={onToggleRail}
                        aria-label={rail ? 'Expand sidebar' : 'Collapse sidebar'}
                        aria-expanded={!rail}
                        aria-keyshortcuts={hotkeysOn ? 'Meta+B Control+B [' : 'Meta+B Control+B'}
                        title={rail ? undefined : 'Collapse sidebar (⌘B)'}
                        {...bind('Expand sidebar  ⌘B')}
                    >
                        {rail ? <PanelLeftOpen size={16} /> : <PanelLeftClose size={16} />}
                    </button>
                )}
            </div>

            {/* Team */}
            {team && (
                <div className="mt-2.5 shrink-0">
                    <TeamSwitcher rail={rail} tip={bind(`Team: ${team.name}`)} />
                </div>
            )}

            {rail && (
                <div className="mt-2 flex shrink-0 justify-center px-2" {...loadsSearchIndex}>
                    <button
                        type="button"
                        onClick={() => openPalette()}
                        aria-keyshortcuts="Meta+K Control+K"
                        aria-label="Search"
                        className={iconButton}
                        {...bind(shortcut ? `Search  ${shortcut}` : 'Search')}
                    >
                        <Search size={16} aria-hidden="true" />
                    </button>
                </div>
            )}

            {/* Links */}
            <nav
                aria-label="Main"
                className="mt-2 min-h-0 flex-1 overflow-x-hidden overflow-y-auto overscroll-contain px-2.5 pb-3"
            >
                {menu.map((group, index) => {
                    const headingId = `sidebar-group-${index}`;
                    return (
                        <div key={headingId} className={cn(index > 0 && 'mt-3.5')}>
                            {rail && index > 0 && <div aria-hidden="true" className="mx-auto mb-2 h-px w-5 bg-line" />}
                            {!rail && group.label && (
                                <p id={headingId} className="lbl mx-2 mb-1.5">
                                    {group.label}
                                </p>
                            )}
                            <ul
                                className="flex flex-col gap-px"
                                aria-labelledby={group.label && !rail ? headingId : undefined}
                                aria-label={group.label && rail ? group.label : undefined}
                            >
                                {group.links.map((link) => {
                                    const current = isCurrent(link, path);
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
                                                        hotkeysOn && link.keys && keyCaps(link.keys).join(' '),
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

            {user && <AccountMenu user={user} rail={rail} tip={bind('Account · ' + user.name)} />}
            {tipNode}
        </div>
    );
}

const iconButton =
    'ui-press grid size-8 shrink-0 place-items-center rounded-md text-fg-2 hover:bg-hover hover:text-fg pointer-coarse:size-10';
