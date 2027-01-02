import type { DatabasePlace } from '@/components/database/DatabaseChoice';
import type { SiteSettingsValue } from '@/components/SiteSettingsFields';
import { checkUserName } from '@/components/SiteUser';
import type { BuildsOn, PublicId, Runtime, ServerOption } from '@/types/models';
import type { SiteCreatePageProps } from '@/types/pages';

import type { NewDatabase } from './databaseChoice';
import { checkDomain, checkPath, checkPort, checkRequired, compact, type Errors } from './validate';

export interface SiteForm extends SiteSettingsValue {
    server_id: PublicId;
    project_id?: PublicId | null;
    /** Where the database is. A file is always with the site, and then it stays what it was. */
    database: DatabasePlace;
    database_server_id: string | null;
    /** Empty: the one that Sokmo suggests for the app. */
    database_kind: NewDatabase | null;
    /** Only for a program that its server does not have yet. */
    database_version: string | null;
    user_name: string | null;
    /** The database has the same name. */
    database_user: string | null;
    share_with: string | null;
    name: string | null;
    domain: string;
    repository: string;
    branch: string;
    /** Empty until Sokmo or a person knows it. */
    runtime: Runtime | null;
    binary_name: string;
    /** Only for PHP. Empty: the suggested one. */
    php_version: string | null;
    /** Empty: the backend picks the next free port from 8001. */
    port: number | '';
    /** Empty: the one Sokmo suggests for the app. */
    health_path: string | null;
    /** Empty: the place that Sokmo suggests. Only for PHP. */
    builds_on: BuildsOn | null;
    /** Empty: what Sokmo suggests for the app. */
    redis: boolean | null;
}

export type SiteField = Exclude<keyof SiteForm, keyof SiteSettingsValue>;

export type SiteAnswers = SiteForm & { health_path: string };

/** What is wrong with the answers, by field. */
export function checkSite(data: SiteAnswers, server: ServerOption | undefined, reserved: string[]): Errors<SiteField> {
    return compact<SiteField>({
        server_id:
            data.server_id === ''
                ? 'Pick the server this site runs on.'
                : data.runtime === 'php'
                  ? server?.php_problem
                  : undefined,
        database_kind:
            data.database !== 'none' && !data.database_kind
                ? 'Choose a database, or open “A database somewhere else, or none”.'
                : undefined,
        domain: checkDomain(data.domain),
        user_name:
            data.share_with === null && data.user_name !== null
                ? checkUserName(data.user_name, server?.taken_names ?? [], reserved)
                : undefined,
        share_with:
            data.share_with !== null && !server?.site_users?.some((user) => user.id === data.share_with)
                ? 'Choose a Linux user of this server, or make a new one.'
                : undefined,
        repository: checkRequired(data.repository, 'a GitHub repository'),
        branch: checkRequired(data.branch, 'the branch to deploy, like main'),
        runtime: data.runtime ? undefined : 'Choose what this app is built with.',
        binary_name:
            data.runtime === 'php'
                ? undefined
                : checkRequired(data.binary_name, 'the name of the binary your CI builds'),
        php_version:
            data.runtime === 'php' && !data.php_version ? 'Choose the PHP version this site runs on.' : undefined,
        port: data.runtime === 'php' ? undefined : checkPort(data.port, { min: 1024, max: 65535 }),
        health_path: checkPath(data.health_path),
    });
}

export const databaseFields = [
    'database',
    'database_server_id',
    'database_kind',
    'database_version',
    'database_user',
] as const;

/** Servers without a status come from an older backend and are taken as ready. */
export function isReady(server: Pick<ServerOption, 'status' | 'unreachable'>): boolean {
    return !server.unreachable && (server.status ?? 'ready') === 'ready';
}

type Silent = Pick<ServerOption, 'name' | 'unreachable'>;

/** Only when one of them is silent. Whether another one could be used is for the caller to know. */
export function noAnswer(servers: Silent[]) {
    const silent = servers.filter((server) => server.unreachable);
    if (!silent.length) return undefined;
    return silent.length === 1
        ? `${silent[0].name} does not answer now. Try again when it does.`
        : 'None of the servers for this site answers now. Try again when one does.';
}

/** Why no database program can be chosen, on its card and when the form is sent. */
export function noDatabase(silentHosts: Silent[]) {
    if (!silentHosts.length) return undefined;
    const [{ name }, another] = silentHosts;
    return another
        ? {
              card: 'No database server answers now.',
              form: 'Wait until a database server answers, or choose another place for the database.',
          }
        : {
              card: `${name} does not answer now.`,
              form: `Wait until ${name} answers, or choose another place for the database.`,
          };
}

/** "acme/shop-api" → "shop-api". */
export function binaryFromRepository(repository: string): string {
    const name = repository.split('/').pop() ?? '';
    return name
        .replace(/\.git$/, '')
        .replace(/[^a-zA-Z0-9_-]/g, '-')
        .replace(/^-+/, '')
        .slice(0, 64);
}

export function slugify(raw: string) {
    return raw
        .replace(/[^a-zA-Z0-9]+/g, '-')
        .replace(/^-|-$/g, '')
        .toLowerCase();
}

export function suggestSiteName(raw: string, taken: Map<string, string>) {
    const slug = slugify(raw);
    const base = !slug ? 'site' : slug.length === 1 || /^[0-9]/.test(slug) ? 'site-' + slug : slug;
    for (let i = 1; ; i++) {
        const suffix = i === 1 ? '' : '-' + i;
        const name = base.slice(0, 40 - suffix.length).replace(/-$/, '') + suffix;
        if (!taken.has(name)) return name;
    }
}

export function checkSiteName(name: string, taken: Map<string, string>) {
    if (name.length < 2 || name.length > 40) return 'Use 2–40 characters for the site name.';
    if (!/^[a-z]/.test(name)) return 'Start the site name with a letter.';
    const reason = taken.get(name);
    if (reason) return `${reason} Try ${suggestSiteName(name, taken)}.`;
}

/** The names that a new site cannot have, each with its reason. */
export function takenSiteNames(
    server: ServerOption | undefined,
    { site_names, reserved_slugs }: Pick<SiteCreatePageProps, 'site_names' | 'reserved_slugs'>,
) {
    const taken = new Map<string, string>();
    for (const slug of server?.taken_slugs ?? []) {
        taken.set(slug, 'Another site on this server still uses this folder and unit name.');
    }
    for (const name of site_names) taken.set(name, 'This name is already taken in this workspace.');
    for (const name of reserved_slugs) taken.set(name, 'This site name is reserved.');
    return taken;
}
