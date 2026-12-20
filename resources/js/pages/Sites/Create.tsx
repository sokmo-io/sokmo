import { useForm } from '@inertiajs/react';
import { useRef, useState, type FormEvent, type ReactNode } from 'react';

import { ChevronRight } from '@/components/icons';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { EmptyState } from '@/components/EmptyState';
import { Choice, Field, Select, TextInput } from '@/components/Field';
import { PageHeader } from '@/components/PageHeader';
import { hasSettingsError, SiteSettingsFields, type SiteSettingsValue } from '@/components/SiteSettingsFields';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { useQueryParam } from '@/hooks/useQueryParam';
import {
    checkDomain,
    checkPath,
    checkPort,
    checkRepository,
    checkRequired,
    compact,
    domainFrom,
    repositoryFrom,
    type Errors,
} from '@/lib/validate';
import type { PublicId, ServerOption } from '@/types/models';
import type { SiteCreatePageProps } from '@/types/pages';

type SiteRuntime = 'rust' | 'go';

interface SiteForm extends SiteSettingsValue {
    server_id: PublicId;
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

function check(data: SiteForm): Errors<SiteField> {
    return compact<SiteField>({
        server_id: data.server_id === '' ? 'Pick the server this site runs on.' : undefined,
        domain: checkDomain(data.domain),
        repository: checkRepository(data.repository),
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
    waiting: 'Waiting for its key',
    provisioning: 'still setting up',
    failed: 'setup failed',
};

/** "acme/shop-api" → "shop-api". */
function binaryFromRepository(repository: string): string {
    const name = repository.split('/').pop() ?? '';
    return name.replace(/\.git$/, '').trim();
}

export default function SitesCreate({ servers }: SiteCreatePageProps) {
    const wanted = useQueryParam('server') ?? '';
    // ⌘K's "Create a site for '…'" passes what was typed.
    const typedDomain = (useQueryParam('domain') ?? '').trim().toLowerCase();
    // A site can only go on a ready server; never preselect one that is setting up or failed.
    const ready = servers.filter(isReady);
    const preselected: PublicId =
        ready.find((server) => server.id === wanted)?.id ?? (ready.length > 0 ? ready[0].id : '');
    const notReady = servers.length - ready.length;
    const [binaryTouched, setBinaryTouched] = useState(false);

    const form = useForm<SiteForm>({
        server_id: preselected,
        domain: typedDomain,
        repository: '',
        branch: 'main',
        runtime: 'rust',
        binary_name: '',
        port: '',
        health_path: '/up',
        aliases: [],
        www_redirect: false,
        workers: 1,
        queues: [],
    });
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const errors = form.errors as Record<string, string | undefined>;
    const [advancedOpen, setAdvancedOpen] = useState(false);
    // An error inside Advanced keeps it open in the same render, so focus can reach the field.
    const advancedError = hasSettingsError(errors);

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
            const message = check({ ...form.data, [field]: value } as SiteForm)[field];
            if (message) {
                form.setError(field, message);
            } else {
                form.clearErrors(field);
            }
        }
    }

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        const problems = check(form.data);
        if (Object.keys(problems).length > 0) {
            form.clearErrors();
            form.setError(problems as Record<SiteField, string>);
            focusError();
            return;
        }
        form.transform(({ port, ...rest }) => (port === '' ? rest : { ...rest, port }));
        form.post('/sites', { onError: focusError });
    }

    if (servers.length === 0) {
        return (
            <>
                <PageHeader
                    icon="site"
                    crumbs={[{ label: 'Sites', href: '/sites' }, { label: 'New site' }]}
                    title="Create a site"
                />
                <EmptyState
                    art="servers"
                    title="Add a server first"
                    action={
                        <Button href="/servers/create" icon="server" variant="primary">
                            Add a server
                        </Button>
                    }
                >
                    A site runs on one of your servers. Add a server, wait for setup to finish, then come back here.
                </EmptyState>
            </>
        );
    }

