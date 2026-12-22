import { RuntimeChip } from '@/components/icons/Chips';
import { FormLayout, Context } from '@/layouts/FormLayout';
import { ActionBar } from '@/components/ActionBar';
import { useForm, usePage } from '@inertiajs/react';
import { useRef, useState, type FormEvent } from 'react';

import {
    RepositoryPicker,
    GitHubError,
    DnsHelp,
    WorkflowHelp,
    useLookup,
    temporaryAddress,
    type Detection,
    type Repository,
} from '@/components/SiteSource';
import { checkUserName, suggestUser, SiteUser } from '@/components/SiteUser';
import { ChevronRight } from '@/components/icons';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { Choice, Field, Select, TextInput } from '@/components/Field';
import { PageHeader } from '@/components/PageHeader';
import {
    hasSettingsError,
    SiteNameField,
    SiteSettingsFields,
    type SiteSettingsValue,
} from '@/components/SiteSettingsFields';
import { Skeleton } from '@/components/Skeleton';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { useQueryParam } from '@/hooks/useQueryParam';
import { checkDomain, checkPath, checkPort, checkRequired, compact, domainFrom, type Errors } from '@/lib/validate';
import type { PublicId, ServerOption } from '@/types/models';
import type { SiteCreatePageProps } from '@/types/pages';

type SiteRuntime = 'rust' | 'go';

interface SiteForm extends SiteSettingsValue {
    server_id: PublicId;
    project_id?: PublicId | null;
    database: 'local' | 'server' | 'none';
    database_server_id: string | null;
    user_name: string | null;
    share_with: string | null;
    name: string | null;
    domain: string;
    repository: string;
    branch: string;
    runtime: SiteRuntime;
    binary_name: string;
    /** Empty: the backend picks the next free port from 8001. */
    port: number | '';
    health_path: string;
}

type SiteField = Exclude<keyof SiteForm, keyof SiteSettingsValue>;

function check(data: SiteForm, server: ServerOption | undefined, reserved: string[]): Errors<SiteField> {
    return compact<SiteField>({
        server_id: data.server_id === '' ? 'Pick the server this site runs on.' : undefined,
        database_server_id:
            data.database === 'server' && !data.database_server_id
                ? 'Choose a ready database server or select None.'
                : undefined,
        domain: checkDomain(data.domain),
        user_name:
            data.share_with === null && data.user_name !== null
                ? checkUserName(data.user_name, server?.taken_names ?? [], reserved)
                : undefined,
        share_with:
            data.share_with !== null && !server?.site_users?.some((site) => site.id === data.share_with)
                ? 'Choose a site already set up on this server.'
                : undefined,
        repository: checkRequired(data.repository, 'a GitHub repository'),
        branch: checkRequired(data.branch, 'the branch to deploy, like main'),
        binary_name: checkRequired(data.binary_name, 'the name of the binary your CI builds'),
        port: checkPort(data.port, { min: 1024, max: 65535 }),
        health_path: checkPath(data.health_path),
    });
}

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

