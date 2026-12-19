import { router, useForm } from '@inertiajs/react';
import { useRef, useState, type FormEvent } from 'react';

import { ConfirmButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { EmptyState } from '@/components/EmptyState';
import { Field, TextArea, TextInput } from '@/components/Field';
import { Banner, FormAlert } from '@/components/FormAlert';
import { PageHeader } from '@/components/PageHeader';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { useQueryParam } from '@/hooks/useQueryParam';
import { checkEnvKey, compact } from '@/lib/validate';
import type { SiteEnvironmentPageProps } from '@/types/pages';

interface EnvForm {
    key: string;
    value: string;
}

function check(data: EnvForm) {
    return compact<keyof EnvForm>({
        key: checkEnvKey(data.key),
        value: data.value === '' ? 'Enter a value. To delete the key, use Remove in the list.' : undefined,
    });
}

export default function SitesEnvironment({ site, keys, can_manage }: SiteEnvironmentPageProps) {
    // Owners and admins change the .env; everyone else reads the key names. Missing = allowed.
    const canManage = can_manage !== false;
    const asked = useQueryParam('key') ?? '';
    const form = useForm<EnvForm>({ key: asked.toUpperCase(), value: '' });
    const exists = keys.some((entry) => entry.key === form.data.key);
    const formRef = useRef<HTMLFormElement>(null);
    const valueRef = useRef<HTMLTextAreaElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const [removing, setRemoving] = useState<string | null>(null);
    const [removeError, setRemoveError] = useState<string | null>(null);
    const [restarting, setRestarting] = useState(false);
    const [restartError, setRestartError] = useState<string | null>(null);
    const canRestart = (site.setup_status ?? 'ok') === 'ok';

    /** Restarts the web server and the worker, so they read the new .env. */
    function restart() {
        router.post(
            `/sites/${site.id}/restart`,
            {},
            {
                preserveScroll: true,
                onStart: () => {
                    setRestarting(true);
                    setRestartError(null);
                },
                onError: (errors) =>
                    setRestartError(errors.daemon ?? Object.values(errors)[0] ?? 'Oyen couldn’t restart the app.'),
                onFinish: () => setRestarting(false),
            },
        );
    }

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        const problems = check(form.data);
        if (Object.keys(problems).length > 0) {
            form.clearErrors();
            form.setError(problems as Record<keyof EnvForm, string>);
            focusError();
            return;
        }
        form.post(`/sites/${site.id}/environment`, {
            preserveScroll: true,
            onSuccess: () => form.reset(),
            onError: focusError,
        });
    }

    function edit(key: string) {
        form.clearErrors();
        form.setData({ key, value: '' });
        valueRef.current?.focus();
    }

    function remove(key: string) {
        router.post(
            `/sites/${site.id}/environment`,
            { key, remove: 1 },
            {
                preserveScroll: true,
                onStart: () => {
                    setRemoving(key);
                    setRemoveError(null);
                },
                onError: (errors) => setRemoveError(errors.key ?? errors.remove ?? `Oyen couldn’t remove ${key}.`),
                onFinish: () => setRemoving(null),
            },
        );
    }

    return (
        <>
            <PageHeader
                icon="env"
                crumbs={[
                    { label: 'sites', href: '/sites' },
                    { label: site.domain, href: `/sites/${site.id}` },
                    { label: 'environment' },
                ]}
                title="Environment"
                description={`The keys in ${site.domain}'s shared .env. Values are encrypted and never sent back to this page, not even to you. The app reads a change when it restarts or deploys.`}
                actions={
                    canManage && (
                        <ConfirmButton
                            icon="settings"
                            question={`Restart ${site.domain}?`}
                            description="Oyen restarts the web server and the queue worker, so they read the .env again. Requests that arrive in the second it takes may fail, and a running job goes back on the queue."
                            confirmLabel="Restart the app"
                            busyLabel="Restarting…"
                            onConfirm={restart}
                            busy={restarting}
                            disabled={!canRestart}
                        >
                            Restart the app
                        </ConfirmButton>
                    )
                }
            />

            <FormAlert title="Restart failed" messages={[restartError]} />

            {!canManage && (
                <Banner tone="info" title="Read only">
                    Only owners and admins of this team can add, change or remove keys, or restart the app.
                </Banner>
            )}

            <div className="flex flex-wrap items-start gap-6">
                <section
                    aria-labelledby={keys.length > 0 ? 'keys-title' : undefined}
                    aria-label={keys.length === 0 ? 'Keys' : undefined}
                    className="flex min-w-0 flex-[999_1_520px] flex-col gap-3"
                >
                    <FormAlert messages={[removeError]} />
                    {keys.length === 0 ? (
                        <EmptyState scene="empty-sites" title="No keys yet" level="h2">
                            Add the keys your app reads, like{' '}
                            <code className="rounded-sm bg-subtle px-1 font-mono text-xs text-fg">DATABASE_URL</code> or{' '}
                            <code className="rounded-sm bg-subtle px-1 font-mono text-xs text-fg">APP_KEY</code>. Oyen
                            links the file into every release.
                        </EmptyState>
                    ) : (
                        <Card>
                            <CardHeader
                                id="keys-title"
                                title="Keys"
                                actions={<span className="nums text-xs text-fg-muted">{keys.length} set</span>}
                            />
                            <ul className="flex flex-col divide-y divide-line-muted">
                                {keys.map((entry) => (
                                    <li
                                        key={entry.key}
                                        className="flex flex-wrap items-center gap-x-4 gap-y-1 px-4 py-2.5"
                                    >
                                        <span className="flex min-w-0 flex-[1_1_220px] flex-col gap-0.5">
                                            <span className="font-mono text-[13px] font-semibold break-all text-fg">
                                                {entry.key}
                                            </span>
                                            <span className="font-mono text-xs break-all text-fg-muted">
                                                <span className="sr-only">Value hidden: </span>
                                                {entry.masked}
                                            </span>
                                        </span>
                                        {canManage && (
                                            <span className="ml-auto flex items-center gap-1">
                                                <Button variant="invisible" onClick={() => edit(entry.key)}>
                                                    Change<span className="sr-only"> {entry.key}</span>
                                                </Button>
                                                <ConfirmButton
                                                    question={`Remove ${entry.key}?`}
                                                    description={
                                                        <>
                                                            Oyen deletes it from {site.domain}&apos;s shared .env. The
                                                            running app keeps the old value until it restarts or
                                                            deploys, and an app that needs the key will fail its health
                                                            check then.
                                                        </>
                                                    }
                                                    confirmLabel="Remove key"
                                                    busyLabel="Removing…"
                                                    dialogIcon="env"
                                                    variant="danger"
                                                    onConfirm={() => remove(entry.key)}
                                                    busy={removing === entry.key}
                                                    disabled={removing !== null && removing !== entry.key}
                                                    srLabel={entry.key}
                                                >
                                                    Remove
                                                </ConfirmButton>
                                            </span>
                                        )}
                                    </li>
                                ))}
                            </ul>
                        </Card>
                    )}
                </section>

                {canManage && (
                    <Card as="section" aria-labelledby="set-title" className="min-w-0 flex-[1_1_320px]">
                        <CardHeader id="set-title" title={exists ? 'Change a key' : 'Add a key'} />
                        <form ref={formRef} onSubmit={submit} className="flex flex-col gap-4 p-4" noValidate>
                            <Field label="Key" hint="Capital letters, digits and underscores." error={form.errors.key}>
                                {({ id, describedBy, invalid }) => (
                                    <TextInput
                                        id={id}
                                        mono
                                        aria-describedby={describedBy}
                                        aria-invalid={invalid}
                                        value={form.data.key}
                                        onChange={(event) =>
                                            form.setData(
                                                'key',
                                                event.target.value.toUpperCase().replace(/[^A-Z0-9_]/g, '_'),
                                            )
                                        }
                                        placeholder="ORDER_EXPORT_BUCKET"
                                        autoComplete="off"
                                        autoCapitalize="characters"
                                        spellCheck={false}
                                        required
                                    />
                                )}
                            </Field>
                            <Field
                                label="Value"
                                hint={exists ? 'This replaces the current value.' : undefined}
                                error={form.errors.value}
                            >
                                {({ id, describedBy, invalid }) => (
                                    <TextArea
                                        ref={valueRef}
                                        id={id}
                                        aria-describedby={describedBy}
                                        aria-invalid={invalid}
                                        value={form.data.value}
                                        onChange={(event) => form.setData('value', event.target.value)}
                                        autoComplete="off"
                                        spellCheck={false}
                                        rows={3}
                                    />
                                )}
                            </Field>
                            <Button
                                type="submit"
                                loading={form.processing}
                                loadingText="Saving…"
                                className="self-start"
                            >
                                {exists ? 'Replace value' : 'Save key'}
                            </Button>
                        </form>
                    </Card>
                )}
            </div>
        </>
    );
}
