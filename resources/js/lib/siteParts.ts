import type { InertiaLinkProps } from '@inertiajs/react';

import type { SiteDetail } from '@/types/models';
import type { SiteTab } from '@/types/pages';

import type { PlacePart } from './placeParts';
import { lookFor, siteStatus, type IconName, type StatusLook } from './status';

interface Part {
    label: string;
    icon: IconName;
    about: string;
    finds?: string;
    /** What it needs when it opens. */
    asks?: string[];
    /** What can change while it is open and nobody works on the site. */
    follows?: string[];
}

/** Its first card says one thing from all of these, so they have to be of one moment. */
const answersOfNow = ['site', 'pulse', 'outage', 'answers_day'];

const parts: Record<SiteTab, Part> = {
    overview: {
        label: 'Overview',
        icon: 'overview',
        about: 'Health, uptime and the last deploy',
        asks: ['what_changed', 'php_limit', 'app_news', 'env_keys', 'first_deploy', ...answersOfNow],
        // A deploy can start and end between two of these, so they ask for deploys too.
        follows: [
            ...answersOfNow,
            'uptime_days',
            'database_stopped',
            'what_changed',
            'where_it_stops',
            'failed_build',
            'app_news',
            'php_limit',
            'fleet',
            'deployments',
            'latest_steps',
            'releases_kept',
            'rollback_target',
            'daemons',
            'env_keys',
            'first_deploy',
        ],
    },
    deployments: {
        label: 'Deployments',
        icon: 'deploy',
        about: 'Releases, their logs and roll back',
        finds: 'commit build version history',
        asks: ['deployments', 'rollback_target'],
        follows: ['site', 'deployments', 'releases_kept', 'rollback_target', 'fleet'],
    },
    logs: {
        label: 'Logs',
        icon: 'logs',
        about: 'What the app writes, live',
        finds: 'errors output laravel',
        asks: ['app_output'],
    },
    environment: {
        label: 'Environment',
        icon: 'env',
        about: 'The .env file and object storage',
        finds: 'variables secrets keys s3 bucket',
        asks: ['env_keys', 'env_plain', 'env_next_build', 'env_left_out', 'storage_connections'],
    },
    database: {
        label: 'Database',
        icon: 'database',
        about: 'Size, tables and how to connect',
        finds: 'postgresql tunnel sql login user password',
        asks: ['database_logins'],
    },
    redis: {
        label: 'Redis',
        icon: 'layers',
        about: 'Fast memory for the cache and what your code keeps',
        finds: 'valkey cache memory session lock limit',
        asks: ['redis', 'redis_change', 'ssh_access'],
        follows: ['site', 'redis', 'redis_change', 'redis_now'],
    },
    backups: {
        label: 'Backups',
        icon: 'history',
        about: 'Schedule, copies and restore',
        finds: 'download test storage',
        asks: ['backups', 'database_choice'],
    },
    queue: {
        label: 'Queue',
        icon: 'worker',
        about: 'Workers and what else keeps running',
        finds: 'jobs scheduler processes daemons',
        asks: ['daemons', 'horizon'],
    },
    php: {
        label: 'PHP',
        icon: 'php',
        about: 'Version, memory, processes and limits',
        finds: 'memory_limit upload_max_filesize max_execution_time pm fpm version extension timeout',
        asks: ['php', 'php_values', 'php_extensions'],
    },
    protection: {
        label: 'Protection',
        icon: 'security',
        about: 'Scanners, and limits for each visitor',
        finds: 'waf firewall rate limit sign-in tries block refuse attack bots',
        asks: ['protection'],
        follows: ['site', 'protection', 'fleet'],
    },
    settings: {
        label: 'Settings',
        icon: 'settings',
        about: 'Domains, branch, SSH access, delete',
        finds: 'https certificate alias health check port branch user keys remove',
        // The dialog that removes the site names the last two.
        asks: ['domains', 'ssh_access', 'horizon', 'database_copy', 'instead_sites'],
    },
    // A page of the settings, so it has an address and no place in the menu.
    build: {
        label: 'Build',
        icon: 'deploy',
        about: 'Where it is built, commands and memory',
        asks: ['build'],
    },
};

