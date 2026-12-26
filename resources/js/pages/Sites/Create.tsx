import { partName, runtimeName } from '@/components/icons/Chips';
import { Context, FormLayout } from '@/layouts/FormLayout';
import { ActionBar } from '@/components/ActionBar';
import { useForm, usePage } from '@inertiajs/react';
import { useEffect, useRef, useState, type FormEvent } from 'react';

import {
    RepositoryPicker,
    GitHubError,
    DnsHelp,
    useLookup,
    temporaryAddress,
    type Repository,
} from '@/components/SiteSource';
import {
    AppPicture,
    BranchChanges,
    CardFoot,
    FindingCell,
    FindingsLoading,
    FolderAppList,
    LookedFor,
    Need,
    OtherAppList,
    PhpField,
    Stopped,
    WhatSokmoRuns,
    wide,
} from '@/components/RepositoryFindings';
import { ServerRoom } from '@/components/ServerRoom';
import { SitePlan } from '@/components/SitePlan';
import { DatabaseChoice, type DatabasePlace } from '@/components/database/DatabaseChoice';
import { MemoryCard } from '@/components/database/Memory';
import { WorkflowHelp } from '@/components/WorkflowHelp';
import { NewSiteBuild } from '@/components/build/NewSiteBuild';
import {
    anyPhp,
    atAGlance,
    cannotRun,
    changedWithBranch,
    findings,
    healthPath,
    keysToAdd,
    listed,
    lookedFor,
    notLaravel,
    phpNeeds,
    phpReason,
    whyNot,
    type Detection,
    type FilledIn,
} from '@/lib/findings';
import {
    chosenDatabase,
    databaseCard,
    databaseWarning,
    newDatabaseNames,
    offeredDatabases,
    programsFor,
    suggestedDatabase,
    type NewDatabase,
} from '@/lib/databaseChoice';
import { buildRefusal, suggestedPlace } from '@/lib/build';
import { memoryWith, programNames } from '@/lib/databasePrograms';
import { roomiest } from '@/lib/serverRoom';
import { checkUserName, DatabaseUser, suggestUser, SiteUser } from '@/components/SiteUser';
import { Alert, ChevronRight, Key } from '@/components/icons';
import { Icon, type IconSource } from '@/components/Icon';
import { plural } from '@/lib/format';
import { kindName } from '@/lib/kinds';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { Choice, Field, TextInput } from '@/components/Field';
import { PageHeader } from '@/components/PageHeader';
import {
    hasSettingsError,
    SiteNameField,
    SiteSettingsFields,
    type SiteSettingsValue,
} from '@/components/SiteSettingsFields';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { useQueryParam } from '@/hooks/useQueryParam';
import { checkDomain, checkPath, checkPort, checkRequired, compact, domainFrom, type Errors } from '@/lib/validate';
import type { BuildsOn, PublicId, Runtime, ServerOption } from '@/types/models';
import type { SiteCreatePageProps } from '@/types/pages';
import { named, Picker } from '@/components/Picker';

interface SiteForm extends SiteSettingsValue {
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
}

type SiteField = Exclude<keyof SiteForm, keyof SiteSettingsValue>;

type Values = SiteForm & { health_path: string };