export default function SitesCreate({
    servers,
    has_database_servers,
    database_servers: hosts = [],
    github_connected,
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
    const preselected: PublicId =
        ready.find((server) => server.id === wanted)?.id ?? (ready.length === 1 ? ready[0].id : '');
    const [editing, setEditing] = useState(false);
    const [runtimeTouched, setRuntimeTouched] = useState(false);
    const [binaryTouched, setBinaryTouched] = useState(false);

    function hostsFor(id: string) {
        const app = ready.find((s) => s.id === id);
        return app ? hosts.filter((db) => db.project_id === app.project_id) : [];
    }

    function defaults(id: string) {
        const remote = ready.find((s) => s.id === id)?.role === 'app';
        return {
            database: remote ? ('server' as const) : ('local' as const),
            database_server_id: remote ? (hostsFor(id)[0]?.id ?? null) : null,
        };
    }
    const form = useForm<SiteForm>({
        ...defaults(preselected),
        server_id: preselected,
        project_id: projects.find((project) => project.id === wantedProject)?.id ?? null,
        user_name: null,
        share_with: null,
        name: null,
        domain: typedDomain,
        repository: '',
        branch: '',
        runtime: 'rust',
        binary_name: '',
        port: '',
        health_path: '/up',
        aliases: [],
        www_redirect: false,
        workers: 1,
        queues: [],
    });
    const { repository, branch, server_id, domain } = form.data;
    const branches = useLookup<{ branches: string[] }>(
        repository ? 'branches?' + new URLSearchParams({ repository }) : null,
    );
    const source = useLookup<Detection>(
        repository && branch ? 'source?' + new URLSearchParams({ repository, branch }) : null,
    );
    const server = ready.find((server) => server.id === server_id);
    const database_servers = hostsFor(server_id);
    const host = database_servers.find((db) => db.id === form.data.database_server_id);
    const network = (ip?: string | null) => ip?.split('.').slice(0, 2).join('.');
    const privateNetwork =
        server?.private_ip_address &&
        server.private_ip_address !== host?.private_ip_address &&
        network(server.private_ip_address) === network(host?.private_ip_address);
    const ip = server?.ip_address ?? '';
    // Until a person picks one, a site goes where its server is.
    const project_id = form.data.project_id ?? server?.project_id ?? '';
    const user_name =
        form.data.share_with === null
            ? (form.data.user_name ?? suggestUser(domainFrom(domain), server?.taken_names ?? [], reserved_names))
            : null;
    const runtime = runtimeTouched ? form.data.runtime : (source.data?.runtime ?? form.data.runtime);
    const binary_name = binaryTouched
        ? form.data.binary_name
        : (source.data?.binary ?? binaryFromRepository(repository));
    const taken = new Map<string, string>();
    for (const slug of server?.taken_slugs ?? []) {
        taken.set(slug, 'Another site on this server still uses this folder and unit name.');
    }
    for (const name of site_names) taken.set(name, 'This name is already taken in this workspace.');
    for (const name of reserved_slugs) taken.set(name, 'This site name is reserved.');
    const draft = form.data.name ?? suggestSiteName(repository.split('/').at(-1) ?? '', taken);
    const name = slugify(draft);
    const nameError = checkSiteName(name, taken);
    const values = { ...form.data, name, domain: domainFrom(domain), runtime, binary_name, user_name };
    const showFields = editing || form.errors.binary_name || form.errors.runtime;
    const hasBranch = branches.data?.branches.includes(branch);
    function choose(repo: Repository) {
        setEditing(false);
        setRuntimeTouched(false);
        setBinaryTouched(false);
        form.clearErrors('name', 'repository', 'branch', 'runtime', 'binary_name');
        form.setData((data) => ({
            ...data,
            name: null,
            repository: repo.full_name,
            branch: repo.default_branch,
            runtime: 'rust',
            binary_name: '',
        }));
    }
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const errors = form.errors as Record<string, string | undefined>;
    const [advancedOpen, setAdvancedOpen] = useState(false);
    // An error inside Advanced keeps it open in the same render, so focus can reach the field.
    const advancedError = hasSettingsError(errors) || !!errors.port || !!errors.health_path;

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
            const message = check({ ...form.data, [field]: value } as SiteForm, server, reserved_names)[field];
            if (message) {
                form.setError(field, message);
            } else {
                form.clearErrors(field);
            }
        }
    }

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        if (!hasBranch || source.loading || form.processing) return;
        const problems = check(values, server, reserved_names);
        if (nameError) problems.name = nameError;
        if (Object.keys(problems).length > 0) {
            if (problems.port || problems.health_path) setAdvancedOpen(true);
            form.clearErrors();
            form.setError(problems as Record<SiteField, string>);
            focusError();
            return;
        }
        form.transform(({ port, ...rest }) => ({
            ...rest,
            name,
            domain: values.domain,
            runtime,
            binary_name,
            user_name,
            project_id: showProject && project_id ? project_id : undefined,
            ...(port === '' ? {} : { port }),
        }));
        form.post('/sites', { onError: focusError });
    }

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
                    action={<EmptyStateAction href="/servers/create">Add a server</EmptyStateAction>}
                >
                    {has_database_servers && 'Database only servers run PostgreSQL and can’t host sites. '}
                    Choose App or App + database to host a site.
                </EmptyState>
            </>
        );
    }
    if (!github_connected) {
        const query = new URLSearchParams({ new_site: 'true' });
        if (server_id) query.set('server', server_id);
        if (domain) query.set('domain', domain);
        return (
            <>
                {header}
                <EmptyState
                    art="sites"
                    title="Deploy from GitHub"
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
                                    ['Choose the repository', 'Sokmo reads its branch, build workflow and binary.'],
                                    ['Add a domain', 'Sokmo checks DNS and shows the record to add.'],
                                    ['Create the site', 'The first deploy ships the latest build.'],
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
            <FormLayout
                aside={
                    <>
                        <Context icon="github" title="Deployment source">
                            <div className="font-mono text-fg">
                                {repository}
                                <p className="text-fg-muted">{branch}</p>
                            </div>
                            <div role="status">
                                {source.loading && !source.data
                                    ? 'Checking GitHub Actions…'
                                    : source.data?.workflow === true
                                      ? 'Build workflow found'
                                      : source.data?.workflow === false
                                        ? 'Build workflow missing'
                                        : 'Workflow not verified'}
                            </div>
                            <div className="flex items-center gap-2">
                                <RuntimeChip runtime={runtime} />
                                <code>{binary_name}</code>
                            </div>
                        </Context>
                        <Context icon="domain" title="DNS record">
                            {!server ? (
                                <p>Select a server to see the target address.</p>
                            ) : (
                                <>
                                    {checkDomain(values.domain) && (
                                        <p>
                                            Enter a domain to check its {ip.includes(':') ? 'AAAA' : 'A'} record against{' '}
                                            {ip}.
                                        </p>
                                    )}
                                    <DnsHelp
                                        server={server_id}
                                        domain={values.domain}
                                        ip={ip}
                                        fill={(value) => set('domain', value)}
                                    />
                                </>
                            )}
                        </Context>
                        <Context icon="deploy" title="After creation">
                            <p>
                                Sokmo sets up services, Caddy and the scheduler on{' '}
                                {server?.name || 'the selected server'}. Deploy a successful build from{' '}
                                {branch || 'the selected branch'} to serve traffic.
                            </p>
                            <p>
                                Health check · <code>{values.health_path}</code>
                            </p>
                        </Context>
                        {source.data?.workflow === false && (
                            <WorkflowHelp
                                repository={repository}
                                branch={branch}
                                binary_name={binary_name}
                                runtime={runtime}
                                command={source.data.go_command}
                            />
                        )}
                    </>
                }
            >
                <Card as="section" aria-labelledby="site-details-title">
                    <CardHeader id="site-details-title" title="Site details" icon="site" />
                    <form ref={formRef} onSubmit={submit} className="flex flex-col" noValidate>
                        <div className="flex flex-col gap-5 border-t border-line px-4 pt-4 pb-5">
                            <SiteNameField
                                value={draft}
                                onChange={(value) => set('name', value)}
                                normalize={slugify}
                                error={form.errors.name ?? nameError}
                                hint={
                                    <span aria-live="polite" className="[overflow-wrap:anywhere]">
                                        {name && (
                                            <>
                                                Site name <code className="text-fg">{name}</code> ·{' '}
                                            </>
                                        )}
                                        {name && !nameError ? (
                                            <>
                                                permanent folder <code>{name}/</code> · units <code>{name}-*</code>
                                            </>
                                        ) : (
                                            'Use lowercase letters, digits and single hyphens.'
                                        )}
                                    </span>
                                }
                            />
                            <div className="flex flex-wrap items-center justify-between gap-2 text-[13px]">
                                <span className="font-mono text-fg [overflow-wrap:anywhere]">{repository}</span>
                                <Button
                                    variant="default"
                                    size="sm"
                                    aria-describedby={errors.repository ? 'repository-error' : undefined}
                                    onClick={() => set('repository', '')}
                                >
                                    Change repository
                                </Button>
                            </div>
                            {errors.repository && (
                                <p id="repository-error" role="alert" className="text-xs text-danger-fg">
                                    {errors.repository}
                                </p>
                            )}
                            <Field label="Branch" error={errors.branch}>
                                {({ id, invalid, describedBy }) => (
                                    <Select
                                        id={id}
                                        aria-invalid={invalid}
                                        aria-describedby={describedBy}
                                        disabled={!branches.data?.branches.length}
                                        value={hasBranch ? branch : ''}
                                        onChange={(e) => set('branch', e.target.value)}
                                    >
                                        {!hasBranch && (
                                            <option disabled value="">
                                                {branches.loading
                                                    ? 'Loading branches…'
                                                    : branches.data?.branches.length
                                                      ? 'Choose a branch'
                                                      : 'No branches'}
                                            </option>
                                        )}
                                        {branches.data?.branches.map((name) => (
                                            <option key={name} value={name}>
                                                {name}
                                            </option>
                                        ))}
                                    </Select>
                                )}
                            </Field>
                            {branches.error && <GitHubError status={branches.error} retry={branches.retry} />}
                            {branches.data?.branches.length === 0 && (
                                <p className="text-xs text-fg-muted">
                                    Push your first commit to GitHub.{' '}
                                    <Button variant="default" size="sm" onClick={branches.retry}>
                                        Check again
                                    </Button>
                                </p>
                            )}
                            {source.loading && !source.data && !showFields ? (
                                <div
                                    role="status"
                                    className="flex min-h-[42px] items-center gap-2 rounded-md bg-sunken px-3 text-xs pointer-coarse:min-h-12"
                                >
                                    <span className="sr-only">Checking the build…</span>
                                    <Skeleton className="w-12" />
                                    <Skeleton className="w-24" />
                                </div>
                            ) : (
                                <>
                                    {(source.error || source.data?.workflow === null) && (
                                        <div className="text-xs text-fg-muted">
                                            Couldn’t check the workflow.{' '}
                                            <Button variant="default" size="sm" onClick={source.retry}>
                                                Try again
                                            </Button>
                                        </div>
                                    )}
                                    {!showFields && source.data?.runtime && (
                                        <div className="flex flex-wrap items-center gap-2 rounded-md bg-sunken px-3 py-2 text-xs text-fg-muted">
                                            <RuntimeChip runtime={runtime} />
                                            {source.data.binary && (
                                                <code className="min-w-0 [overflow-wrap:anywhere]">{binary_name}</code>
                                            )}
                                            <Button
                                                className="ml-auto"
                                                variant="invisible"
                                                size="sm"
                                                onClick={() => setEditing(true)}
                                            >
                                                Change
                                            </Button>
                                        </div>
                                    )}
                                    {(showFields || !source.data?.runtime) && (
                                        <Choice<SiteRuntime>
                                            legend="Runtime"
                                            name="runtime"
                                            value={runtime}
                                            onChange={(value) => {
                                                setRuntimeTouched(true);
                                                form.setData('runtime', value);
                                            }}
                                            error={form.errors.runtime}
                                            options={[
                                                {
                                                    value: 'rust',
                                                    label: 'Rust',
                                                    description: 'Laravel for Rust',
                                                },
                                                { value: 'go', label: 'Go', description: 'Laravel for Go' },
                                            ]}
                                        />
                                    )}
                                    {(showFields || !source.data?.binary) && (
                                        <Field
                                            label="Binary name"
                                            hint="The file your CI build produces."
                                            error={form.errors.binary_name}
                                        >
                                            {({ id, describedBy, invalid }) => (
                                                <TextInput
                                                    id={id}
                                                    mono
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
                                    )}
                                </>
                            )}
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
                                    <Select
                                        id={id}
                                        aria-describedby={describedBy}
                                        aria-invalid={invalid}
                                        value={form.data.server_id}
                                        onChange={(event) => {
                                            const next = event.target.value;
                                            const address = ready.find((s) => s.id === next)?.ip_address;
                                            if (ip && address && domain === temporaryAddress(ip))
                                                set('domain', temporaryAddress(address));
                                            form.setData((data) => ({ ...data, ...defaults(next) }));
                                            form.clearErrors('database', 'database_server_id');
                                            set('server_id', next);
                                            set('share_with', null);
                                            form.clearErrors('name', 'share_with', 'user_name');
                                        }}
                                        required
                                    >
                                        {form.data.server_id === '' && (
                                            <option value="" disabled>
                                                Pick a ready server
                                            </option>
                                        )}
                                        {servers.map((server) => (
                                            <option key={server.id} value={server.id} disabled={!isReady(server)}>
                                                {showProject &&
                                                    `${projects.find((p) => p.id === server.project_id)?.name} · `}
                                                {isReady(server)
                                                    ? server.name
                                                    : `${server.name} (${serverState[server.status ?? ''] ?? server.status})`}
                                            </option>
                                        ))}
                                    </Select>
                                )}
                            </Field>

                            {showProject && server && (
                                <Field label="Project" error={errors.project_id}>
                                    {({ id, describedBy, invalid }) => (
                                        <Select
                                            id={id}
                                            aria-describedby={describedBy}
                                            aria-invalid={invalid}
                                            value={project_id}
                                            onChange={(event) => {
                                                form.clearErrors('project_id');
                                                form.setData('project_id', event.target.value);
                                            }}
                                        >
                                            {projects.map((project) => (
                                                <option key={project.id} value={project.id}>
                                                    {project.name}
                                                </option>
                                            ))}
                                        </Select>
                                    )}
                                </Field>
                            )}

                            <Field label="Domain" error={form.errors.domain}>
                                {({ id, describedBy, invalid }) => (
                                    <TextInput
                                        id={id}
                                        mono
                                        aria-describedby={describedBy}
                                        aria-invalid={invalid}
                                        value={form.data.domain}
                                        onChange={(event) => set('domain', event.target.value.trim().toLowerCase())}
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

                            {server && (
                                <fieldset
                                    className="grid min-w-0 gap-2"
                                    aria-describedby={
                                        errors.database || errors.database_server_id ? 'database-error' : undefined
                                    }
                                >
                                    <legend className="mb-2 text-[12.5px] font-medium text-fg">Database</legend>
                                    <div className="flex flex-col gap-2 sm:flex-row">
                                        {(
                                            [
                                                ['local', 'This server'],
                                                ['server', 'A database server'],
                                                ['none', 'None'],
                                            ] as const
                                        ).map(([value, label]) =>
                                            value === 'local' && server.role === 'app' ? null : (
                                                <label
                                                    key={value}
                                                    className="flex flex-1 cursor-pointer items-center gap-2 rounded-lg border border-line bg-subtle px-3 py-2.5 text-ui text-fg-2 hover:border-line-strong has-checked:border-accent-line has-checked:bg-accent-muted has-checked:text-fg has-focus-visible:outline-2 has-focus-visible:outline-accent-fg"
                                                >
                                                    <input
                                                        type="radio"
                                                        className="size-3.5 accent-accent-fg"
                                                        name="database"
                                                        value={value}
                                                        checked={form.data.database === value}
                                                        onChange={() => {
                                                            form.clearErrors('database', 'database_server_id');
                                                            form.setData((data) => ({
                                                                ...data,
                                                                database: value,
                                                                database_server_id:
                                                                    value === 'server'
                                                                        ? (database_servers[0]?.id ?? null)
                                                                        : null,
                                                            }));
                                                        }}
                                                    />
                                                    {label}
                                                </label>
                                            ),
                                        )}
                                    </div>
                                    {form.data.database === 'server' && (
                                        <>
                                            {database_servers.length ? (
                                                <Select
                                                    aria-label="Database server"
                                                    name="database_server_id"
                                                    value={form.data.database_server_id ?? ''}
                                                    onChange={(event) => set('database_server_id', event.target.value)}
                                                >
                                                    {database_servers.map((db) => (
                                                        <option key={db.id} value={db.id}>
                                                            {db.name}
                                                        </option>
                                                    ))}
                                                </Select>
                                            ) : null}
                                            <p className="text-ui text-fg-muted">
                                                {!host
                                                    ? 'No database servers are ready. Select None to continue without a database.'
                                                    : privateNetwork
                                                      ? 'Private network if reachable. Otherwise over the internet, encrypted.'
                                                      : 'Connects over the internet, encrypted.'}
                                            </p>
                                        </>
                                    )}
                                    {(errors.database || errors.database_server_id) && (
                                        <p id="database-error" role="alert" className="text-ui text-danger-fg">
                                            {errors.database ?? errors.database_server_id}
                                        </p>
                                    )}
                                </fieldset>
                            )}
                            <SiteUser
                                key={server_id}
                                name={user_name}
                                shareWith={form.data.share_with}
                                sites={server?.site_users ?? []}
                                error={errors.user_name ?? errors.share_with}
                                change={(user_name, share_with) => {
                                    form.clearErrors('user_name', 'share_with');
                                    form.setData((data) => ({ ...data, user_name, share_with }));
                                }}
                            />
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
                                            Port, health path, aliases, redirects and workers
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
                                                            event.target.value === '' ? '' : Number(event.target.value),
                                                        )
                                                    }
                                                />
                                            )}
                                        </Field>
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
                                                    value={form.data.health_path}
                                                    onChange={(event) => set('health_path', event.target.value.trim())}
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
                        <ActionBar sticky cancel="/sites" busy={form.processing}>
                            <Button
                                type="submit"
                                icon="site"
                                variant="primary"
                                disabled={!hasBranch || source.loading || !ready.length}
                                loading={form.processing}
                                loadingText="Creating…"
                            >
                                Create site
                            </Button>
                        </ActionBar>
                    </form>
                </Card>
            </FormLayout>
        </>
    );
}
