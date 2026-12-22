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
} from 'react';

import {
    Clipboard,
    CornerDownLeft,
    LogOut,
    Monitor,
    Moon,
    Plus,
    Search,
    SunMoon,
    Sun,
    Users,
    X,
} from '@/components/icons';

import { previewDeploy } from './deploy/DeployDialog';
import { useFleetCounts } from '@/hooks/useFleetCounts';
import { usePermissions } from '@/hooks/usePermissions';
import { useTheme } from '@/hooks/useTheme';
import { cn } from '@/lib/cn';
import { returnFocus, trapTab } from '@/lib/focus';
import { plural, shortSha } from '@/lib/format';
import { loadSearchIndex, startSearchIndex, useSearchIndex } from '@/lib/searchIndex';
import { lookFor, serverStatus, siteStatus, type StatusLook, type Tone } from '@/lib/status';
import type { PublicId, SiteStatus } from '@/types/models';
import type { PaletteServer, PaletteSite } from '@/types/shared';

import { useMainMenu } from './AppSidebar';
import { Icon, type IconSource } from './Icon';
import { copyText, sshCommand } from './Ident';
import { Keys } from './Kbd';
import { SearchStatus } from './SearchStatus';
import { Skeleton } from './Skeleton';
import { settingsPages } from './SettingsNav';
import { SiteMark } from '@/components/SiteMark';
import { StatusMark } from './StatusLed';
import { notify } from './Toast';

/*
 * Cmd/Ctrl+K: jump anywhere or run a verb. With nothing typed it shows what
 * you visited last, what needs a look right now, then one row per area with
 * its G-then-X key. A site row takes modifiers: ⌘↵ deploys, ⌥↵ rolls back
 * (through the site's own confirm), ⇧↵ copies the domain. With no match it
 * offers to create a site by that name or search the diary for it.
 * Sites and servers come from the search index, which loads when this opens.
 */

type Group = 'Recent' | 'Needs a look' | 'Go to' | 'Sites' | 'Servers' | 'Actions' | 'Nothing found';

interface Command {
    id: string;
    group: Group;
    label: string;
    /** Shown after the label, e.g. the server a site runs on. */
    hint?: string;
    icon?: IconSource;
    /** A status glyph instead of an icon. */
    tone?: Tone;
    /** Extra words that should find it, e.g. "home dashboard" for Overview. */
    keywords?: string;
    /** The G-then-X key or single key that does the same thing. */
    shortcut?: string;
    /** A site row: ⌘↵, ⌥↵ and ⇧↵ act on it. */
    site?: PaletteSite;
    /** Only listed once something is typed (per-site verbs). */
    typedOnly?: boolean;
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

interface Recent {
    key: string;
    label: string;
    hint?: string;
    href: string;
    kind: 'site' | 'server' | 'deployment';
    tone?: Tone;
}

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
                hint: [site?.domain, str(deployment.message)].filter(Boolean).join(' · '),
                href: `/deployments/${deployment.id}`,
            });
        }
    }

    return { noteVisit, readRecents: () => history };
}

// ------------------------------------------------------------- matching

function normalise(text: string): string {
    return text.toLowerCase().normalize('NFKD');
}

interface Match {
    score: number;
    /** Indexes of the label's characters that matched, for highlighting. */
    hits: Set<number>;
}

/** The characters of `word` in order inside `label`, as indexes; null if they aren't all there. */
function subsequence(label: string, word: string): number[] | null {
    const at: number[] = [];
    let from = 0;
    for (const char of word) {
        const index = label.indexOf(char, from);
        if (index === -1) {
            return null;
        }
        at.push(index);
        from = index + 1;
    }
    // Too scattered to be what was meant.
    return at.length > 1 && at[at.length - 1] - at[0] > word.length * 3 ? null : at;
}

/**
 * Every word of the query must match: as a substring of the label (best at
 * its start or at a word start), of the hint or keywords, or as a loose
 * in-order run of the label's letters ("shpex" finds "shop.example.com").
 */