function check(data: Values, server: ServerOption | undefined, reserved: string[]): Errors<SiteField> {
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

const databaseFields = [
    'database',
    'database_server_id',
    'database_kind',
    'database_version',
    'database_user',
] as const;

/** Servers without a status come from an older backend and are taken as ready. */
function isReady(server: ServerOption): boolean {
    return server.status === undefined || server.status === null || server.status === 'ready';
}

const serverState: Record<string, string> = {
    waiting: 'Waiting for setup',
    provisioning: 'still setting up',
    failed: 'setup failed',
};

/** "acme/shop-api" → "shop-api". */
function binaryFromRepository(repository: string): string {
    const name = repository.split('/').pop() ?? '';
    return name
        .replace(/\.git$/, '')
        .replace(/[^a-zA-Z0-9_-]/g, '-')
        .replace(/^-+/, '')
        .slice(0, 64);
}

function slugify(raw: string) {
    return raw
        .replace(/[^a-zA-Z0-9]+/g, '-')
        .replace(/^-|-$/g, '')
        .toLowerCase();
}

function suggestSiteName(raw: string, taken: Map<string, string>) {
    const slug = slugify(raw);
    const base = !slug ? 'site' : slug.length === 1 || /^[0-9]/.test(slug) ? 'site-' + slug : slug;
    for (let i = 1; ; i++) {
        const suffix = i === 1 ? '' : '-' + i;
        const name = base.slice(0, 40 - suffix.length).replace(/-$/, '') + suffix;
        if (!taken.has(name)) return name;
    }
}

function checkSiteName(name: string, taken: Map<string, string>) {
    if (name.length < 2 || name.length > 40) return 'Use 2–40 characters for the site name.';
    if (!/^[a-z]/.test(name)) return 'Start the site name with a letter.';
    const reason = taken.get(name);
    if (reason) return `${reason} Try ${suggestSiteName(name, taken)}.`;
}

/** What a new PHP site means for the server: nothing, an installation first, no room, or that it cannot go there. */
function PhpOnServer({ server, version }: { server: ServerOption; version: string | null }) {
    const warning = server.php_problem ?? server.php_full;
    if (warning)
        return (
            <p role="status" className="flex items-start gap-2 text-xs leading-5 text-fg-2">
                <Alert size={16} aria-hidden="true" className="mt-0.5 shrink-0 text-attention-fg" />
                <span className="min-w-0 [overflow-wrap:anywhere]">{warning}</span>
            </p>
        );
    if (!version || server.php_versions?.includes(version)) return null;
    return (
        <p className="max-w-2xl text-xs leading-relaxed text-fg-muted [overflow-wrap:anywhere]">
            The setup installs PHP {version} on {server.name} first, unless it is there. That takes about a minute.
        </p>
    );
}

function TryAgain({ onClick }: { onClick: () => void }) {
    return (
        <Button variant="default" size="sm" className="shrink-0" onClick={onClick}>
            Try again
        </Button>
    );
}

/** An answer that is known already, with the way to change it. */
function Known({
    id,
    name,
    icon,
    change,
    onChange,
}: {
    id?: string;
    name: string;
    icon: IconSource;
    change: string;
    onChange: () => void;
}) {
    return (
        <div className="flex min-h-10 min-w-0 items-center gap-2.5 rounded-lg border border-line bg-subtle py-1.5 pr-1.5 pl-3">
            <Icon name={icon} size={16} className="shrink-0 text-fg-2" />
            <span className="min-w-0 flex-1 truncate text-ui font-medium text-fg" title={name}>
                {name}
            </span>
            <Button
                id={id}
                type="button"
                size="sm"
                variant="invisible"
                aria-label={`${name}. ${change}`}
                onClick={onChange}
            >
                Change
            </Button>
        </div>
    );
}

export default function SitesCreate({
    servers,
    has_database_servers,
    database_servers: hosts = [],
    github_connected,
    php: phpDefaults,
    new_programs,
    reserved_names,
    site_names,
    reserved_slugs,
}: SiteCreatePageProps) {
    const { projects = [] } = usePage().props;
    const showProject = projects.length > 1;
    const wantedProject = useQueryParam('project');
    const wanted = useQueryParam('server') ?? '';
    // ⌘K's "Create a site for '…'" passes what was typed.
    const typedDomain = (useQueryParam('domain') ?? '').trim().toLowerCase();
    // A site can only go on a ready server; never preselect one that is setting up or failed.
    const ready = servers.filter(isReady);
    const fromServer = ready.find((server) => server.id === wanted);
    // "Add a database" on a server that keeps databases for others.
    const wantedHost = useQueryParam('database_server');
    const fromHost = hosts.find((host) => host.id === wantedHost);
    // Only a server of the same project can use it.
    const near = fromHost ? ready.filter((server) => server.project_id === fromHost.project_id) : ready;
    const preselected: PublicId = fromServer?.id ?? (near.length === 1 ? near[0].id : '');
    /** Asks for a server that the page before this one had named. */
    const [otherServer, setOtherServer] = useState(false);
    const [changing, setChanging] = useState<{ app?: boolean; program?: boolean }>({});
    const [detailsOpen, setDetailsOpen] = useState(false);
    /** The place in the repository that a person describes without Sokmo. */
    const [byHandAt, setByHandAt] = useState<string | null>(null);
    const [chosenFolder, setChosenFolder] = useState<string | null>(null);
    const [runtimeTouched, setRuntimeTouched] = useState(false);
    const [binaryTouched, setBinaryTouched] = useState(false);

    function hostsFor(id: string) {
        const app = ready.find((s) => s.id === id);
        if (!app) return [];
        const own = (db: { id: string }) => db.id === app.database_server_id;
        return hosts.filter((db) => db.project_id === app.project_id).toSorted((a, b) => +own(b) - +own(a));
    }

    function defaults(id: string) {
        const near = hostsFor(id);
        const chosen = near.find((host) => host.id === fromHost?.id);
        const remote = chosen !== undefined || ready.find((s) => s.id === id)?.role === 'app';
        return {
            database: remote ? ('server' as const) : ('local' as const),
            database_server_id: remote ? ((chosen ?? near[0])?.id ?? null) : null,
        };
    }
    const form = useForm<SiteForm>({
        ...defaults(preselected),
        database_kind: null,
        database_version: null,
        server_id: preselected,
        project_id: projects.find((project) => project.id === wantedProject)?.id ?? null,
        user_name: null,
        database_user: null,
        share_with: null,
        name: null,
        domain: typedDomain,
        repository: '',
        branch: '',
        runtime: null,
        binary_name: '',
        php_version: null,
        port: '',
        health_path: null,
        builds_on: null,
        aliases: [],
        www_redirect: false,
        workers: 1,
        queues: [],
    });
    const { repository, branch, server_id, domain } = form.data;
    const branches = useLookup<{ branches: string[] }>(
        repository ? 'branches?' + new URLSearchParams({ repository }) : null,
    );
    const top = useLookup<Detection>(
        repository && branch ? 'source?' + new URLSearchParams({ repository, branch }) : null,
    );
    const apps = top.data?.apps;
    const laravelApps = apps?.list.filter((app) => app.kind) ?? [];
    // Another branch keeps the folder when it has it too.
    const folder =
        (laravelApps.find((app) => app.folder === chosenFolder) ?? (laravelApps.length === 1 ? laravelApps[0] : null))
            ?.folder ?? null;
    const inside = useLookup<Detection>(
        folder ? 'source?' + new URLSearchParams({ repository, branch, folder }) : null,
    );
    const source = folder ? inside : top;
    const source_place = [repository, branch, folder].join('\n');
    const byHand = byHandAt === source_place;
    const server = ready.find((server) => server.id === server_id);
    const database_servers = hostsFor(server_id);
    const host = database_servers.find((db) => db.id === form.data.database_server_id);
    const ip = server?.ip_address ?? '';
    // Until a person picks one, a site goes where its server is.
    const project_id = form.data.project_id ?? server?.project_id ?? '';
    const project = source.data?.project;
    // Cargo.toml alone does not make a Laravel app: then a person says what it is.
    const read = project && !project.kind.value ? null : (source.data?.runtime ?? null);
    const runtime = runtimeTouched ? form.data.runtime : read;
    const binary_name = binaryTouched
        ? form.data.binary_name
        : (source.data?.binary ?? binaryFromRepository(repository));
    const taken = new Map<string, string>();
    for (const slug of server?.taken_slugs ?? []) {
        taken.set(slug, 'Another site on this server still uses this folder and unit name.');
    }
    for (const name of site_names) taken.set(name, 'This name is already taken in this workspace.');
    for (const name of reserved_slugs) taken.set(name, 'This site name is reserved.');
    const draft = form.data.name ?? suggestSiteName((folder ?? repository).split('/').at(-1) ?? '', taken);
    const name = slugify(draft);
    /** Its logo. */
    const app = runtime === 'php' ? 'laravel' : (runtime ?? 'app');
    const nameError = checkSiteName(name, taken);
    const user_name =
        form.data.share_with === null
            ? (form.data.user_name ?? suggestUser(name, server?.taken_names ?? [], reserved_names))
            : null;
    // Only for a name that a person typed: the suggestion is always free.
    const userError =
        form.data.share_with === null && form.data.user_name
            ? checkUserName(form.data.user_name, server?.taken_names ?? [], reserved_names)
            : undefined;
    const temporary = ip && name ? temporaryAddress(name, ip) : null;
    // Back to the server that this was opened from.
    const from = fromServer ?? fromHost;
    const cancel = from ? `/servers/${from.id}` : '/sites';
    const php = runtime === 'php' ? (project?.php ?? anyPhp(phpDefaults)) : null;
    const php_version = php && (form.data.php_version ?? php.suggested);
    const health_path = form.data.health_path ?? healthPath(project);
    const phpRefused =
        php?.suggested && php.choices.some((choice) => choice.version === php_version && !choice.allowed);
    const refusal = buildRefusal(source.data, server);
    const suggestedBuild = suggestedPlace(source.data, server);
    /** Only a PHP site has the choice. */
    const chosenBuild = php && source.data?.server_build ? (form.data.builds_on ?? suggestedBuild) : null;
    const builds_on = refusal && chosenBuild ? 'github' : chosenBuild;
    const onServer = builds_on === 'server';
    const wish = suggestedDatabase(project, runtime);
    const own = server?.role !== 'app';
    const places: DatabasePlace[] = own
        ? ['local', ...(database_servers.length ? ['server' as const] : []), 'none']
        : ['server', 'none'];
    const place = form.data.database;
    // Without a database the cards still show its usual place, and choosing one goes back to it.
    const keeper = place === 'local' || (place === 'none' && own) ? server : (host ?? database_servers[0]);
    const guest = keeper === server ? undefined : server?.guest_refusals;
    const cards = offeredDatabases(project, runtime).map((kind) =>
        databaseCard(
            kind,
            keeper && (keeper.databases ?? { programs: [], memory: null, refusals: {} }),
            project,
            guest,
        ),
    );
    const database_kind = place === 'none' ? null : chosenDatabase(cards, form.data.database_kind, wish);
    const database = cards.find((card) => card.kind === database_kind);
    /** Its server has to get the program first. */
    const programs = programsFor(new_programs, keeper?.databases);
    const installs = database?.state === 'new' ? programs?.find(({ kind }) => kind === database_kind) : undefined;
    // Another server can bring another program, and the version of the last one is none of its own.
    const versionHere = installs?.versions.find(({ version }) => version === form.data.database_version);
    const database_version = installs ? (versionHere?.version ?? installs.suggested) : null;
    const databaseNames = [...(server?.taken_names ?? []), ...((place === 'server' && host?.taken_names) || [])];
    const hasUser = place !== 'none' && database_kind !== null && database_kind !== 'sqlite';
    const database_user = hasUser
        ? (form.data.database_user ?? suggestUser(name, databaseNames, reserved_names, '_'))
        : null;
    const databaseUserError = database_user ? checkUserName(database_user, databaseNames, reserved_names) : undefined;
    // A file has no server of its own.
    const memoryOf = place === 'none' || database_kind === 'sqlite' ? server : keeper;
    const memory = memoryOf?.databases?.memory;
    const values = {
        ...form.data,
        database_kind,
        database_version,
        name,
        domain: domainFrom(domain),
        runtime,
        binary_name,
        php_version,
        health_path,
        // Null: Sokmo picks the name when it makes the site, because somebody may have taken this one by then.
        user_name: form.data.share_with === null ? form.data.user_name : null,
        database_user: hasUser ? form.data.database_user : null,
    };
    const found = source.data ? findings(source.data, onServer) : [];
    const ownRuntime = runtimeTouched && runtime !== read;
    // A wrong name fails the first deploy, except where Sokmo's own workflow gives a Go program its name.
    const unsureProgram =
        found.length > 0 &&
        runtime !== 'php' &&
        !binaryTouched &&
        !changing.program &&
        (!source.data?.binary || source.data.program?.certainty === 'guessed') &&
        !(runtime === 'go' && source.data?.workflow === false);
    const keys = project ? keysToAdd(project) : 0;
    // A chosen project keeps the suggestion inside it.
    const suitable = ready.filter((one) => !(php && (one.php_problem ?? one.php_full)));
    const suggested = roomiest(
        form.data.project_id ? suitable.filter((one) => one.project_id === form.data.project_id) : suitable,
    );
    const mixed = new Set(servers.map((one) => one.web_server)).size > 1;
    const offered = fromHost ? servers.filter((one) => one.project_id === fromHost.project_id) : servers;
    const listedServers =
        suggested && offered.includes(suggested) ? [suggested, ...offered.filter((one) => one !== suggested)] : offered;
    const knownServer = !otherServer && server?.id === fromServer?.id && !form.errors.server_id ? server : undefined;
    const waiting = source.loading && !source.data && !byHand;
    /** Nothing here can become a site, so the rest of the form waits. */
    const stopped =
        !waiting &&
        !byHand &&
        !!project &&
        (found.length
            ? !!folder && source.data?.workflow === false
            : lookedFor(project).every((one) => one.state !== 'unread'));
    const fields = !waiting && !found.length && !stopped;
    /** What the form took from each branch, to say what another one changed. */
    const [lastRead, setLastRead] = useState<{
        place: string;
        branch: string;
        folder: string | null;
        now: FilledIn;
        before?: FilledIn;
    }>();
    const filled: FilledIn | null =
        source.data && project?.kind.value
            ? {
                  app: atAGlance(project).name,
                  program: read === 'php' ? null : (source.data.binary ?? binaryFromRepository(repository)),
                  php: project.php?.suggested ?? null,
                  health: healthPath(project),
              }
            : null;
    if (filled && lastRead?.place !== source_place) {
        const same = lastRead && lastRead.branch !== branch && lastRead.folder === folder;
        setLastRead({ place: source_place, branch, folder, now: filled, before: same ? lastRead.now : undefined });
    }
    const changes =
        lastRead?.place === source_place && lastRead.before
            ? changedWithBranch(lastRead.before, lastRead.now, {
                  app: runtimeTouched,
                  program: binaryTouched,
                  php: form.data.php_version !== null,
                  health: form.data.health_path !== null,
              })
            : [];
    const why = project && whyNot(project, apps);
    const hasBranch = branches.data?.branches.includes(branch);
    function choose(repo: Repository) {
        setChanging({});
        setDetailsOpen(false);
        setByHandAt(null);
        setChosenFolder(null);
        setLastRead(undefined);
        setRuntimeTouched(false);
        setBinaryTouched(false);
        form.clearErrors('name', 'repository', 'branch', 'runtime', 'binary_name');
        form.setData((data) => ({
            ...data,
            name: null,
            repository: repo.full_name,
            branch: repo.default_branch,
            runtime: null,
            binary_name: '',
            php_version: null,
            health_path: null,
            builds_on: null,
        }));
    }
    /** Another folder is another app, so nothing that was said about the last one stays. */
    function chooseFolder(next: string) {
        setChosenFolder(next);
        setChanging({});
        setRuntimeTouched(false);
        setBinaryTouched(false);
        form.clearErrors('runtime', 'binary_name', 'php_version', 'health_path');
        form.setData((data) => ({
            ...data,
            runtime: null,
            binary_name: '',
            php_version: null,
            health_path: null,
            builds_on: null,
        }));
    }
    const foundTitle = useRef<HTMLHeadingElement>(null);
    useEffect(() => {
        if (!repository) return;
        // The list of repositories may have been scrolled far down.
        window.scrollTo(0, 0);
        foundTitle.current?.focus({ preventScroll: true });
    }, [repository]);
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const errors = form.errors as Record<string, string | undefined>;
    const [advancedOpen, setAdvancedOpen] = useState(false);
    // An error inside Advanced keeps it open in the same render, so focus can reach the field.
    const advancedError = hasSettingsError(errors) || !!errors.port || !!errors.health_path;
    const details = detailsOpen || !!errors.runtime || !!errors.binary_name;

    /** Opens what holds a wrong answer, and leaves it open while a person corrects it. */
    function showErrors(problems: Record<string, string | undefined>) {
        if (problems.port || problems.health_path) setAdvancedOpen(true);
        if (problems.runtime || problems.binary_name) setDetailsOpen(true);
        setChanging((now) => ({
            app: now.app || !!problems.runtime,
            program: now.program || !!problems.binary_name,
        }));
        focusError();
    }

    function changeSettings(next: SiteSettingsValue) {
        const changed = (Object.keys(next) as Array<keyof SiteSettingsValue>).filter(
            (key) => JSON.stringify(next[key]) !== JSON.stringify(form.data[key]),
        );
        const stale = Object.keys(errors).filter((key) =>
            changed.some((field) => key === field || key.startsWith(`${field}.`)),
        );
        if (stale.length > 0) {
            form.clearErrors(...(stale as Array<keyof SiteForm>));
        }
        form.setData((data) => ({ ...data, ...next }));
    }

    /** Sets a value, and re-checks the field if it is already showing an error. */
    function set<K extends SiteField>(field: K, value: SiteForm[K]) {
        form.setData((data) => ({ ...data, [field]: value }));
        if (form.errors[field]) {
            const message = check({ ...values, [field]: value } as Values, server, reserved_names)[field];
            if (message) {
                form.setError(field, message);
            } else {
                form.clearErrors(field);
            }
        }
    }

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        if (!hasBranch || waiting || stopped || form.processing) return;
        const problems = check(values, server, reserved_names);
        if (phpRefused) problems.php_version = `Your app does not accept PHP ${php_version} on this branch.`;
        if (nameError) problems.name = nameError;
        if (database_user !== null) {
            const problem = checkUserName(database_user, databaseNames, reserved_names);
            if (problem) problems.database_user = problem;
        }
        if (Object.keys(problems).length > 0) {
            form.clearErrors();
            form.setError(problems as Record<SiteField, string>);
            showErrors(problems);
            return;
        }
        form.transform(({ port, ...rest }) => ({
            ...rest,
            name,
            domain: values.domain,
            runtime,
            binary_name: php ? undefined : binary_name,
            user_name: values.user_name,
            database_user: values.database_user,
            health_path,
            database: database_kind === 'sqlite' ? 'file' : place,
            database_server_id: database_kind !== 'sqlite' && place === 'server' ? rest.database_server_id : null,
            database_kind: database_kind ?? undefined,
            database_version: database_version ?? undefined,
            project_id: showProject && project_id ? project_id : undefined,
            ...(port === '' || php ? {} : { port }),
            php_version: php_version ?? undefined,
            builds_on: builds_on ?? undefined,
        }));
        form.post('/sites', { onError: showErrors });
    }

    const runtimeField = (
        <Choice<Runtime>
            legend="Runtime"
            name="runtime"
            value={runtime}
            onChange={(value) => {
                setRuntimeTouched(true);
                set('runtime', value);
            }}
            error={form.errors.runtime}
            options={(['rust', 'go', 'php'] as const).map((value) => ({
                value,
                label: runtimeName(value),
                description: kindName[value],
            }))}
        />
    );
    const phpChoice = php && (
        <PhpField
            php={php}
            value={php_version}
            error={errors.php_version && (php.suggested ? errors.php_version : phpReason(php))}
            onChange={(version) => set('php_version', version)}
        />
    );
    const phpField = phpChoice && <div className="border-t border-line px-4 py-3">{phpChoice}</div>;
    const binaryField = (inRow: boolean) => (
        <Field label="Binary name" hint="The file your CI build produces." error={form.errors.binary_name}>
            {({ id, describedBy, invalid }) => (
                <TextInput
                    id={id}
                    mono
                    autoFocus={inRow && changing.program}
                    aria-describedby={describedBy}
                    aria-invalid={invalid}
                    value={binary_name}
                    onChange={(event) => {
                        setBinaryTouched(true);
                        set('binary_name', event.target.value.trim());
                    }}
                    autoComplete="off"
                    autoCapitalize="none"
                    spellCheck={false}
                    required
                />
            )}
        </Field>
    );

    const header = (
        <PageHeader
            icon="site"
            crumbs={[{ label: 'Sites', href: '/sites' }, { label: 'New site' }]}
            title="Create a site"
        />
    );
    if (!servers.length) {
        return (
            <>
                {header}
                <EmptyState
                    art="servers"
                    title={has_database_servers ? 'Add an app server' : 'Add a server first'}
                    guide="connect-server"
                    action={<EmptyStateAction href="/servers/create">Add a server</EmptyStateAction>}
                >
                    {has_database_servers && 'Database only servers can’t host sites. '}
                    Choose App or App + database to host a site.
                </EmptyState>
            </>
        );
    }
    if (!github_connected) {
        const query = new URLSearchParams({ new_site: 'true' });
        if (server_id) query.set('server', server_id);
        if (fromHost) query.set('database_server', fromHost.id);
        if (domain) query.set('domain', domain);
        return (
            <>
                {header}
                <EmptyState
                    art="sites"
                    title="Deploy from GitHub"
                    guide="connect-github"
                    action={<EmptyStateAction href={'/github?' + query}>Connect GitHub</EmptyStateAction>}
                >
                    Give Sokmo access to the repositories you want to deploy.
                </EmptyState>
            </>
        );
    }
    if (!repository) {
        return (
            <>
                {header}
                <FormLayout
                    aside={
                        <Context icon="github" title="Three steps">
                            <ol className="grid gap-3">
                                {[
                                    ['Choose the repository', 'Sokmo reads its branch, build workflow and framework.'],
                                    ['Choose the web address', 'Sokmo checks DNS and shows the record to add.'],
                                    ['Create the site', 'Then add your app’s keys and deploy the latest build.'],
                                ].map(([title, detail], index) => (
                                    <li key={title} className="flex gap-3">
                                        <span
                                            className={
                                                'grid size-5 shrink-0 place-items-center rounded-full font-mono text-[10.5px] ring-1 ring-inset ' +
                                                (index === 0
                                                    ? 'bg-accent-muted text-accent-fg ring-accent/40'
                                                    : 'text-fg-muted ring-line')
                                            }
                                        >
                                            {index + 1}
                                        </span>
                                        <span>
                                            <span className={index === 0 ? 'text-fg' : 'text-fg-2'}>{title}</span>
                                            <span className="block">{detail}</span>
                                        </span>
                                    </li>
                                ))}
                            </ol>
                            <p className="border-t border-line pt-3">
                                {server
                                    ? 'Server · ' + server.name
                                    : ready.length
                                      ? ready.length + ' servers ready'
                                      : 'Finish setting up a server before creating the site.'}
                            </p>
                        </Context>
                    }
                >
                    <RepositoryPicker choose={choose} />
                </FormLayout>
            </>
        );
    }

    return (
        <>
            {header}
            {/* Below its second column the cards of the side stand beside each other under the database, and the
                buttons come last. */}
            <form
                ref={formRef}
                onSubmit={submit}
                noValidate
                className="grid min-w-0 grid-cols-1 gap-3.5 *:min-w-0 sm:grid-cols-2 xl:grid-cols-[minmax(0,1fr)_340px] xl:grid-rows-[auto_1fr] xl:items-start"
            >
                <div className="contents flex-col gap-3.5 *:min-w-0 max-xl:*:col-span-full xl:flex">
                    <Card as="section" aria-labelledby="found-title">
                        <CardHeader
                            title={
                                <span ref={foundTitle} id="found-title" tabIndex={-1} className="outline-none">
                                    What we found
                                </span>
                            }
                            icon="search"
                        />
                        <div className="grid gap-4 border-t border-line px-4 pt-4 pb-4 sm:grid-cols-2">
                            <div className="grid min-w-0 content-start gap-1.5">
                                <div className="flex min-h-4 items-center justify-between gap-3">
                                    <span className="text-[12.5px] font-medium text-fg">Repository</span>
                                    <Button
                                        variant="invisible"
                                        size="sm"
                                        className="-my-2 -mr-2 shrink-0"
                                        aria-label="Change the repository"
                                        aria-describedby={errors.repository ? 'repository-error' : undefined}
                                        onClick={() => set('repository', '')}
                                    >
                                        Change
                                    </Button>
                                </div>
                                <span className="flex min-w-0 items-center font-mono text-[13px] [overflow-wrap:anywhere] text-fg sm:min-h-8">
                                    {repository}
                                </span>
                                {errors.repository && (
                                    <p id="repository-error" role="alert" className="text-xs text-danger-fg">
                                        {errors.repository}
                                    </p>
                                )}
                            </div>
                            <div className="grid min-w-0 content-start gap-2">
                                <Field label="Branch" error={errors.branch}>
                                    {({ id, invalid, describedBy }) => (
                                        <Picker
                                            label="Branch"
                                            id={id}
                                            describedBy={describedBy}
                                            invalid={invalid}
                                            disabled={!branches.data?.branches.length}
                                            value={hasBranch ? branch : ''}
                                            placeholder={
                                                branches.loading
                                                    ? 'Loading branches…'
                                                    : branches.data?.branches.length
                                                      ? 'Choose a branch'
                                                      : 'No branches'
                                            }
                                            searchPlaceholder="Find a branch"
                                            searchable={(branches.data?.branches.length ?? 0) > 1}
                                            options={(branches.data?.branches ?? []).map((name) => ({
                                                value: name,
                                                label: name,
                                            }))}
                                            onChange={(name) => set('branch', name)}
                                        />
                                    )}
                                </Field>
                                {branches.error && <GitHubError status={branches.error} retry={branches.retry} />}
                                {branches.data?.branches.length === 0 && (
                                    <p className="text-xs text-fg-muted">
                                        Push your first commit.{' '}
                                        <Button variant="default" size="sm" onClick={branches.retry}>
                                            Check again
                                        </Button>
                                    </p>
                                )}
                            </div>
                        </div>
                        <div aria-busy={source.loading || undefined}>
                            {laravelApps.length > 0 && !byHand && (
                                <FolderAppList
                                    apps={apps!.list}
                                    more={apps!.more}
                                    value={folder}
                                    onChange={chooseFolder}
                                />
                            )}
                            {stopped && folder && (
                                <Stopped
                                    title="Sokmo cannot deploy from a folder yet"
                                    actions={
                                        <>
                                            <Button variant="default" onClick={() => set('repository', '')}>
                                                Choose another repository
                                            </Button>
                                            <Button variant="invisible" onClick={() => setByHandAt(source_place)}>
                                                Use my own workflow
                                            </Button>
                                        </>
                                    }
                                >
                                    <p>
                                        Its build workflow packs the top of the repository, not{' '}
                                        <code className="text-fg">{folder}</code>. Give this app a repository of its
                                        own, or write a workflow that packs only this folder.
                                    </p>
                                </Stopped>
                            )}
                            {stopped && !laravelApps.length && why && (
                                <Stopped
                                    app={why.app}
                                    title={why.title}
                                    actions={
                                        <>
                                            <Button variant="primary" onClick={() => set('repository', '')}>
                                                Choose another repository
                                            </Button>
                                            {apps?.unread && <TryAgain onClick={top.retry} />}
                                            <Button variant="invisible" onClick={() => setByHandAt(source_place)}>
                                                Fill it in yourself
                                            </Button>
                                        </>
                                    }
                                >
                                    <p>{why.text}</p>
                                </Stopped>
                            )}
                            {stopped && !laravelApps.length && !project?.other && (apps?.list.length ?? 0) > 1 && (
                                <OtherAppList apps={apps!.list} />
                            )}
                            {waiting && <FindingsLoading key={branch} byHand={() => setByHandAt(source_place)} />}
                            {!stopped && found.length > 0 && project?.kind.value && runtime && (
                                <>
                                    <AppPicture
                                        key={branch}
                                        runtime={runtime}
                                        kind={project.kind.value}
                                        {...atAGlance(project)}
                                        {...(ownRuntime && { name: kindName[runtime] })}
                                    />
                                    <BranchChanges changes={changes} />
                                    {phpField}
                                    <ul>
                                        {phpRefused && (
                                            <Need
                                                action={
                                                    <Button
                                                        size="sm"
                                                        variant="default"
                                                        onClick={() => set('php_version', null)}
                                                    >
                                                        Use {php?.suggested}
                                                    </Button>
                                                }
                                            >
                                                You chose PHP {php_version}, and your app does not accept it on this
                                                branch.
                                            </Need>
                                        )}
                                        {folder && !onServer && (
                                            <Need>
                                                Sokmo deploys what{' '}
                                                {source.data?.workflow_file?.split('/').at(-1) ?? 'your workflow'}{' '}
                                                packs. It has to pack only <code>{folder}</code>.
                                                {laravelApps.length > 1 &&
                                                    ' Each site of this branch gets the same build, so only one of these apps can be live.'}
                                            </Need>
                                        )}
                                        {unsureProgram && (
                                            <Need
                                                action={
                                                    <Button
                                                        size="sm"
                                                        variant="default"
                                                        aria-label="Change the program"
                                                        onClick={() => {
                                                            setDetailsOpen(true);
                                                            setChanging((now) => ({ ...now, program: true }));
                                                        }}
                                                    >
                                                        Change
                                                    </Button>
                                                }
                                            >
                                                The program is probably called{' '}
                                                <span className="font-medium text-fg">{binary_name}</span>. Your build
                                                has to make a file with that name.
                                            </Need>
                                        )}
                                        {cannotRun(project) && <Need>{cannotRun(project)}</Need>}
                                        {php &&
                                            phpNeeds(php, php_version, onServer ? undefined : source.data).map(
                                                (need) => <Need key={need}>{need}</Need>,
                                            )}
                                        {project.unread.length > 0 && (
                                            <Need action={<TryAgain onClick={source.retry} />}>
                                                {listed(project.unread)} could not be read, so something may be missing
                                                here.
                                            </Need>
                                        )}
                                        {source.data?.workflow === null && !onServer && (
                                            <Need action={<TryAgain onClick={source.retry} />}>
                                                Couldn’t check the build workflow.
                                            </Need>
                                        )}
                                    </ul>
                                    <CardFoot
                                        action={
                                            <Button
                                                size="sm"
                                                variant="invisible"
                                                className="-mr-2 max-sm:my-1.5"
                                                aria-expanded={details}
                                                aria-controls={details ? 'found-details' : undefined}
                                                onClick={() => setDetailsOpen(!details)}
                                            >
                                                {details ? 'Hide details' : 'See details'}
                                            </Button>
                                        }
                                    >
                                        {keys > 0 && (
                                            <>
                                                <Key size={14} aria-hidden="true" />
                                                {plural(keys, 'key')} to add after you create the site
                                            </>
                                        )}
                                    </CardFoot>
                                    {details && (
                                        <ul
                                            id="found-details"
                                            className="grid motion-safe:animate-fade-in sm:grid-cols-2"
                                        >
                                            {found.map((finding, index) => {
                                                const whole = wide(found, index);
                                                if (finding.id === 'app') {
                                                    return (
                                                        <FindingCell
                                                            key="app"
                                                            whole={whole}
                                                            finding={
                                                                ownRuntime
                                                                    ? { ...finding, value: kindName[runtime] }
                                                                    : finding
                                                            }
                                                            runtime={runtime}
                                                            chosen={ownRuntime}
                                                            field={
                                                                (changing.app || form.errors.runtime) && runtimeField
                                                            }
                                                            action={
                                                                <Button
                                                                    size="sm"
                                                                    variant="invisible"
                                                                    aria-label={
                                                                        changing.app ? undefined : 'Change the app'
                                                                    }
                                                                    onClick={() =>
                                                                        setChanging((now) => ({
                                                                            ...now,
                                                                            app: !now.app,
                                                                        }))
                                                                    }
                                                                >
                                                                    {changing.app ? 'Done' : 'Change'}
                                                                </Button>
                                                            }
                                                        />
                                                    );
                                                }
                                                if (finding.id === 'program') {
                                                    const own = binaryTouched && binary_name !== source.data?.binary;
                                                    const open = changing.program || !!form.errors.binary_name;
                                                    return (
                                                        <FindingCell
                                                            key="program"
                                                            whole={whole}
                                                            finding={{
                                                                ...finding,
                                                                value: binary_name,
                                                                // Without a name in its files it is the repository's.
                                                                certainty: source.data?.binary
                                                                    ? finding.certainty
                                                                    : 'guessed',
                                                            }}
                                                            chosen={own}
                                                            field={open && binaryField(true)}
                                                            action={
                                                                <Button
                                                                    size="sm"
                                                                    variant="invisible"
                                                                    aria-label={open ? undefined : 'Change the program'}
                                                                    onClick={() =>
                                                                        setChanging((now) => ({
                                                                            ...now,
                                                                            program: !now.program,
                                                                        }))
                                                                    }
                                                                >
                                                                    {open ? 'Done' : 'Change'}
                                                                </Button>
                                                            }
                                                        />
                                                    );
                                                }
                                                return <FindingCell key={finding.id} finding={finding} whole={whole} />;
                                            })}
                                        </ul>
                                    )}
                                </>
                            )}
                            {fields && (
                                <div className="grid gap-4 border-t border-line px-4 pt-4 pb-5">
                                    {source.loading ? (
                                        <p className="text-xs text-fg-muted">Sokmo still reads the repository.</p>
                                    ) : (
                                        <div role="status" className="grid gap-2.5">
                                            <div className="flex min-h-7 items-center justify-between gap-3">
                                                <p className="text-[13px] font-medium text-fg">
                                                    {project ? notLaravel(project) : 'Couldn’t read the repository'}
                                                </p>
                                                {lookedFor(project).some((one) => one.state === 'unread') && (
                                                    <TryAgain onClick={source.retry} />
                                                )}
                                            </div>
                                            <LookedFor project={project} />
                                        </div>
                                    )}
                                    {runtimeField}
                                    {php ? phpChoice : binaryField(false)}
                                </div>
                            )}
                        </div>
                    </Card>
                    {!stopped && (
                        <Card as="section" aria-labelledby="site-details-title" className="max-xl:order-2">
                            <CardHeader id="site-details-title" title="Site details" icon="site" />
                            <div className="flex flex-col">
                                <div className="flex flex-col gap-5 border-t border-line px-4 pt-4 pb-5">
                                    <Field
                                        label="Server"
                                        error={form.errors.server_id}
                                        hint={
                                            ready.length === 0
                                                ? 'None of your servers is ready yet. Open Servers to finish setup.'
                                                : undefined
                                        }
                                    >
                                        {({ id, describedBy, invalid }) => (
                                            <>
                                                {knownServer ? (
                                                    <Known
                                                        id={id}
                                                        name={knownServer.name}
                                                        icon="server"
                                                        change="Choose another server"
                                                        onChange={() => setOtherServer(true)}
                                                    />
                                                ) : (
                                                    <Picker
                                                        label="Server"
                                                        id={id}
                                                        describedBy={describedBy}
                                                        invalid={invalid}
                                                        value={form.data.server_id}
                                                        placeholder="Pick a ready server"
                                                        searchPlaceholder="Find a server"
                                                        note={
                                                            has_database_servers &&
                                                            'Servers that only run databases can’t host sites, so they are not listed.'
                                                        }
                                                        options={listedServers.map((server) => ({
                                                            value: server.id,
                                                            label: server.name,
                                                            badge: server === suggested ? 'suggested' : undefined,
                                                            hint:
                                                                [
                                                                    // First, because a long project name is cut off.
                                                                    isReady(server)
                                                                        ? php && server.php_problem
                                                                            ? 'Not ready for PHP'
                                                                            : php && server.php_full
                                                                              ? 'No room for more PHP sites'
                                                                              : server.sites !== undefined &&
                                                                                plural(server.sites, 'site')
                                                                        : (serverState[server.status ?? ''] ??
                                                                          server.status),
                                                                    mixed &&
                                                                        server.web_server &&
                                                                        partName(server.web_server),
                                                                    showProject &&
                                                                        projects.find((p) => p.id === server.project_id)
                                                                            ?.name,
                                                                ]
                                                                    .filter(Boolean)
                                                                    .join(' · ') || undefined,
                                                            detail: isReady(server) && server.sites !== undefined && (
                                                                <span className="grid gap-1">
                                                                    {server === suggested && (
                                                                        <span className="text-[11.5px] leading-4 text-fg-muted">
                                                                            Most free memory
                                                                        </span>
                                                                    )}
                                                                    <ServerRoom server={server} />
                                                                </span>
                                                            ),
                                                            disabled: !isReady(server),
                                                        }))}
                                                        onChange={(next) => {
                                                            const address = ready.find(
                                                                (s) => s.id === next,
                                                            )?.ip_address;
                                                            if (address && domain === temporary)
                                                                set('domain', temporaryAddress(name, address));
                                                            form.setData((data) => ({ ...data, ...defaults(next) }));
                                                            form.clearErrors(...databaseFields);
                                                            set('server_id', next);
                                                            // The users belong to a server, so only the wish for one stays.
                                                            set(
                                                                'share_with',
                                                                form.data.share_with === null ? null : '',
                                                            );
                                                            form.clearErrors(
                                                                'name',
                                                                'share_with',
                                                                'user_name',
                                                                'server_id',
                                                            );
                                                        }}
                                                    />
                                                )}
                                                {php && server && !form.errors.server_id && (
                                                    <PhpOnServer server={server} version={php_version} />
                                                )}
                                            </>
                                        )}
                                    </Field>
                                    <div className="grid gap-2.5">
                                        <Field label="Web address" error={form.errors.domain}>
                                            {({ id, describedBy, invalid }) => (
                                                <TextInput
                                                    id={id}
                                                    mono
                                                    aria-describedby={describedBy}
                                                    aria-invalid={invalid}
                                                    value={form.data.domain}
                                                    onChange={(event) =>
                                                        set('domain', event.target.value.trim().toLowerCase())
                                                    }
                                                    onBlur={(event) => {
                                                        const domain = domainFrom(event.target.value);
                                                        // setData, not set: re-checking here could remove an error
                                                        // line and move the submit button under the pointer.
                                                        if (domain !== form.data.domain) {
                                                            form.setData('domain', domain);
                                                        }
                                                    }}
                                                    placeholder="shop.example.com"
                                                    autoComplete="off"
                                                    autoCapitalize="none"
                                                    spellCheck={false}
                                                    required
                                                />
                                            )}
                                        </Field>
                                        <DnsHelp
                                            server={server_id}
                                            domain={values.domain}
                                            ip={ip}
                                            temporary={temporary}
                                            fill={(value) => set('domain', value)}
                                        />
                                    </div>
                                    {showProject && server && (
                                        <Field label="Project" error={errors.project_id}>
                                            {({ id, describedBy, invalid }) => (
                                                <Picker
                                                    label="Project"
                                                    id={id}
                                                    describedBy={describedBy}
                                                    invalid={invalid}
                                                    value={project_id}
                                                    searchPlaceholder="Find a project"
                                                    options={named(projects)}
                                                    onChange={(project) => {
                                                        form.clearErrors('project_id');
                                                        form.setData('project_id', project);
                                                    }}
                                                />
                                            )}
                                        </Field>
                                    )}

                                    <div className="grid grid-cols-1 items-start gap-x-4 gap-y-5 sm:grid-cols-2">
                                        <SiteNameField
                                            value={draft}
                                            onChange={(value) => {
                                                const next = slugify(value);
                                                if (ip && next && domain === temporary)
                                                    set('domain', temporaryAddress(next, ip));
                                                set('name', value);
                                            }}
                                            normalize={slugify}
                                            error={form.errors.name ?? nameError}
                                            hint={
                                                <span
                                                    aria-live="polite"
                                                    className="inline-block max-w-2xl [overflow-wrap:anywhere]"
                                                >
                                                    {name && (
                                                        <>
                                                            Site name <code className="text-fg">{name}</code> ·{' '}
                                                        </>
                                                    )}
                                                    {name && !nameError ? (
                                                        <>
                                                            permanent folder <code>{name}/</code> · units{' '}
                                                            <code>{name}-*</code>
                                                        </>
                                                    ) : (
                                                        'Use lowercase letters, digits and single hyphens.'
                                                    )}
                                                </span>
                                            }
                                        />
                                        <SiteUser
                                            key={server_id}
                                            name={user_name}
                                            shareWith={form.data.share_with}
                                            users={server?.site_users ?? []}
                                            refusal={server?.users_refusal}
                                            hasServer={server !== undefined}
                                            error={errors.user_name ?? errors.share_with ?? userError}
                                            change={(user_name, share_with) => {
                                                form.clearErrors('user_name', 'share_with');
                                                form.setData((data) => ({ ...data, user_name, share_with }));
                                            }}
                                        />
                                    </div>
                                    <details
                                        open={advancedOpen || advancedError}
                                        onToggle={(event) => setAdvancedOpen(event.currentTarget.open)}
                                        className="group rounded-lg border border-line bg-sunken"
                                    >
                                        <summary className="flex min-h-12 cursor-pointer list-none items-center gap-2.5 rounded-lg px-3 py-2 transition-colors duration-100 hover:bg-hover [&::-webkit-details-marker]:hidden">
                                            <ChevronRight
                                                size={16}
                                                aria-hidden="true"
                                                className="ui-chevron shrink-0 text-fg-2 group-open:rotate-90"
                                            />
                                            <span className="flex min-w-0 flex-col gap-0.5">
                                                <span className="text-[12.5px] font-medium text-fg">Advanced</span>
                                                <span className="text-[11.5px] text-fg-muted">
                                                    {php ? 'Health path' : 'Port, health path'}, aliases, redirects and
                                                    workers
                                                </span>
                                            </span>
                                            {advancedError && (
                                                <span className="ml-auto shrink-0 text-[12px] font-medium text-danger-fg">
                                                    Needs a fix
                                                </span>
                                            )}
                                        </summary>
                                        <div className="border-t border-line px-3 pt-4 pb-4">
                                            <div className="mb-4 grid grid-cols-1 gap-4 sm:grid-cols-2">
                                                {!php && (
                                                    <Field
                                                        label="Port"
                                                        hint="Leave empty for a free local port."
                                                        error={form.errors.port}
                                                    >
                                                        {({ id, describedBy, invalid }) => (
                                                            <TextInput
                                                                id={id}
                                                                mono
                                                                type="number"
                                                                inputMode="numeric"
                                                                min={1024}
                                                                max={65535}
                                                                aria-describedby={describedBy}
                                                                aria-invalid={invalid}
                                                                value={form.data.port}
                                                                placeholder="auto"
                                                                onChange={(event) =>
                                                                    set(
                                                                        'port',
                                                                        event.target.value === ''
                                                                            ? ''
                                                                            : Number(event.target.value),
                                                                    )
                                                                }
                                                            />
                                                        )}
                                                    </Field>
                                                )}
                                                <Field
                                                    label="Health path"
                                                    hint="Must return HTTP 200 without sign-in."
                                                    error={form.errors.health_path}
                                                >
                                                    {({ id, describedBy, invalid }) => (
                                                        <TextInput
                                                            id={id}
                                                            mono
                                                            aria-describedby={describedBy}
                                                            aria-invalid={invalid}
                                                            value={health_path}
                                                            onChange={(event) =>
                                                                set('health_path', event.target.value.trim())
                                                            }
                                                            autoComplete="off"
                                                            spellCheck={false}
                                                            required
                                                        />
                                                    )}
                                                </Field>
                                            </div>

                                            <SiteSettingsFields
                                                domain={form.data.domain}
                                                value={{
                                                    aliases: form.data.aliases,
                                                    www_redirect: form.data.www_redirect,
                                                    workers: form.data.workers,
                                                    queues: form.data.queues,
                                                }}
                                                onChange={changeSettings}
                                                errors={errors}
                                                disabled={form.processing}
                                            />
                                        </div>
                                    </details>
                                </div>
                            </div>
                        </Card>
                    )}
                    {!stopped && builds_on && (
                        <NewSiteBuild
                            className="max-xl:order-2"
                            value={builds_on}
                            onChange={(place) => set('builds_on', place)}
                            suggested={suggestedBuild}
                            refusal={refusal}
                            hasFile={source.data?.workflow === true}
                            buildsBranch={source.data?.builds_branch}
                            branch={branch}
                            server={server?.name}
                            composer={server?.composer}
                            error={form.errors.builds_on}
                        />
                    )}
                    {!stopped && server && (
                        <div className="max-xl:order-3">
                            <DatabaseChoice
                                site={name}
                                app={app}
                                wish={wish}
                                cards={cards}
                                value={database_kind}
                                onChange={(kind) => {
                                    form.clearErrors(...databaseFields);
                                    form.setData((data) => ({
                                        ...data,
                                        ...(place === 'none' && defaults(server_id)),
                                        database_kind: kind,
                                        database_version: null,
                                    }));
                                }}
                                host={keeper}
                                server={host}
                                place={place}
                                places={places}
                                onPlace={(next) => {
                                    form.clearErrors(...databaseFields);
                                    form.setData((data) => ({
                                        ...data,
                                        database: next,
                                        database_server_id:
                                            next === 'server' ? (database_servers[0]?.id ?? null) : null,
                                    }));
                                }}
                                user={
                                    database_user !== null && (
                                        <DatabaseUser
                                            name={database_user}
                                            error={errors.database_user ?? databaseUserError}
                                            change={(database_user) => {
                                                form.clearErrors('database_user');
                                                form.setData('database_user', database_user);
                                            }}
                                        />
                                    )
                                }
                                picker={
                                    place === 'server' && database_servers.length > 0 ? (
                                        <Field label="Database server" error={errors.database_server_id}>
                                            {({ id, describedBy, invalid }) => (
                                                <>
                                                    <Picker
                                                        label="Database server"
                                                        id={id}
                                                        describedBy={describedBy}
                                                        invalid={invalid}
                                                        value={form.data.database_server_id ?? ''}
                                                        searchPlaceholder="Find a server"
                                                        options={database_servers.map(({ id, name, databases }) => ({
                                                            value: id,
                                                            label: name,
                                                            hint:
                                                                [
                                                                    id === server?.database_server_id &&
                                                                        database_servers.length > 1 &&
                                                                        `goes with ${server.name}`,
                                                                    programNames(databases?.programs).join(', '),
                                                                ]
                                                                    .filter(Boolean)
                                                                    .join(' · ') || undefined,
                                                        }))}
                                                        onChange={(next) => {
                                                            form.clearErrors(...databaseFields);
                                                            form.setData('database_server_id', next);
                                                        }}
                                                    />
                                                    {database_kind !== 'sqlite' && (
                                                        <p className="text-xs leading-relaxed text-fg-muted">
                                                            {runtime === 'go' &&
                                                            database_kind !== null &&
                                                            database_kind !== 'postgresql'
                                                                ? `Laravel for Go needs a private network to ${newDatabaseNames[database_kind]}. Setup tests it.`
                                                                : 'Private network if reachable. Otherwise over the internet, encrypted.'}
                                                        </p>
                                                    )}
                                                </>
                                            )}
                                        </Field>
                                    ) : undefined
                                }
                                programs={programs}
                                version={database_version}
                                onVersion={(version) => {
                                    form.clearErrors('database_version');
                                    form.setData('database_version', version);
                                }}
                                warning={databaseWarning(project, runtime, database_kind)}
                                error={
                                    errors.database ??
                                    errors.database_kind ??
                                    (place === 'server' && database_servers.length
                                        ? undefined
                                        : errors.database_server_id)
                                }
                                versionError={errors.database_version}
                            />
                        </div>
                    )}
                </div>
                <aside
                    className={
                        stopped && !laravelApps.length
                            ? 'text-ui text-fg-muted max-xl:col-span-full'
                            : 'contents flex-col gap-3.5 *:min-w-0 xl:sticky xl:top-17 xl:row-span-2 xl:flex'
                    }
                >
                    {stopped && !laravelApps.length ? (
                        <Context icon="site" title="What Sokmo runs">
                            <WhatSokmoRuns />
                        </Context>
                    ) : (
                        <>
                            {source.data?.workflow === false && !onServer && runtime && !folder && (
                                <div className="text-ui text-fg-muted max-xl:order-3 max-xl:col-span-full xl:order-last">
                                    <WorkflowHelp
                                        repository={repository}
                                        branch={branch}
                                        binary_name={binary_name}
                                        runtime={runtime}
                                        php_version={php_version}
                                        packages={project?.package_manager.value}
                                        files={source.data.build_files}
                                        again={source.retry}
                                        busy={source.loading}
                                    />
                                </div>
                            )}
                            {/* A phone has no room to say the same again. */}
                            <SitePlan
                                className={memoryOf && !stopped ? 'max-xl:order-4 max-sm:hidden' : 'max-xl:hidden'}
                                repository={repository}
                                build={runtime ? (source.data?.workflow ?? null) : null}
                                here={onServer}
                                server={server?.name}
                                site={name}
                                app={runtime && app}
                                domain={values.domain}
                                database={
                                    database && database_kind
                                        ? {
                                              kind: database_kind,
                                              name: [
                                                  newDatabaseNames[database_kind],
                                                  database.program?.version ?? database_version,
                                              ]
                                                  .filter(Boolean)
                                                  .join(' '),
                                              on:
                                                  place === 'server' && database_kind !== 'sqlite'
                                                      ? keeper?.name
                                                      : undefined,
                                          }
                                        : null
                                }
                            />
                            {memoryOf && !stopped && (
                                <MemoryCard
                                    className="max-xl:order-5"
                                    server={memoryOf.name}
                                    chosen={database_kind}
                                    memory={memory ? memoryWith(memory, installs?.kind ?? null) : null}
                                />
                            )}
                        </>
                    )}
                </aside>
                {!stopped && (
                    <div className="max-xl:order-6 max-xl:col-span-full max-sm:[&_.action-bar>*]:flex-1!">
                        <ActionBar cancel={cancel} busy={form.processing}>
                            <Button
                                type="submit"
                                icon="site"
                                variant="primary"
                                disabled={!hasBranch || waiting || !ready.length}
                                loading={form.processing}
                                loadingText="Creating"
                            >
                                Create site
                            </Button>
                        </ActionBar>
                    </div>
                )}
            </form>
        </>
    );
}
