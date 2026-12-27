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
    ArrowLeft,
} from '@/components/icons';

import { previewDeploy } from './deploy/DeployDialog';
import { useFleetCounts } from '@/hooks/useFleetCounts';
import { usePermissions } from '@/hooks/usePermissions';
import { useTheme } from '@/hooks/useTheme';
import { cn } from '@/lib/cn';
import { firstLine } from '@/lib/commit';
import { enterDialog, leaveDialog } from '@/lib/dialogStack';
import { returnFocus, trapTab } from '@/lib/focus';
import { plural, shortSha } from '@/lib/format';
import {
    helpFor,
    hitsIn,
    looseHits,
    nameScore,
    normalise,
    serverParts,
    siteParts,
    typedWords,
    vocabulary,
    wordScore,
    type Vocabulary,
} from '@/lib/paletteWords';
import { loadSearchIndex, startSearchIndex, useSearchIndex } from '@/lib/searchIndex';
import { hasTab } from '@/lib/serverParts';
import { listedLook } from '@/lib/serverState';
import { lookFor, serverStatus, siteStatus, type Tone } from '@/lib/status';
import type { PublicId, SiteStatus } from '@/types/models';
import type { PaletteServer, PaletteSite } from '@/types/shared';

import { menu, useConnectionPages } from './AppSidebar';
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
 * With more than a few sites, "logs" or "restart" first asks which site.
 * Sites and servers come from the search index, which loads when this opens.
 */

type Group =
    | 'Recent'
    | 'Needs a look'
    | 'Go to'
    | 'Sites'
    | 'Servers'
    | 'Actions'
    | 'Which site?'
    | 'Which server?'
    | 'Nothing found';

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
    /** Only listed once something is typed. */
    typedOnly?: boolean;
    /** It stays open and asks which site or server this is for. */
    asks?: string;
    run: () => void;
}

/** One thing to do or see, on each site or on each server. */
interface PerItem {
    key: string;
    kind: 'site' | 'server';
    group: 'Go to' | 'Actions';
    /** "Restart the worker of": the name follows. */
    label: string;
    icon?: IconSource;
    words: Vocabulary;
    /** How many have it. */
    count: number;
    /** Its row for one of them. Made when it is shown: with 400 sites there would be thousands. */
    row: (id: PublicId) => Command | undefined;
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
                hint: [site?.domain, firstLine(str(deployment.message))].filter(Boolean).join(' · '),
                href: `/deployments/${deployment.id}`,
            });
        }
    }

    return { noteVisit, readRecents: () => history };
}

// ------------------------------------------------------------- matching

/** A page, an action, a site or a server, ready to compare with what is typed. */
interface Searchable {
    command: Command;
    words: Vocabulary;
    /** Of a site or a server. */
    named?: { id: PublicId; name: string; address: string };
}

/** How well a command fits every typed word; null when one of them finds nothing. */
function score({ words, named }: Searchable, typed: string[]): number | null {
    let total = 0;
    for (const word of typed) {
        const found = Math.max(wordScore(words, word), named ? nameScore(named.name, named.address, word) : 0);
        if (found === 0) return null;
        total += found;
    }
    return total;
}