function match(command: Command, words: string[]): Match | null {
    const hits = new Set<number>();
    if (words.length === 0) {
        return { score: 1, hits };
    }
    const label = normalise(command.label);
    const extra = `${normalise(command.hint ?? '')} ${normalise(command.keywords ?? '')}`;
    let total = 0;
    for (const word of words) {
        const at = label.indexOf(word);
        if (at !== -1) {
            for (let i = at; i < at + word.length; i++) {
                hits.add(i);
            }
            total += at === 0 ? 4 : /[\s.\-/]/.test(label[at - 1]) ? 3 : 2;
            continue;
        }
        if (extra.includes(word)) {
            total += 1;
            continue;
        }
        const loose = word.length > 1 ? subsequence(label, word) : null;
        if (loose) {
            loose.forEach((i) => hits.add(i));
            total += 0.5;
            continue;
        }
        return null;
    }
    return { score: total, hits };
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

const unreachable: StatusLook = { label: 'Unreachable', tone: 'bad', icon: 'badge-failed' };

const groupOrder: Group[] = ['Recent', 'Needs a look', 'Go to', 'Sites', 'Servers', 'Actions', 'Nothing found'];
/** With nothing typed, a long list of sites would bury the rest. */
const IDLE_LIMIT = 5;

// ------------------------------------------------------------ site verbs

function deploySite(site: PaletteSite): void {
    previewDeploy(site.id);
}

/** Roll back through the site page's own confirm, which shows what will serve. */
function rollBackSite(site: PaletteSite): void {
    router.visit(`/sites/${site.id}?confirm=rollback`);
}

// ------------------------------------------------------------ component

export function CommandPalette() {
    const page = usePage();
    const [{ noteVisit, readRecents }] = useState(workspaceHistory);
    const { manage, deploy } = usePermissions();
    const menu = useMainMenu();
    const open = usePaletteOpen();
    const [theme, setTheme] = useTheme();
    const dialogRef = useRef<HTMLDialogElement>(null);
    const inputRef = useRef<HTMLInputElement>(null);
    const listRef = useRef<HTMLDivElement>(null);
    const returnTo = useRef<HTMLElement | null>(null);
    const [query, setQuery] = useState('');
    /** The row chosen with the arrows or the pointer. Without one it is the best match, the first. */
    const [picked, setPicked] = useState<string | null>(null);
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
            setWaiting(null);
            // The current page is not a "recent" place to go.
            setRecents(readRecents().filter((item) => item.href !== page.url.split('?')[0]));
            dialog.showModal();
            inputRef.current?.focus();
        } else if (!open && dialog.open) {
            dialog.close();
            returnFocus(returnTo.current);
        }
    }, [open, page.url]);

    // Close when a visit starts somewhere else (a link outside, the back button), not when the page polls.
    useEffect(() => router.on('start', ({ detail: { visit } }) => void (isOpen && !visit.async && setOpen(false))), []);

    const commands = useMemo<Command[]>(() => {
        if (!open) {
            return [];
        }
        const sites = new Map(index?.sites.map((site) => [site.id, site]));
        const servers = new Map(index?.servers.map((server) => [server.id, server]));

        const visit = (href: string) => () => router.visit(href);
        const list: Command[] = [];

        for (const recent of recents) {
            const site = recent.kind === 'site' ? sites.get(recent.key.slice(5)) : undefined;
            list.push({
                id: `recent-${recent.key}`,
                group: 'Recent',
                label: site?.name ?? recent.label,
                hint: site?.domain ?? recent.hint,
                tone: recent.tone,
                icon: recent.kind === 'deployment' ? 'deploy' : undefined,
                site,
                typedOnly: false,
                run: visit(recent.href),
            });
        }

        // Live: what is down first, then the servers nobody can reach, then what is on its way.
        const lookAt = (status: SiteStatus) => {
            for (const site of sites.values()) {
                if (site.status !== status) continue;
                const look = lookFor(siteStatus, status);
                list.push({
                    id: `look-site-${site.id}`,
                    group: 'Needs a look',
                    label: site.name,
                    hint: [look.label.toLowerCase(), site.server_id && servers.get(site.server_id)?.name]
                        .filter(Boolean)
                        .join(' · '),
                    tone: look.tone,
                    site,
                    run: visit(`/sites/${site.id}`),
                });
            }
        };
        lookAt('down');
        for (const [hint, wanted] of [
            ['unreachable', (server: PaletteServer) => server.unreachable],
            ['setup failed', (server: PaletteServer) => server.status === 'failed'],
        ] as const) {
            for (const server of servers.values()) {
                if (!wanted(server)) continue;
                list.push({
                    id: `look-server-${server.id}`,
                    group: 'Needs a look',
                    label: server.name,
                    hint,
                    tone: 'bad',
                    run: visit(`/servers/${server.id}`),
                });
            }
        }
        lookAt('deploying');

        list.push(
            ...menu.flatMap(({ links }) =>
                links.map<Command>((link) => ({
                    id: `go-${link.href}`,
                    group: 'Go to',
                    label: link.label,
                    icon: link.icon,
                    keywords: link.keywords,
                    shortcut: link.keys,
                    run: visit(link.href),
                })),
            ),
            ...settingsPages.map<Command>((p) => ({
                id: `go-${p.href}-settings`,
                group: 'Go to',
                label: `${p.label} settings`,
                icon: p.icon,
                keywords: `settings ${p.keywords}`,
                typedOnly: true,
                run: visit(p.href),
            })),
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
                typedOnly: true,
                run: visit('/agents#make-title'),
            },
            {
                id: 'add-channel',
                group: 'Actions',
                label: 'Add a notification channel',
                icon: Plus,
                keywords: 'alerts slack discord telegram email webhook notify',
                typedOnly: true,
                run: visit('/notifications#add-channel-title'),
            },
            {
                id: 'two-factor',
                group: 'Actions',
                label: 'Set up two-factor sign-in',
                icon: 'firewall',
                keywords: '2fa totp authenticator security',
                typedOnly: true,
                run: visit('/settings/security'),
            },
        );

        // With one project its name says nothing.
        const projectNames = new Map(
            projects && projects.length > 1 ? projects.map(({ id, name }) => [id as PublicId | undefined, name]) : [],
        );
        for (const site of sites.values()) {
            const look = site.status ? lookFor(siteStatus, site.status) : null;
            const serverName = (site.server_id && servers.get(site.server_id)?.name) ?? '';
            list.push({
                id: `site-${site.id}`,
                group: 'Sites',
                label: site.name,
                hint: [projectNames.get(site.project_id), serverName].filter(Boolean).join(' · ') || site.domain,
                tone: look?.tone ?? 'neutral',
                keywords: `open site ${projectNames.get(site.project_id) ?? ''} ${serverName} ${look?.label ?? ''}`,
                site,
                run: visit(`/sites/${site.id}`),
            });
            const verbs: Array<Omit<Command, 'group' | 'typedOnly'>> = [
                {
                    id: `deploy-${site.id}`,
                    label: `Deploy ${site.name}`,
                    icon: 'deploy',
                    keywords: 'ship release',
                    run: () => deploySite(site),
                },
                {
                    id: `rollback-${site.id}`,
                    label: `Roll back ${site.name}`,
                    icon: 'rollback',
                    keywords: 'revert undo previous release',
                    run: () => rollBackSite(site),
                },
                {
                    id: `log-${site.id}`,
                    label: `Open the last deploy of ${site.name}`,
                    icon: 'logs',
                    keywords: 'log latest deployment',
                    run: visit(`/sites/${site.id}?open=latest`),
                },
                {
                    id: `restart-web-${site.id}`,
                    label: `Restart the web server of ${site.name}`,
                    icon: 'restart',
                    keywords: 'site app daemon process reboot',
                    run: visit(`/sites/${site.id}?confirm=restart-web`),
                },
                {
                    id: `restart-worker-${site.id}`,
                    label: `Restart the worker of ${site.name}`,
                    icon: 'restart',
                    keywords: 'queue daemon process',
                    run: visit(`/sites/${site.id}?confirm=restart-worker`),
                },
                {
                    id: `restart-all-${site.id}`,
                    label: `Restart everything of ${site.name}`,
                    icon: 'restart',
                    keywords: 'site web worker daemon processes all',
                    run: visit(`/sites/${site.id}?confirm=restart-all`),
                },
                {
                    id: `env-${site.id}`,
                    label: `Environment of ${site.name}`,
                    icon: 'env',
                    keywords: 'env keys secrets variables',
                    run: visit(`/sites/${site.id}/environment`),
                },
                {
                    id: `copy-domain-${site.id}`,
                    label: `Copy the domain of ${site.name}`,
                    icon: Clipboard,
                    keywords: 'copy clipboard',
                    run: () => copyText(site.domain, site.domain),
                },
            ];
            if (site.release_sha) {
                const sha = site.release_sha;
                verbs.push({
                    id: `copy-sha-${site.id}`,
                    label: `Copy the SHA of ${site.name}`,
                    hint: `${site.domain} · ${shortSha(sha)}`,
                    icon: Clipboard,
                    keywords: 'copy clipboard commit release sha',
                    run: () => copyText(sha, shortSha(sha)),
                });
            }
            verbs.forEach((verb) => list.push({ hint: site.domain, ...verb, group: 'Actions', typedOnly: true }));
        }

        for (const server of servers.values()) {
            const look = server.unreachable ? unreachable : server.status ? lookFor(serverStatus, server.status) : null;
            list.push({
                id: `server-${server.id}`,
                group: 'Servers',
                label: server.name,
                hint: [server.ip_address, look && look.tone !== 'ok' ? look.label.toLowerCase() : null]
                    .filter(Boolean)
                    .join(' · '),
                tone: look?.tone ?? 'neutral',
                keywords: 'open server',
                run: visit(`/servers/${server.id}`),
            });
            if (server.ip_address) {
                const ip = server.ip_address;
                list.push(
                    {
                        id: `copy-ip-${server.id}`,
                        group: 'Actions',
                        label: `Copy the IP of ${server.name}`,
                        hint: ip,
                        icon: Clipboard,
                        keywords: 'copy clipboard address ip',
                        typedOnly: true,
                        run: () => copyText(ip, ip),
                    },
                    {
                        id: `copy-ssh-${server.id}`,
                        group: 'Actions',
                        label: `Copy the SSH command for ${server.name}`,
                        hint: sshCommand(ip, server.ssh_port),
                        icon: Clipboard,
                        keywords: 'copy clipboard ssh terminal shell',
                        typedOnly: true,
                        run: () => copyText(sshCommand(ip, server.ssh_port), 'the SSH command'),
                    },
                );
            }
        }

        const dark = document.documentElement.getAttribute('data-theme') === 'dark';
        list.push(
            {
                id: 'theme-toggle',
                group: 'Actions',
                label: dark ? 'Switch to the light theme' : 'Switch to the dark theme',
                icon: SunMoon,
                keywords: 'theme toggle appearance colour color mode night',
                run: () => setTheme(dark ? 'light' : 'dark'),
            },
            {
                id: 'theme-light',
                group: 'Actions',
                label: 'Use the light theme',
                icon: Sun,
                keywords: 'theme appearance colour color mode',
                typedOnly: true,
                run: () => setTheme('light'),
            },
            {
                id: 'theme-dark',
                group: 'Actions',
                label: 'Use the dark theme',
                icon: Moon,
                keywords: 'theme appearance colour color mode night',
                typedOnly: true,
                run: () => setTheme('dark'),
            },
            {
                id: 'theme-system',
                group: 'Actions',
                label: 'Match the system theme',
                icon: Monitor,
                keywords: 'theme appearance colour color mode auto',
                typedOnly: theme !== 'system',
                run: () => setTheme('system'),
            },
        );
        for (const other of teams) {
            if (other.id === team?.id) {
                continue;
            }
            list.push({
                id: `team-${other.id}`,
                group: 'Actions',
                label: `Switch to the team ${other.name}`,
                hint: other.role,
                icon: Users,
                keywords: 'team switch organisation organization workspace',
                typedOnly: true,
                run: () =>
                    router.post(
                        `/teams/${other.id}/switch`,
                        {},
                        {
                            onError: (errors) => notify('error', Object.values(errors)[0] ?? 'Couldn’t switch teams.'),
                        },
                    ),
            });
        }
        list.push({
            id: 'logout',
            group: 'Actions',
            label: 'Log out',
            icon: LogOut,
            keywords: 'sign out',
            typedOnly: true,
            run: () => router.post('/logout'),
        });
        return list.filter(({ id }) => {
            if (['new-server', 'new-site', 'new-token', 'add-channel'].includes(id)) return manage;
            if (/^(deploy|rollback|restart)-/.test(id)) return deploy;
            return true;
        });
    }, [open, index, setTheme, theme, recents, teams, team, projects, manage, deploy, menu]);

    const results = useMemo(() => {
        const typed = query.trim();
        const troubled = fleet.down + fleet.serversUnreachable + fleet.serversFailed + fleet.deploying;
        // What the idle list will hold once the sites are here: its rows are kept free, so nothing jumps.
        const expected: Partial<Record<Group, number>> =
            loading && !typed ? { 'Needs a look': troubled, Sites: fleet.sites, Servers: fleet.servers ?? 0 } : {};
        const words = normalise(typed).split(/\s+/).filter(Boolean);
        const matched = commands
            .filter((command) => words.length > 0 || !command.typedOnly)
            .map((command) => ({ command, match: match(command, words) }))
            .filter((entry): entry is { command: Command; match: Match } => entry.match !== null);
        const hits = new Map(matched.map((entry) => [entry.command.id, entry.match.hits]));
        let grouped = groupOrder
            .map((group) => {
                let items = matched.filter((entry) => entry.command.group === group);
                if (words.length > 0) {
                    items = [...items].sort((a, b) => b.match.score - a.match.score);
                }
                // Idle: recents, then a short "needs a look", then one row per area; long lists wait for typing.
                const limit =
                    words.length > 0
                        ? 50
                        : group === 'Go to' || group === 'Recent'
                          ? items.length
                          : group === 'Actions'
                            ? 3
                            : IDLE_LIMIT;
                return {
                    group,
                    best: items[0]?.match.score ?? 0,
                    items: items.slice(0, limit).map((entry) => entry.command),
                    coming: Math.min(expected[group] ?? 0, limit),
                    more: Math.max((expected[group] ?? items.length) - limit, 0),
                };
            })
            .filter((section) => section.items.length + section.coming > 0);
        if (words.length > 0) {
            // Recents and "needs a look" don't repeat what the full lists show when typing.
            grouped = grouped.filter((section) => section.group !== 'Recent' && section.group !== 'Needs a look');
            grouped.sort((a, b) => b.best - a.best);
        }
        if (grouped.length === 0 && typed && index) {
            const domainish = typed.toLowerCase().replace(/\s+/g, '');
            const suggestSite = manage && /^[a-z0-9-]+(?:\.[a-z0-9-]+)+$/.test(typed.toLowerCase());
            grouped = [
                {
                    group: 'Nothing found',
                    best: 0,
                    coming: 0,
                    more: 0,
                    items: [
                        suggestSite
                            ? {
                                  id: 'create-site-for',
                                  group: 'Nothing found',
                                  label: 'Create a site',
                                  run: () => router.visit(`/sites/create?domain=${encodeURIComponent(domainish)}`),
                              }
                            : {
                                  id: 'search-diary-for',
                                  group: 'Nothing found',
                                  label: 'Search the diary',
                                  run: () => router.visit(`/audit?q=${encodeURIComponent(typed)}`),
                              },
                    ],
                },
            ];
        }
        return {
            sections: grouped,
            flat: grouped.flatMap((section) => section.items),
            hits,
        };
    }, [commands, query, manage, index, loading, fleet]);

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

    function run(command: Command, modifiers?: Modifiers) {
        const site = command.site;
        setOpen(false);
        if (site && deploy && modifiers?.mod) {
            deploySite(site);
        } else if (site && deploy && modifiers?.alt) {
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
        if (event.key === 'ArrowDown') {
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
    const mod = typeof navigator !== 'undefined' && isApple() ? '⌘' : 'Ctrl';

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
            className="ui-dialog ui-palette mobile-sheet mx-auto mt-[12vh] mb-auto w-[min(640px,calc(100vw-1.5rem))] overflow-hidden rounded-lg border border-line-strong bg-overlay p-0 text-fg shadow-[0_24px_60px_-12px_var(--s-shadow-strong)]"
        >
            {open && (
                <div className="flex max-h-[min(560px,80dvh)] flex-col">
                    <div className="flex items-center gap-2.5 border-b border-line px-3.5 has-[input:focus-visible]:border-(--color-ring)">
                        <Search size={16} aria-hidden="true" className="shrink-0 text-fg-2" />
                        <input
                            ref={inputRef}
                            role="combobox"
                            aria-expanded="true"
                            aria-controls={listId}
                            aria-autocomplete="list"
                            aria-activedescendant={activeCommand ? optionId(activeCommand) : undefined}
                            aria-label="Search pages, sites, servers and actions"
                            aria-describedby={`${listId}-keys`}
                            value={query}
                            onChange={(event) => {
                                setQuery(event.target.value);
                                setPicked(null);
                                setWaiting(null);
                            }}
                            onKeyDown={onKeyDown}
                            placeholder="Search sites, servers and actions"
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
                                <X size={17} />
                                <span className="touch-only">Close</span>
                            </button>
                        </Tip>
                    </div>

                    {problem && (
                        <div className="border-b border-line px-1.5 py-0.5">
                            <SearchStatus rows={0} />
                        </div>
                    )}

                    <div
                        ref={listRef}
                        id={listId}
                        role="listbox"
                        aria-label="Results"
                        className="min-h-0 flex-auto overflow-y-auto overscroll-contain p-1.5"
                    >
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
                                                    selected &&
                                                        'bg-selected shadow-[inset_2px_0_0_var(--color-accent-fg)]',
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
                                                <span
                                                    title={command.label}
                                                    className="min-w-0 flex-auto truncate text-[13px]"
                                                >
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
                                                    <CornerDownLeft
                                                        size={14}
                                                        aria-hidden="true"
                                                        className="shrink-0 text-fg-2"
                                                    />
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
                        {loading && query.trim() && <ComingRows count={3} />}
                    </div>

                    <div
                        id={`${listId}-keys`}
                        className="max-lg:sr-only flex flex-wrap items-center gap-x-4 gap-y-1 border-t border-line bg-sunken px-3.5 py-2 font-mono text-[11px] text-fg-subtle"
                    >
                        {activeCommand?.site ? (
                            <>
                                <span>
                                    <kbd className={kbd}>↵</kbd> open
                                </span>
                                {deploy && (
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
                                    <kbd className={kbd}>esc</kbd> close
                                </span>
                            </>
                        )}
                        <span className="ml-auto" role="status">
                            {loading ? 'Loading sites and servers…' : plural(results.flat.length, 'result')}
                        </span>
                    </div>
                </div>
            )}
        </dialog>
    );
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
