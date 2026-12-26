import { FormLayout } from '@/layouts/FormLayout';
import { ActionBar } from '@/components/ActionBar';
import { router, usePage } from '@inertiajs/react';
import { useEffect, useMemo, useRef, useState, type FormEvent, type ReactNode } from 'react';

import { ConfirmButton, CopyButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Field, TextInput } from '@/components/Field';
import { Banner, FormAlert } from '@/components/FormAlert';
import { NextStep } from '@/components/FirstRun';
import { GuideLink } from '@/components/GuideLink';
import { Icon } from '@/components/Icon';
import { PageHeader } from '@/components/PageHeader';
import { StatusChip } from '@/components/SettingsNav';
import { Webhook } from '@/components/icons';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { cn } from '@/lib/cn';
import type { GitHubShowPageProps } from '@/types/pages';

/** GitHub logins: letters, digits and single hyphens inside, at most 39 characters. */
const LOGIN = /^[A-Za-z0-9](?:-?[A-Za-z0-9])*$/;

/** The organization the register URL points at, or null for the owner's own account. */
function organizationOf(registerUrl: string): string | null {
    try {
        const match = new URL(registerUrl).pathname.match(/^\/organizations\/([^/]+)\//);
        return match ? decodeURIComponent(match[1]) : null;
    } catch {
        return null;
    }
}

interface ManifestSummary {
    permissions: Array<[string, string]>;
    events: string[];
}

/** What the manifest asks GitHub for, to show before the user leaves for GitHub. */
function summarise(manifest: string): ManifestSummary | null {
    try {
        const data: unknown = JSON.parse(manifest);
        if (typeof data !== 'object' || data === null) {
            return null;
        }
        const record = data as {
            default_permissions?: unknown;
            default_events?: unknown;
        };
        const permissions =
            typeof record.default_permissions === 'object' && record.default_permissions !== null
                ? Object.entries(record.default_permissions as Record<string, unknown>).map(
                      ([name, level]): [string, string] => [name, String(level)],
                  )
                : [];
        const events = Array.isArray(record.default_events) ? record.default_events.map(String) : [];
        return { permissions, events };
    } catch {
        return null;
    }
}

export default function GitHubShow({ app, manifest, register_url, webhook_url, can_manage }: GitHubShowPageProps) {
    const canManage = can_manage === true;
    const pageErrors = (usePage().props.errors ?? {}) as Record<string, string | undefined>;
    const registerForm = useRef<HTMLFormElement>(null);
    const [leaving, setLeaving] = useState(false);
    const organization = organizationOf(register_url);
    const asked = useMemo(() => summarise(manifest), [manifest]);

    // Coming back with the browser's back button restores this page from the cache, mid-"leaving".
    useEffect(() => {
        const reset = (event: PageTransitionEvent) => event.persisted && setLeaving(false);
        window.addEventListener('pageshow', reset);
        return () => window.removeEventListener('pageshow', reset);
    }, []);

    const flowErrors = [pageErrors.state, pageErrors.code, pageErrors.installation_id];

    return (
        <>
            <PageHeader
                title="GitHub"
                crumbs={[{ label: 'Connections', href: '/connections' }, { label: 'GitHub' }]}
                description="Sokmo deploys a push to a site's branch once it is built, by GitHub Actions or by the site's own server. For that it needs its own GitHub App on your account or organization."
            />
            <FormLayout
                aside={
                    canManage && (
                        <Card as="section" aria-labelledby="where-title">
                            <CardHeader
                                id="where-title"
                                icon="team"
                                title={app ? 'App ownership' : 'An organization’s repos?'}
                            />
                            <div className="flex flex-col gap-3 px-4 pt-1 pb-4">
                                {app ? (
                                    <>
                                        <p className="prose-width text-[12.5px] text-fg-muted">
                                            Register a new app if the old one was deleted on GitHub or you want it under
                                            another account. Sokmo forgets {app.name} here; delete it on GitHub
                                            yourself.
                                        </p>
                                        <OrganizationForm current={organization} />
                                        <div className="flex justify-end border-t border-line pt-3">
                                            <ConfirmButton
                                                icon="rollback"
                                                variant="danger"
                                                question={`Replace ${app.name}?`}
                                                description={
                                                    <>
                                                        Sokmo forgets {app.name} as soon as GitHub registers the new
                                                        app, and pushes stop deploying until you install the new one.
                                                        {organization ? ` The new app goes under ${organization}.` : ''}
                                                    </>
                                                }
                                                confirmLabel="Register a new app"
                                                onConfirm={() => {
                                                    setLeaving(true);
                                                    registerForm.current?.submit();
                                                }}
                                                busy={leaving}
                                            >
                                                Register a new app
                                            </ConfirmButton>
                                        </div>
                                    </>
                                ) : (
                                    <>
                                        <p className="prose-width text-[12.5px] text-fg-muted">
                                            Register the app under the organization that owns them. You need to be an
                                            owner of it.
                                        </p>
                                        <OrganizationForm current={organization} />
                                    </>
                                )}
                            </div>
                        </Card>
                    )
                }
            >
                <NextStep after="github" />
                <FormAlert title="GitHub didn’t finish connecting" messages={flowErrors} />

                {!canManage && (
                    <Banner tone="info" title="Read only">
                        Only team owners and admins can register or install the GitHub App.
                    </Banner>
                )}

                {/*
                 * GitHub's manifest flow: a plain form POST to github.com with the manifest JSON.
                 * A full page navigation on purpose, so it is not an Inertia form.
                 */}
                <form
                    ref={registerForm}
                    method="post"
                    action={register_url}
                    onSubmit={() => setLeaving(true)}
                    aria-label="Register the GitHub App"
                    className="contents"
                    noValidate
                >
                    <input type="hidden" name="manifest" value={manifest} />

                    {app ? (
                        <Card as="section" aria-labelledby="app-title">
                            <CardHeader title="GitHub App" icon="github" description="Repository access" />
                            <div className="flex flex-col gap-3 px-4 pt-1 pb-4">
                                <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
                                    <span
                                        aria-hidden="true"
                                        className="grid size-9 shrink-0 place-items-center rounded-lg border border-line-strong/70 bg-subtle text-fg-2"
                                    >
                                        <Icon name="github" size={16} />
                                    </span>
                                    <h2
                                        id="app-title"
                                        className="min-w-0 font-mono text-[13px] font-medium [overflow-wrap:anywhere]"
                                    >
                                        {app.name}
                                    </h2>
                                    {app.installed ? (
                                        <StatusChip tone="ok">connected</StatusChip>
                                    ) : (
                                        <StatusChip tone="warn">not installed yet</StatusChip>
                                    )}
                                </div>
                                <p className="max-w-2xl text-[12.5px] leading-relaxed text-fg-muted">
                                    {app.installed
                                        ? 'If a repository is missing, check which repositories the app can access.'
                                        : 'The app is registered. Install it on the repositories you deploy, so GitHub tells Sokmo about pushes.'}
                                </p>
                                <ActionBar>
                                    <Button href={app.html_url} external newTab variant="default" icon="settings">
                                        App settings on GitHub
                                    </Button>
                                    {canManage && app.install_url && (
                                        <Button href={app.install_url} external icon="github" variant="primary">
                                            {app.installed ? 'Choose repositories' : 'Install on repositories'}
                                        </Button>
                                    )}
                                </ActionBar>
                            </div>
                        </Card>
                    ) : (
                        <Card as="section" aria-labelledby="connect-title">
                            <CardHeader
                                id="connect-title"
                                title="Connect GitHub"
                                icon="github"
                                description="two steps on github.com"
                                actions={<StatusChip tone="muted">not connected</StatusChip>}
                            />
                            <div className="flex flex-col gap-4 px-4 pt-1 pb-4">
                                <ol className="flex flex-col gap-2.5 text-[12.5px]">
                                    <Step n={1}>
                                        <strong className="font-semibold">Register.</strong> GitHub opens with
                                        Sokmo&apos;s settings filled in. Check the name and press{' '}
                                        <em>Create GitHub App</em>.
                                    </Step>
                                    <Step n={2}>
                                        <strong className="font-semibold">Install.</strong> Pick the repositories Sokmo
                                        deploys. GitHub sends you back to Sokmo.
                                    </Step>
                                </ol>
                                <p className="prose-width text-[12.5px] text-fg-muted">
                                    Registering under{' '}
                                    {organization ? (
                                        <>
                                            the organization{' '}
                                            <strong className="font-semibold text-fg">{organization}</strong>
                                        </>
                                    ) : (
                                        <strong className="font-semibold text-fg">your own GitHub account</strong>
                                    )}
                                    . The private key and secrets go straight from GitHub to Sokmo and are stored
                                    encrypted.
                                </p>
                                <GuideLink to="connect-github" className="-mt-2.5" />
                                {canManage && (
                                    <ActionBar>
                                        <Button
                                            type="submit"
                                            icon="github"
                                            loading={leaving}
                                            loadingText="Opening GitHub"
                                        >
                                            Register on GitHub
                                        </Button>
                                    </ActionBar>
                                )}
                            </div>
                        </Card>
                    )}
                </form>

                <Card as="section" aria-labelledby="webhook-title">
                    <CardHeader
                        id="webhook-title"
                        title="Webhook"
                        icon="bolt"
                        description="signed deliveries from GitHub"
                    />
                    <div className="flex flex-col gap-3 px-4 pt-1 pb-4">
                        <p className="prose-width text-[12.5px] text-fg-muted">
                            GitHub sends pushes and finished workflow runs here. The manifest sets it for you, so there
                            is nothing to paste. Each delivery is checked against the app&apos;s secret.
                        </p>
                        <div className="flex items-center gap-2">
                            <span className="flex min-w-0 flex-1 items-center gap-2.5 rounded-md border border-line bg-sunken px-3 py-[7px]">
                                <Webhook size={14} aria-hidden="true" className="shrink-0 text-fg-2" />
                                <code
                                    title={webhook_url}
                                    className="min-w-0 truncate font-mono text-[12px] leading-[18px] text-fg"
                                >
                                    {webhook_url}
                                </code>
                            </span>
                            <CopyButton value={webhook_url} label="Copy" />
                        </div>
                    </div>
                    {asked && (asked.permissions.length > 0 || asked.events.length > 0) && (
                        <div className="flex flex-col gap-2.5 border-t border-line px-4 pt-3 pb-4">
                            <h3 className="lbl">What the app may do</h3>
                            <ul className="flex flex-wrap gap-1.5" aria-label="Permissions">
                                {asked.permissions.map(([name, level]) => (
                                    <li key={name}>
                                        <span
                                            className={cn(
                                                'inline-flex h-[20px] items-center rounded-[3px] border px-1.5 font-mono text-[10.5px]',
                                                level === 'write'
                                                    ? 'border-attention-line text-attention-fg'
                                                    : 'border-line-strong/70 text-fg-muted',
                                            )}
                                        >
                                            {name}
                                            <span className={level === 'write' ? 'font-medium' : 'text-fg'}>
                                                :{level}
                                            </span>
                                        </span>
                                    </li>
                                ))}
                            </ul>
                            {asked.events.length > 0 && (
                                <p className="prose-width text-[12.5px] text-fg-muted">
                                    Listens for{' '}
                                    {asked.events.map((event, index) => (
                                        <span key={event}>
                                            {index > 0 && (index === asked.events.length - 1 ? ' and ' : ', ')}
                                            <code className="font-mono text-[12px] text-fg">{event}</code>
                                        </span>
                                    ))}
                                    .
                                </p>
                            )}
                        </div>
                    )}
                </Card>
            </FormLayout>
        </>
    );
}

function Step({ n, children }: { n: number; children: ReactNode }) {
    return (
        <li className="flex items-start gap-3">
            <span
                aria-hidden="true"
                className="num grid size-[22px] shrink-0 place-items-center rounded-full border border-line-strong bg-panel text-[11px] text-fg-muted"
            >
                {n}
            </span>
            <span className="leading-relaxed">{children}</span>
        </li>
    );
}

/** Reloads the page for an organization, which gives the register form its URL. */
function OrganizationForm({ current }: { current: string | null }) {
    const serverError = (usePage().props.errors as Record<string, string | undefined> | undefined)?.organization;
    const [value, setValue] = useState(current ?? '');
    const [error, setError] = useState<string | undefined>(undefined);
    const [busy, setBusy] = useState(false);
    const formRef = useRef<HTMLFormElement>(null);
    const shown = error ?? serverError;
    const errors = useMemo(() => (shown ? { organization: shown } : {}), [shown]);
    const focusError = useFocusFirstError(formRef, errors);

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        const login = value.trim();
        if (login !== '' && (login.length > 39 || !LOGIN.test(login))) {
            setError('That isn’t a GitHub organization name. Use letters, digits and single hyphens.');
            focusError();
            return;
        }
        setError(undefined);
        router.get('/github', login === '' ? {} : { organization: login }, {
            preserveScroll: true,
            onStart: () => setBusy(true),
            onError: focusError,
            onFinish: () => setBusy(false),
        });
    }

    return (
        <form ref={formRef} onSubmit={submit} noValidate className="flex flex-col gap-3">
            <Field label="GitHub organization" hint="Leave it empty for your own account." error={shown}>
                {({ id, describedBy, invalid }) => (
                    <TextInput
                        id={id}
                        mono
                        aria-describedby={describedBy}
                        aria-invalid={invalid}
                        value={value}
                        onChange={(event) => {
                            setValue(event.target.value);
                            if (error) {
                                setError(undefined);
                            }
                        }}
                        placeholder="acme-labs"
                        autoComplete="off"
                        autoCapitalize="none"
                        spellCheck={false}
                        maxLength={39}
                    />
                )}
            </Field>
            <ActionBar
                cancel={
                    value !== (current ?? '')
                        ? () => {
                              setValue(current ?? '');
                              setError(undefined);
                          }
                        : undefined
                }
                busy={busy}
            >
                <Button type="submit" loading={busy} loadingText="Switching">
                    {value.trim() === '' ? 'Use my account' : 'Use this organization'}
                </Button>
            </ActionBar>
        </form>
    );
}