/** The sites or servers with these words in their name, best first. */
function called(items: Searchable[], typed: string[], loose: boolean): Array<{ id: PublicId; best: number }> {
    return items
        .flatMap(({ named }) => {
            if (!named) return [];
            let total = 0;
            for (const word of typed) {
                const found =
                    nameScore(named.name, named.address, word) || (loose && looseHits(named.name, word) ? 0.5 : 0);
                if (found === 0) return [];
                total += found;
            }
            return { id: named.id, best: total };
        })
        .sort((a, b) => b.best - a.best);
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

const groupOrder: Group[] = ['Recent', 'Needs a look', 'Go to', 'Sites', 'Servers', 'Actions'];
/** With nothing typed, a long list of sites would bury the rest. */
const IDLE_LIMIT = 5;
/** Up to here each site gets its own row. With more, a row asks which one. */
const FEW = 5;
/** The visited sites under a row that asks. */
const VISITED = 3;

// ------------------------------------------------------------ site verbs

function deploySite(site: PaletteSite): void {
    previewDeploy(site.id);
}

/** Roll back through the site page's own confirm, which shows what will serve. */
function rollBackSite(site: PaletteSite): void {
    router.visit(`/sites/${site.id}?confirm=rollback`);
}

/** What can be done with, or seen of, each site or server. */
interface Verb<T> {
    key: string;
    group: PerItem['group'];
    /** The name follows. */
    label: string;
    icon: IconSource;
    keywords: string;
    hint?: (item: T) => string | undefined;
    /** Not every one has it. */
    has?: (item: T) => boolean;
    who?: 'manage' | 'deploy';
    run: (item: T) => void;
}

const siteVerbs: Array<Verb<PaletteSite>> = [
    {
        key: 'deploy',
        group: 'Actions',
        label: 'Deploy',
        icon: 'deploy',
        keywords: 'ship release',
        who: 'deploy',
        run: deploySite,
    },
    {
        key: 'rollback',
        group: 'Actions',
        label: 'Roll back',
        icon: 'rollback',
        keywords: 'revert undo previous release',
        who: 'deploy',
        run: rollBackSite,
    },
    {
        key: 'log',
        group: 'Actions',
        label: 'Open the last deploy of',
        icon: 'logs',
        keywords: 'log latest deployment',
        run: ({ id }) => router.visit(`/sites/${id}?open=latest`),
    },
    {
        key: 'restart-web',
        group: 'Actions',
        label: 'Restart the web server of',
        icon: 'restart',
        keywords: 'site app daemon process reboot',
        who: 'deploy',
        run: ({ id }) => router.visit(`/sites/${id}?confirm=restart-web`),
    },
    {
        key: 'restart-worker',
        group: 'Actions',
        label: 'Restart the worker of',
        icon: 'restart',
        keywords: 'queue daemon process',
        who: 'deploy',
        run: ({ id }) => router.visit(`/sites/${id}?confirm=restart-worker`),
    },
    {
        key: 'restart-all',
        group: 'Actions',
        label: 'Restart everything of',
        icon: 'restart',
        keywords: 'site web worker daemon processes all',
        who: 'deploy',
        run: ({ id }) => router.visit(`/sites/${id}?confirm=restart-all`),
    },
    {
        key: 'env',
        group: 'Actions',
        label: 'Environment of',
        icon: 'env',
        keywords: 'env keys secrets variables',
        run: ({ id }) => router.visit(`/sites/${id}/environment`),
    },
    {
        key: 'copy-domain',
        group: 'Actions',
        label: 'Copy the domain of',
        icon: Clipboard,
        keywords: 'copy clipboard',
        run: ({ domain }) => copyText(domain, domain),
    },
    {
        key: 'copy-sha',
        group: 'Actions',
        label: 'Copy the SHA of',
        icon: Clipboard,
        keywords: 'copy clipboard commit release sha',
        has: ({ release_sha }) => Boolean(release_sha),
        hint: ({ domain, release_sha }) => `${domain} · ${shortSha(release_sha)}`,
        run: ({ release_sha }) => copyText(release_sha ?? '', shortSha(release_sha)),
    },
    ...siteParts.map<Verb<PaletteSite>>(({ runtime, ...part }) => ({
        ...part,
        group: 'Go to',
        has: runtime ? (site) => site.runtime === runtime : undefined,
        run: ({ id }) => router.visit(`/sites/${id}${part.at}`),
    })),
];

const serverVerbs: Array<Verb<PaletteServer>> = [
    ...serverParts.map<Verb<PaletteServer>>(({ tab, manage, ...part }) => ({
        ...part,
        group: 'Go to',
        has: tab && ((server) => hasTab(tab, server.lists)),
        who: manage ? 'manage' : undefined,
        run: ({ id }) => router.visit(`/servers/${id}${part.at}`),
    })),
    {
        key: 'copy-ip',
        group: 'Actions',
        label: 'Copy the IP of',
        icon: Clipboard,
        keywords: 'clipboard address dns',
        has: ({ ip_address }) => Boolean(ip_address),
        run: ({ ip_address: ip = '' }) => copyText(ip, ip),
    },
    {
        key: 'copy-ssh',
        group: 'Actions',
        label: 'Copy the SSH command for',
        icon: Clipboard,
        keywords: 'clipboard terminal shell',
        has: ({ ip_address }) => Boolean(ip_address),
        hint: ({ ip_address = '', ssh_port }) => sshCommand(ip_address, ssh_port),
        run: ({ ip_address = '', ssh_port }) => copyText(sshCommand(ip_address, ssh_port), 'the SSH command'),
    },
];

function perItemOf<T extends PaletteSite | PaletteServer>(
    kind: PerItem['kind'],
    verbs: Array<Verb<T>>,
    items: Map<PublicId, T>,
    allowed: (who: Verb<T>['who']) => boolean,
    hintOf: (item: T) => string | undefined,
): PerItem[] {
    return verbs
        .filter(({ who }) => allowed(who))
        .map(({ key, group, label, icon, keywords, has, hint = hintOf, run }) => ({
            key: `${kind}-${key}`,
            kind,
            group,
            label,
            icon,
            words: vocabulary(label, `${key} ${keywords}`),
            count: has ? [...items.values()].filter(has).length : items.size,
            row: (id: PublicId) => {
                const item = items.get(id);
                if (!item || (has && !has(item))) return undefined;
                return {
                    id: `${key}-${id}`,
                    group,
                    label: `${label} ${item.name}`,
                    hint: hint(item),
                    icon,
                    run: () => run(item),
                };
            },
        }))
        .filter(({ count }) => count > 0);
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
        return () => void (dialog && leaveDialog(dialog));
    }, []);

    // Close when a visit starts somewhere else (a link outside, the back button), not when the page polls.
    useEffect(() => router.on('start', ({ detail: { visit } }) => void (isOpen && !visit.async && setOpen(false))), []);

    const { commands, perItem } = useMemo<{ commands: Searchable[]; perItem: PerItem[] }>(() => {
        if (!open) {
            return { commands: [], perItem: [] };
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
            ['does not answer', (server: PaletteServer) => server.unreachable],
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
            ...menu.map<Command>((link) => ({
                id: `go-${link.href}`,
                group: 'Go to',
                label: link.label,
                icon: link.icon,
                keywords: link.keywords,
                shortcut: link.keys,
                run: visit(link.href),
            })),
            ...connectionPages.map<Command>((page) => ({
                id: `go-${page.href}`,
                group: 'Go to',
                label: page.label,
                icon: page.icon,
                keywords: page.keywords,
                shortcut: page.keys,
                typedOnly: true,
                run: visit(page.href),
            })),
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
                label: 'Make a token for an AI client',
                icon: 'ssh-key',
                keywords: 'mcp api key new create agent',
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
            {
                id: 'change-password',
                group: 'Actions',
                label: 'Change your password',
                icon: 'https',
                typedOnly: true,
                run: visit('/settings/profile#password'),
            },
            {
                id: 'invite',
                group: 'Actions',
                label: 'Invite someone',
                icon: Users,
                keywords: 'member user people team add new',
                typedOnly: true,
                run: visit('/settings/team'),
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
                keywords: `${projectNames.get(site.project_id) ?? ''} ${serverName} ${look?.label ?? ''} ${site.runtime ?? ''}`,
                site,
                run: visit(`/sites/${site.id}`),
            });
        }

        for (const server of servers.values()) {
            const look = server.unreachable || server.status ? listedLook(server) : null;
            list.push({
                id: `server-${server.id}`,
                group: 'Servers',
                label: server.name,
                hint: [server.ip_address, look && look.tone !== 'ok' ? look.label.toLowerCase() : null]
                    .filter(Boolean)
                    .join(' · '),
                tone: look?.tone ?? 'neutral',
                run: visit(`/servers/${server.id}`),
            });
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
            keywords: 'sign out logout',
            typedOnly: true,
            run: () => router.post('/logout'),
        });
        const allowed = ({ id }: Command) => {
            return manage || !['new-server', 'new-site', 'new-token', 'add-channel', 'invite'].includes(id);
        };
        const may = (who?: 'manage' | 'deploy') => !who || (who === 'manage' ? manage : deploy);
        return {
            commands: list.filter(allowed).map((command) => {
                const id =
                    command.group === 'Sites' || command.group === 'Servers'
                        ? command.id.slice(command.id.indexOf('-') + 1)
                        : null;
                const address = (id && (sites.get(id)?.domain ?? servers.get(id)?.ip_address)) || '';
                return {
                    command,
                    // Of a site or a server, the words around the name count, not those in it.
                    words: vocabulary(
                        id ? '' : command.label,
                        `${id ? '' : (command.hint ?? '')} ${command.keywords ?? ''}`,
                    ),
                    named: id ? { id, name: normalise(command.label), address: normalise(address) } : undefined,
                };
            }),
            perItem: [
                ...perItemOf('site', siteVerbs, sites, may, ({ domain }) => domain),
                ...perItemOf('server', serverVerbs, servers, may, ({ ip_address }) => ip_address),
            ],
        };
    }, [open, index, setTheme, theme, recents, teams, team, projects, manage, deploy, connectionPages]);

    const asked = asking ? perItem.find(({ key }) => key === asking.key) : undefined;

    const results = useMemo(() => {
        const typed = query.trim();
        const words = typedWords(typed);
        const items = {
            site: commands.filter(({ command }) => command.group === 'Sites'),
            server: commands.filter(({ command }) => command.group === 'Servers'),
        };
        // Every page and action of a kind asks for the same names.
        const calls = new Map<string, ReturnType<typeof called>>();
        const calledOnce = (kind: PerItem['kind'], typed: string[], loose: boolean) => {
            const key = [kind, loose, ...typed].join(' ');
            let found = calls.get(key);
            if (!found) calls.set(key, (found = called(items[kind], typed, loose)));
            return found;
        };
        /** "server backups": the word says which kind, unless something is called that. */
        const saysKind = (kind: PerItem['kind'], word: string) =>
            (word === kind || word === `${kind}s`) && calledOnce(kind, [word], false).length === 0;
        const visited = (kind: PerItem['kind']) =>
            recents.filter((item) => item.kind === kind).map((item) => item.key.slice(kind.length + 1));

        if (asked) {
            const group = asked.kind === 'site' ? 'Which site?' : 'Which server?';
            const all = items[asked.kind];
            let found = called(all, words, false).map(({ id }) => id);
            const loose = found.length === 0;
            if (loose) found = called(all, words, true).map(({ id }) => id);
            const order = words.length > 0 ? found : [...new Set([...visited(asked.kind), ...found])];
            const plain = new Map(all.map(({ command, named }) => [named?.id, command]));
            const choices = order.flatMap((id) => {
                const [row, item] = [asked.row(id), plain.get(id)];
                return row && item ? { ...item, id: `ask-${row.id}`, group, run: row.run } : [];
            }) as Command[];
            const shown = choices.slice(0, 50);
            return {
                sections: [
                    { group: group as Group, items: shown, coming: 0, more: choices.length - shown.length, best: 0 },
                ],
                flat: shown,
                hits: new Map(shown.map((item) => [item.id, hitsIn(item.label, words, loose)])),
                help: [],
            };
        }

        const troubled = fleet.down + fleet.serversUnreachable + fleet.serversFailed + fleet.deploying;
        // What the idle list will hold once the sites are here: its rows are kept free, so nothing jumps.
        const expected: Partial<Record<Group, number>> =
            loading && !typed ? { 'Needs a look': troubled, Sites: fleet.sites, Servers: fleet.servers ?? 0 } : {};
        const hits = new Map<string, Set<number>>();
        const matched: Array<{ command: Command; best: number }> = [];
        const add = (command: Command, best: number, loose = false) => {
            matched.push({ command, best });
            if (words.length > 0) hits.set(command.id, hitsIn(command.label, words, loose));
        };

        for (const entry of commands) {
            const { command } = entry;
            if (words.length === 0) {
                if (!command.typedOnly) add(command, 1);
                continue;
            }
            // They don't repeat what the full lists show when typing.
            if (command.group === 'Recent' || command.group === 'Needs a look') continue;
            const best = score(entry, words);
            if (best !== null) add(command, best);
        }

        /** "restart shop": some words name the action, the others the site. */
        const addPerItem = (loose: boolean) => {
            for (const entry of perItem) {
                const rest: string[] = [];
                let best = 0;
                for (const word of words) {
                    const found = wordScore(entry.words, word);
                    if (found === 0 && !saysKind(entry.kind, word)) rest.push(word);
                    best += found;
                }
                if (best === 0) continue;
                if (rest.length > 0) {
                    for (const { id, best: name } of calledOnce(entry.kind, rest, loose).slice(0, IDLE_LIMIT)) {
                        const row = entry.row(id);
                        if (row) add(row, best + name, loose);
                    }
                } else if (entry.count <= FEW) {
                    for (const { named } of items[entry.kind]) {
                        const row = named && entry.row(named.id);
                        if (row) add(row, best);
                    }
                } else {
                    add(
                        {
                            id: `asks-${entry.key}`,
                            group: entry.group,
                            label: `${entry.label}…`,
                            hint: entry.kind === 'site' ? 'choose a site' : 'choose a server',
                            icon: entry.icon,
                            asks: entry.key,
                            run: () => {},
                        },
                        best,
                    );
                    for (const id of visited(entry.kind).slice(0, VISITED)) {
                        const row = entry.row(id);
                        if (row) add({ ...row, hint: 'opened before' }, best - 0.5);
                    }
                }
            }
        };
        if (words.length > 0) {
            addPerItem(false);
            const [only, ...others] = matched;
            const id =
                only && others.length === 0 && commands.find(({ command }) => command === only.command)?.named?.id;
            if (id) {
                // The one site or server that is meant: also what can be done with it.
                for (const entry of perItem) {
                    const row = entry.row(id);
                    if (row) add(row, 0);
                }
            }
        }
        const help = helpFor(words);
        if (words.length > 0 && matched.length === 0 && help.length === 0) {
            addPerItem(true);
            for (const kind of ['site', 'server'] as const) {
                const plain = new Map(items[kind].map(({ command, named }) => [named?.id, command]));
                for (const { id, best } of calledOnce(kind, words, true)) add(plain.get(id)!, best, true);
            }
        }

        let grouped = groupOrder
            .map((group) => {
                const items = matched.filter(({ command }) => command.group === group);
                if (words.length > 0) items.sort((a, b) => b.best - a.best);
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
                    best: items[0]?.best ?? 0,
                    items: items.slice(0, limit).map(({ command }) => command),
                    coming: Math.min(expected[group] ?? 0, limit),
                    more: Math.max((expected[group] ?? items.length) - limit, 0),
                };
            })
            .filter((section) => section.items.length + section.coming > 0);
        if (words.length > 0) grouped.sort((a, b) => b.best - a.best);

        if (grouped.length === 0 && typed && index) {
            const domainish = typed.toLowerCase().replace(/\s+/g, '');
            const suggestSite = manage && /^[a-z0-9-]+(?:\.[a-z0-9-]+)+$/.test(typed.toLowerCase());
            const group = help.length > 0 ? 'Go to' : 'Nothing found';
            grouped = [
                {
                    group,
                    best: 0,
                    coming: 0,
                    more: 0,
                    items: [
                        suggestSite
                            ? {
                                  id: 'create-site-for',
                                  group,
                                  label: 'Create a site',
                                  run: () => router.visit(`/sites/create?domain=${encodeURIComponent(domainish)}`),
                              }
                            : {
                                  id: 'search-diary-for',
                                  group,
                                  label: help.length > 0 ? `Search the diary for “${typed}”` : 'Search the diary',
                                  icon: 'diary',
                                  run: () => router.visit(`/audit?q=${encodeURIComponent(typed)}`),
                              },
                    ],
                },
            ];
        }
        return { sections: grouped, flat: grouped.flatMap((section) => section.items), hits, help };
    }, [commands, perItem, asked, recents, query, manage, index, loading, fleet]);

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
    const mod = typeof navigator !== 'undefined' && isApple() ? '⌘' : 'Ctrl';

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
                        {activeCommand?.id !== 'search-diary-for' && <HelpLines lines={results.help} />}
                        {loading && query.trim() && <ComingRows count={3} />}
                    </div>

                    <div
                        id={`${listId}-keys`}
                        className="max-lg:sr-only flex flex-wrap items-center gap-x-4 gap-y-1 border-t border-line bg-sunken px-3.5 py-2 font-mono text-[11px] text-fg-subtle"
                    >
                        {activeCommand?.site && !asked ? (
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
                                    <kbd className={kbd}>esc</kbd> {asked ? 'back' : 'close'}
                                </span>
                            </>
                        )}
                        <span className="ml-auto" role="status">
                            {loading ? 'Loading sites and servers…' : plural(results.flat.length, 'result')}
                            {results.help.length > 0 && <span className="sr-only">. {results.help.join(' ')}</span>}
                        </span>
                    </div>
                </div>
            )}
        </dialog>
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
