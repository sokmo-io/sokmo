import { useMemo } from 'react';

import { usePermissions } from '@/hooks/usePermissions';
import type { IconName } from '@/lib/status';
import { settingsPages } from './SettingsNav';

export type Hint = 'sites' | 'servers';

interface NavLink {
    label: string;
    href: string;
    icon: IconName;
    /** URL prefixes that mark this link as the current page. */
    match: string[];
    /** Which status hint and count this link carries. */
    hint?: Hint;
    /** Its G-then-X shortcut. */
    keys?: string;
    /** Extra words that find it in search. */
    keywords?: string;
    /** Only owners and admins may open it. */
    requiresManage?: boolean;
}

/** What is connected, each on its own page below Connections. Search finds them by name. */
const connectionPages: Omit<NavLink, 'match'>[] = [
    {
        label: 'GitHub',
        href: '/github',
        icon: 'github',
        keys: 'g h',
        keywords: 'github app webhook repositories install integrations',
        requiresManage: true,
    },
    {
        label: 'Storage',
        href: '/storage',
        icon: 'backup',
        keys: 'g b',
        keywords: 's3 bucket object storage files endpoint access key integrations',
    },
    {
        label: 'AI clients',
        href: '/agents',
        icon: 'agent',
        keys: 'g a',
        keywords: 'agents mcp token api ai assistant integrations',
    },
];

export const groups: NavLink[][] = [
    [{ label: 'Overview', href: '/', icon: 'overview', match: [], keys: 'g o', keywords: 'home dashboard' }],
    [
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
            label: 'Deployments',
            href: '/deployments',
            icon: 'release',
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
    [
        {
            label: 'Status pages',
            href: '/status-pages',
            icon: 'health',
            match: ['/status-pages'],
            keywords: 'public uptime monitoring incident outage visitor badge',
        },
        {
            label: 'Notifications',
            href: '/notifications',
            icon: 'bell',
            match: ['/notifications'],
            keywords: 'alert email slack discord telegram webhook notify channel monitoring',
        },
        {
            label: 'Diary',
            href: '/audit',
            icon: 'diary',
            match: ['/audit'],
            keys: 'g d',
            keywords: 'audit log history activity',
        },
    ],
    [
        {
            label: 'Connections',
            href: '/connections',
            icon: 'link',
            match: ['/connections', ...connectionPages.map((page) => page.href)],
            keywords: 'integrations services accounts digitalocean',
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
];

/** Every page of the menu, in order. */
export const menu = groups.flat();

/** A page of its own in the menu, not one below it. */
export function isMenuPage(path: string): boolean {
    return menu.some((link) => link.href === path);
}

export function isCurrent(link: NavLink, path: string): boolean {
    if (link.href === '/') {
        return path === '/';
    }
    return link.match.some((prefix) => path === prefix || path.startsWith(`${prefix}/`));
}

/** The pages below Connections that this person may open. */
export function useConnectionPages() {
    const { manage } = usePermissions();
    return useMemo(() => connectionPages.filter((page) => manage || !page.requiresManage), [manage]);
}

/** The phone's tabs. More holds the rest. */
export const mainTabs = menu.filter((link) => ['/', '/sites', '/servers', '/deployments'].includes(link.href));