    return (
        <>
            <PageHeader
                icon="site"
                crumbs={[{ label: 'Sites', href: '/sites' }, { label: 'New site' }]}
                title="Create a site"
                description="Point a domain and a GitHub repo at a server. CI builds the binary; Sokmo downloads it, switches it in and checks its health."
            />

            <div className="flex flex-wrap items-start gap-4">
                <Card as="section" aria-labelledby="site-details-title" className="min-w-0 flex-[999_1_520px]">
                    <CardHeader
                        id="site-details-title"
                        title="Site details"
                        icon="site"
                        description="server, domain, repository and runtime"
                    />
                    <form ref={formRef} onSubmit={submit} className="flex flex-col" noValidate>
                        <div className="flex flex-col gap-5 border-t border-line px-4 pt-4 pb-5">
                            <Field
                                label="Server"
                                error={form.errors.server_id}
                                hint={
                                    ready.length === 0
                                        ? 'None of your servers is ready yet. Open Servers to finish setup.'
                                        : notReady > 0
                                          ? 'Only ready servers can take a site. The others are listed with their state.'
                                          : undefined
                                }
                            >
                                {({ id, describedBy, invalid }) => (
                                    <Select
                                        id={id}
                                        aria-describedby={describedBy}
                                        aria-invalid={invalid}
                                        value={form.data.server_id}
                                        onChange={(event) => set('server_id', event.target.value)}
                                        required
                                    >
                                        {form.data.server_id === '' && (
                                            <option value="" disabled>
                                                Pick a ready server
                                            </option>
                                        )}
                                        {servers.map((server) => (
                                            <option key={server.id} value={server.id} disabled={!isReady(server)}>
                                                {isReady(server)
                                                    ? server.name
                                                    : `${server.name} (${serverState[server.status ?? ''] ?? server.status})`}
                                            </option>
                                        ))}
                                    </Select>
                                )}
                            </Field>

                            <Field
                                label="Domain"
                                hint="Point its DNS at the server. Caddy gets the HTTPS certificate."
                                error={form.errors.domain}
                            >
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

                            <div className="grid grid-cols-1 gap-5 sm:grid-cols-[minmax(0,1fr)_180px]">
                                <Field label="GitHub repository" hint="owner/name" error={form.errors.repository}>
                                    {({ id, describedBy, invalid }) => (
                                        <TextInput
                                            id={id}
                                            mono
                                            aria-describedby={describedBy}
                                            aria-invalid={invalid}
                                            value={form.data.repository}
                                            onChange={(event) => {
                                                const repository = event.target.value.trim();
                                                set('repository', repository);
                                                if (!binaryTouched) {
                                                    set('binary_name', binaryFromRepository(repository));
                                                }
                                            }}
                                            onBlur={(event) => {
                                                const repository = repositoryFrom(event.target.value);
                                                if (repository !== form.data.repository) {
                                                    form.setData((data) => ({
                                                        ...data,
                                                        repository,
                                                        binary_name: binaryTouched
                                                            ? data.binary_name
                                                            : binaryFromRepository(repository),
                                                    }));
                                                }
                                            }}
                                            placeholder="acme/shop"
                                            autoComplete="off"
                                            autoCapitalize="none"
                                            spellCheck={false}
                                            required
                                        />
                                    )}
                                </Field>
                                <Field label="Branch" error={form.errors.branch}>
                                    {({ id, describedBy, invalid }) => (
                                        <TextInput
                                            id={id}
                                            mono
                                            aria-describedby={describedBy}
                                            aria-invalid={invalid}
                                            value={form.data.branch}
                                            onChange={(event) => set('branch', event.target.value.trim())}
                                            autoComplete="off"
                                            autoCapitalize="none"
                                            spellCheck={false}
                                            required
                                        />
                                    )}
                                </Field>
                            </div>

                            <Choice<SiteRuntime>
                                legend="Runtime"
                                name="runtime"
                                value={form.data.runtime}
                                onChange={(value) => form.setData('runtime', value)}
                                error={form.errors.runtime}
                                options={[
                                    {
                                        value: 'rust',
                                        label: 'Rust',
                                        description: 'Laravel for Rust, or any Rust binary',
                                    },
                                    { value: 'go', label: 'Go', description: 'Laravel for Go, or any Go binary' },
                                ]}
                            />

                            <div className="grid grid-cols-1 gap-5 sm:grid-cols-[minmax(0,1fr)_140px_160px]">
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
                                            value={form.data.binary_name}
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
                                <Field label="Port" hint="Leave empty to pick a free one." error={form.errors.port}>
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
                                                set('port', event.target.value === '' ? '' : Number(event.target.value))
                                            }
                                        />
                                    )}
                                </Field>
                                <Field label="Health path" error={form.errors.health_path}>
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
                                            Aliases, www redirect, queue workers and queues. You can change them later.
                                        </span>
                                    </span>
                                    {advancedError && (
                                        <span className="ml-auto shrink-0 text-[12px] font-medium text-danger-fg">
                                            Needs a fix
                                        </span>
                                    )}
                                </summary>
                                <div className="border-t border-line px-3 pt-4 pb-4">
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
                        <div className="flex flex-wrap gap-2 border-t border-line px-4 py-3">
                            <Button
                                type="submit"
                                icon="site"
                                variant="primary"
                                loading={form.processing}
                                loadingText="Creating…"
                            >
                                Create site
                            </Button>
                            <Button href="/sites" variant="default">
                                Cancel
                            </Button>
                        </div>
                    </form>
                </Card>

                <Card as="aside" aria-labelledby="how-title" className="min-w-0 flex-[1_1_300px]">
                    <CardHeader
                        id="how-title"
                        title="How a deploy works"
                        icon="deploy"
                        description="three steps, every push"
                    />
                    <ol className="flex flex-col gap-3.5 border-t border-line p-4 text-[12.5px] leading-snug text-fg-muted">
                        <HowStep n={1} icon="github">
                            You push to the branch. GitHub Actions builds the binary.
                        </HowStep>
                        <HowStep n={2} icon="server">
                            Sokmo downloads it, runs migrations and switches it in.
                        </HowStep>
                        <HowStep n={3} icon="health">
                            Sokmo checks{' '}
                            <code className="rounded-[4px] border border-line bg-subtle px-1 font-mono text-[11.5px] text-fg">
                                {form.data.health_path || '/up'}
                            </code>
                            . If it fails, the deploy rolls back automatically.
                        </HowStep>
                    </ol>
                </Card>
            </div>
        </>
    );
}

function HowStep({ n, icon, children }: { n: number; icon: 'github' | 'server' | 'health'; children: ReactNode }) {
    return (
        <li className="flex items-start gap-3">
            <span
                className="num grid size-[22px] shrink-0 place-items-center rounded-full border border-line-strong text-[10.5px] text-fg-muted"
                data-step={icon}
            >
                <span aria-hidden="true">{n}</span>
                <span className="sr-only">Step {n}:</span>
            </span>
            <span className="pt-0.5">{children}</span>
        </li>
    );
}
