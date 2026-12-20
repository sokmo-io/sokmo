import { FormLayout } from '@/layouts/FormLayout';
import { ActionBar } from '@/components/ActionBar';
import { usePermissions } from '@/hooks/usePermissions';
import { router, useForm } from '@inertiajs/react';
import { useRef, useState, type FormEvent } from 'react';

import { ConfirmButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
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
    const canManage = can_manage === true;
    const { deploy } = usePermissions();
    const asked = useQueryParam('key') ?? '';
    const form = useForm<EnvForm>({ key: asked.toUpperCase(), value: '' });
    const exists = keys.some((entry) => entry.key === form.data.key);
    const formRef = useRef<HTMLFormElement>(null);
    const keyRef = useRef<HTMLInputElement>(null);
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
                    setRestartError(errors.daemon ?? Object.values(errors)[0] ?? 'Couldn’t restart the app.'),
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
                onError: (errors) => setRemoveError(errors.key ?? errors.remove ?? `Couldn’t remove ${key}.`),
                onFinish: () => setRemoving(null),
            },
        );
    }

    const inventory = (
        <section
            aria-labelledby={keys.length > 0 ? 'keys-title' : undefined}
            aria-label={keys.length === 0 ? 'Keys' : undefined}
            className="flex min-w-0 flex-col gap-3"
        >
            <FormAlert messages={[removeError]} />
            {keys.length === 0 ? (
                <EmptyState
                    art="environment"
                    title="No keys yet"
                    action={
                        canManage && (
                            <EmptyStateAction onClick={() => keyRef.current?.focus()}>Add a key</EmptyStateAction>
                        )
                    }
                >
                    {canManage
                        ? 'Add keys like DATABASE_URL to the .env file shared by every release.'
                        : 'An owner or admin can add environment keys for this site.'}
                </EmptyState>
            ) : (
                <Card>
                    <CardHeader
                        id="keys-title"
                        title="Keys"
                        icon="env"
                        description={`${keys.length} set · values hidden`}
                    />
                    <ul className="flex flex-col divide-y border-t border-line">
                        {keys.map((entry) => (
                            <li
                                key={entry.key}
                                className="flex min-h-12 items-center gap-x-3 px-4 py-2 transition-colors duration-100 hover:bg-hover"
                            >
                                <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                                    <span className="font-mono text-[12.5px] font-medium break-all text-fg">
                                        {entry.key}
                                    </span>
                                    <span className="font-mono text-[11px] break-all text-fg-subtle">
                                        <span className="sr-only">Value hidden: </span>
                                        {entry.masked}
                                    </span>
                                </span>
                                {canManage && (
                                    <span className="ml-auto flex shrink-0 items-center gap-1">
                                        <Button
                                            variant="invisible"
                                            size="sm"
                                            className="tap-compact pointer-coarse:h-8!"
                                            onClick={() => edit(entry.key)}
                                        >
                                            Change<span className="sr-only"> {entry.key}</span>
                                        </Button>
                                        <ConfirmButton
                                            question={`Remove ${entry.key}?`}
                                            description={
                                                <>
                                                    Sokmo deletes it from {site.domain}&apos;s shared .env. The running
                                                    app keeps the old value until it restarts or deploys, and an app
                                                    that needs the key will fail its health check then.
                                                </>
                                            }
                                            confirmLabel="Remove key"
                                            busyLabel="Removing…"
                                            dialogIcon="env"
                                            variant="invisible"
                                            size="sm"
                                            className="tap-compact text-danger-fg! hover:bg-danger-muted! pointer-coarse:h-8!"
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
    );
    return (
        <>
            <PageHeader
                icon="env"
                crumbs={[
                    { label: 'Sites', href: '/sites' },
                    { label: site.domain, href: `/sites/${site.id}` },
                    { label: 'Environment' },
                ]}
                title="Environment"
                description={`The keys in ${site.domain}'s shared .env. Values are encrypted and never sent back to this page, not even to you. The app reads a change when it restarts or deploys.`}
                actions={
                    deploy && (
                        <ConfirmButton
                            icon="settings"
                            question={`Restart ${site.domain}?`}
                            description="Sokmo restarts the web server and the queue worker, so they read the .env again. Requests that arrive in the second it takes may fail, and a running job goes back on the queue."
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
                    Only owners and admins of this team can add, change or remove keys.
                </Banner>
            )}

            <FormLayout aside={canManage && inventory} asideFirst>
                {canManage ? (
                    <Card as="section" aria-labelledby="set-title">
                        <CardHeader
                            id="set-title"
                            icon="env"
                            title={exists ? 'Change a key' : 'Add a key'}
                            description="encrypted at rest"
                        />
                        <form ref={formRef} onSubmit={submit} className="flex flex-col" noValidate>
                            <div className="flex flex-col gap-4 border-t border-line px-4 pt-4 pb-5">
                                <Field
                                    label="Key"
                                    hint="Capital letters, digits and underscores."
                                    error={form.errors.key}
                                >
                                    {({ id, describedBy, invalid }) => (
                                        <TextInput
                                            ref={keyRef}
                                            id={id}
                                            mono
                                            aria-describedby={describedBy}
                                            aria-invalid={invalid}
                                            value={form.data.key}
                                            onChange={(event) => form.setData('key', event.target.value.toUpperCase())}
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
                            </div>
                            <div className="flex border-t border-line px-4 py-3">
                                <ActionBar
                                    cancel={
                                        form.isDirty || exists
                                            ? () => {
                                                  form.reset();
                                                  form.clearErrors();
                                              }
                                            : undefined
                                    }
                                    busy={form.processing}
                                >
                                    <Button
                                        type="submit"
                                        variant="primary"
                                        loading={form.processing}
                                        loadingText="Saving…"
                                    >
                                        {exists ? 'Replace value' : 'Save key'}
                                    </Button>
                                </ActionBar>
                            </div>
                        </form>
                    </Card>
                ) : (
                    inventory
                )}
            </FormLayout>
        </>
    );
}