const order = Object.keys(parts) as SiteTab[];

export const siteTabHref = (id: string, tab: SiteTab) => `/sites/${id}${tab === 'overview' ? '' : `/${tab}`}`;

/** What the page has to ask for again when a setup has changed the site. */
export const siteTabAsks = (tab: SiteTab): string[] => parts[tab].asks ?? [];

export const siteTabFollows = (tab: SiteTab): string[] => parts[tab].follows ?? [];

/** What a deploy, a setup or a removal changes, on every tab: also the fleet in the top bar. */
export const changesWhileWorking = [
    'env_keys',
    // Says which of these keys the build does not take, and the first commit with a frontend changes that.
    'env_left_out',
    'first_deploy',
    'domains',
    'ssh_access',
    'site',
    'deployments',
    'daemons',
    ...answersOfNow,
    'latest_steps',
    'setup_stage',
    'setup_php',
    'setup_database',
    'php',
    'php_values',
    'php_extensions',
    'protection',
    'database_host',
    'database_choice',
    'database_login_change',
    'redis',
    'redis_change',
    'horizon',
    'releases_kept',
    'rollback_target',
    'what_changed',
    'failed_build',
    'app_news',
    'app_output',
    'php_limit',
    'fleet',
];

export const siteTabLabel = (tab: SiteTab) => parts[tab].label;

/** The part that an address of this site opens, or null for another page. */
export function siteTabAt(id: string, href: string): SiteTab | null {
    const path = href.split(/[?#]/)[0];
    return order.find((tab) => siteTabHref(id, tab) === path) ?? null;
}

const titled = new RegExp(`(<title[^>]*>)(?:(?:${order.map((tab) => parts[tab].label).join('|')}) of )?`);

/** The tags that the server sent, with the title of another part: "Logs of shop". */
function headOf(tab: SiteTab, head: unknown): unknown {
    const words = tab === 'overview' ? '' : `${parts[tab].label} of `;
    return Array.isArray(head) ? head.map((tag) => String(tag).replace(titled, `$1${words}`)) : head;
}

/**
 * From one part to another of the same site: the page has what it needs, so it opens at once, and asks the server
 * only for what may have changed since. Inertia takes the title when the page opens, so it is there from the start.
 */
export function siteTabVisit(tab: SiteTab): Pick<InertiaLinkProps, 'component' | 'only' | 'pageProps'> {
    return {
        component: 'Sites/Show',
        only: ['tab', 'head', 'site', 'database_host', ...(parts[tab].asks ?? [])],
        pageProps: (current: Record<string, unknown>) => ({ ...current, tab, head: headOf(tab, current.head) }),
    };
}

/** The parts of a site's page, settings last. Each has an address of its own. */
export function siteParts(site: SiteDetail): PlacePart<SiteTab>[] {
    const {
        deploy = false,
        backup = false,
        restore_test = false,
        worker = false,
        protection = false,
    } = site.to_look_at ?? {};
    const problems: Partial<Record<SiteTab, number>> = {
        deployments: Number(deploy),
        environment: Number(site.environment_status === 'failed') + Number(site.app_key_kept ?? false),
        backups: Number(backup) + Number(restore_test),
        queue: Number(worker),
        protection: Number(protection),
    };
    return order
        .filter((tab) => tab !== 'build')
        .filter((tab) => tab !== 'php' || site.runtime === 'php')
        .filter((tab) => tab !== 'protection' || Boolean(site.protection))
        .map((tab) => {
            const value = problems[tab];
            return {
                tab,
                label: parts[tab].label,
                icon: parts[tab].icon,
                about: parts[tab].about,
                finds: parts[tab].finds,
                href: siteTabHref(site.id, tab),
                count: value ? { value, tone: 'warn', words: 'to look at' } : undefined,
            };
        });
}

/** The state of a site in a few words, for its menu. */
export function siteLook(site: SiteDetail): StatusLook {
    const look = lookFor(siteStatus, site.status);
    if (site.environment_status !== 'pending') return look;
    return { ...look, label: `${look.label} · environment pending`, tone: look.tone === 'ok' ? 'info' : look.tone };
}
