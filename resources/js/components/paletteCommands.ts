import { router } from '@inertiajs/react';

import { Clipboard, LogOut, Monitor, Moon, Plus, SunMoon, Sun, Users } from '@/components/icons';
import type { ThemeChoice } from '@/hooks/useTheme';
import { shortSha } from '@/lib/format';
import { searchable, type Command, type PerItem, type Recent } from '@/lib/paletteResults';
import { serverParts, siteParts, vocabulary } from '@/lib/paletteWords';
import { hasTab } from '@/lib/serverParts';
import { listedLook } from '@/lib/serverState';
import { lookFor, siteStatus } from '@/lib/status';
import type { PublicId, SiteStatus } from '@/types/models';
import type { PaletteIndex, PaletteServer, PaletteSite, SharedProps } from '@/types/shared';

import { menu, type useConnectionPages } from './navigation';
import { previewDeploy } from './deploy/DeployDialog';
import type { IconSource } from './Icon';
import { copyText, sshCommand } from './Ident';
import { settingsPages } from './SettingsNav';
import { notify } from './Toast';

export function deploySite(site: PaletteSite): void {
    previewDeploy(site.id);
}

/** Roll back through the site page's own confirm, which shows what will serve. */
export function rollBackSite(site: PaletteSite): void {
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
    who?: PerItem['who'];
    run: (item: T) => void;
}

const canRun = (site: PaletteSite) => site.runtime !== 'unknown';

const siteVerbs: Array<Verb<PaletteSite>> = [
    {
        key: 'deploy',
        group: 'Actions',
        label: 'Deploy',
        icon: 'deploy',
        keywords: 'ship release',
        who: 'deploy',
        has: canRun,
        run: deploySite,
    },
    {
        key: 'rollback',
        group: 'Actions',
        label: 'Roll back',
        icon: 'rollback',
        keywords: 'revert undo previous release',
        who: 'deploy',
        has: canRun,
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
        has: canRun,
        run: ({ id }) => router.visit(`/sites/${id}?confirm=restart-web`),
    },
    {
        key: 'restart-worker',
        group: 'Actions',
        label: 'Restart the worker of',
        icon: 'restart',
        keywords: 'queue daemon process',
        who: 'deploy',
        has: canRun,
        run: ({ id }) => router.visit(`/sites/${id}?confirm=restart-worker`),
    },
    {
        key: 'restart-all',
        group: 'Actions',
        label: 'Restart everything of',
        icon: 'restart',
        keywords: 'site web worker daemon processes all',
        who: 'deploy',
        has: canRun,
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
    hintOf: (item: T) => string | undefined,
): PerItem[] {
    return verbs
        .map(({ key, group, label, icon, keywords, who, has, hint = hintOf, run }) => ({
            key: `${kind}-${key}`,
            kind,
            who,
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

interface PaletteProps extends Pick<SharedProps, 'team' | 'projects'> {
    teams: NonNullable<SharedProps['teams']>;
    connectionPages: ReturnType<typeof useConnectionPages>;
    theme: ThemeChoice;
    setTheme: (next: ThemeChoice) => void;
    recents: Recent[];
    index: PaletteIndex | null;
}

const visit = (href: string) => () => router.visit(href);

export function paletteCommands({
    index,
    recents,
    connectionPages,
    projects,
    theme,
    setTheme,
    teams,
    team,
}: PaletteProps) {
    const sites = new Map(index?.sites.map((site) => [site.id, site]));
    const servers = new Map(index?.servers.map((server) => [server.id, server]));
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

    addNeedsALook(list, sites, servers);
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

    addSites(list, sites, servers, projects);
    addServers(list, servers);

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
    return {
        commands: searchable(list, sites, servers),
        perItem: [
            ...perItemOf('site', siteVerbs, sites, ({ domain }) => domain),
            ...perItemOf('server', serverVerbs, servers, ({ ip_address }) => ip_address),
        ],
    };
}

function addNeedsALook(list: Command[], sites: Map<PublicId, PaletteSite>, servers: Map<PublicId, PaletteServer>) {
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
}

function addSites(
    list: Command[],
    sites: Map<PublicId, PaletteSite>,
    servers: Map<PublicId, PaletteServer>,
    projects: SharedProps['projects'],
) {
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
}

function addServers(list: Command[], servers: Map<PublicId, PaletteServer>) {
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
}
