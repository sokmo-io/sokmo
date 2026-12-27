import { useForm, usePage } from '@inertiajs/react';
import { useLayoutEffect, useRef, useState, type FormEvent } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card, CardBody, CardHeader } from '@/components/Card';
import { Field, TextInput } from '@/components/Field';
import { Banner, FormAlert } from '@/components/FormAlert';
import { SettingRow } from '@/components/PhoneRows';
import { named, Picker } from '@/components/Picker';
import { canRemove, SiteRemoval } from '@/components/site/SiteRemoval';
import { SiteDomainsCard } from '@/components/SiteDomains';
import { SiteRunsCard } from '@/components/SiteRuns';
import { SiteNameField, WorkerFields, type WorkerSettingsValue } from '@/components/SiteSettingsFields';
import { SshAccessCard } from '@/components/SshAccessCard';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { useRoomy } from '@/hooks/useWide';
import { Context, FormLayout } from '@/layouts/FormLayout';
import { cn } from '@/lib/cn';
import { plural } from '@/lib/format';
import type { Readiness } from '@/lib/siteReadiness';
import type { PublicId, SiteDetail } from '@/types/models';
import type { SiteShowPageProps } from '@/types/pages';

/** Whether a field, or one item of its list (`queues.3`), came back with an error. */
const hasErrorFor = (errors: Record<string, string | undefined>, field: string) =>
    Object.keys(errors).some((key) => errors[key] && (key === field || key.startsWith(`${field}.`)));

type Settings = WorkerSettingsValue & { name: string; project_id?: PublicId; port: number | '' };

const settingsOf = (site: SiteDetail): Settings => ({
    name: site.name,
    project_id: site.project_id,
    port: site.port ?? '',
    workers: site.workers ?? 1,
    queues: site.queues ?? [],
});

/** The settings whose values are not the saved ones. */
const changesIn = (data: Settings, saved: Settings) =>
    Object.fromEntries(
        Object.entries(data).filter(
            ([key, value]) => JSON.stringify(value) !== JSON.stringify(saved[key as keyof Settings]),
        ),
    ) as Partial<Settings>;

/** The name, port, workers and queues, saved with PUT /sites/{site}. */
function SiteSettingsCard({
    onDirty,
    site,
    workerUnit,
    canManage,
}: {
    site: SiteDetail;
    onDirty: (dirty: boolean) => void;
    workerUnit?: string;
    canManage: boolean;
}) {
    const { projects = [] } = usePage().props;
    const saved = settingsOf(site);
    const form = useForm<Settings>(saved);
    const changes = changesIn(form.data, saved);
    const changedCount = Object.keys(changes).length;
    const dirty = changedCount > 0;
    // Somebody else can save too: fields that nobody touched here follow the page.
    const [followed, setFollowed] = useState(saved);
    useLayoutEffect(() => {
        if (Object.keys(changesIn(saved, followed)).length === 0) return;
        setFollowed(saved);
        form.setData({ ...saved, ...changesIn(form.data, followed) });
    });
    useLayoutEffect(() => {
        onDirty(dirty || form.processing);
        return () => onDirty(false);
    }, [dirty, form.processing, onDirty]);
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const errors = form.errors as Record<string, string | undefined>;
    const rows = !useRoomy() && canManage;

    function change(next: WorkerSettingsValue) {
        // A field the user changes loses its old server errors, including `queues.3`.
        const changed = (Object.keys(next) as Array<keyof WorkerSettingsValue>).filter(
            (key) => JSON.stringify(next[key]) !== JSON.stringify(form.data[key]),
        );
        const stale = Object.keys(errors).filter((key) =>
            changed.some((field) => key === field || key.startsWith(`${field}.`)),
        );
        if (stale.length > 0) {
            form.clearErrors(...(stale as Array<keyof Settings>));
        }
        form.setData({ ...form.data, ...next });
    }

    /** What the row of a setting says on a phone. */
    const row = (key: keyof Settings) => ({
        done: true,
        bad: hasErrorFor(errors, key),
        note: hasErrorFor(errors, key) ? 'Needs a change' : key in changes ? 'Not saved yet' : undefined,
    });

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        form.transform(() => changes);
        form.put(`/sites/${site.id}`, {
            preserveScroll: true,
            // The server may write a value in another way, such as a name.
            onSuccess: ({ props }) => form.setData(settingsOf((props as unknown as SiteShowPageProps).site)),
            onError: focusError,
        });
    }

    const nameField = (
        <SiteNameField
            value={form.data.name}
            hint={
                <>
                    <span className="block font-mono text-fg-2 [overflow-wrap:anywhere]">
                        Folder {site.base_dir} · units {site.slug}-*
                    </span>
                    Renaming keeps this folder and these units. Use 2–40 lowercase letters, digits or single hyphens.
                    Start with a letter and end with a letter or digit.
                </>
            }
            error={form.errors.name}
            onChange={(value) => {
                form.clearErrors('name');
                form.setData('name', value);
            }}
        />
    );
    const projectField = (
        <Field label="Project" error={errors.project_id}>
            {({ id, describedBy, invalid }) => (
                <Picker
                    label="Project"
                    id={id}
                    describedBy={describedBy}
                    invalid={invalid}
                    value={form.data.project_id}
                    searchPlaceholder="Find a project"
                    options={named(projects)}
                    onChange={(project) => {
                        form.clearErrors('project_id');
                        form.setData('project_id', project);
                    }}
                />
            )}
        </Field>
    );
    const portField = (
        <Field label="Port" error={form.errors.port}>
            {({ id, describedBy, invalid }) => (
                <TextInput
                    id={id}
                    mono
                    type="number"
                    min={1024}
                    max={65535}
                    aria-describedby={describedBy}
                    aria-invalid={invalid}
                    value={form.data.port}
                    onChange={({ target }) => {
                        form.clearErrors('port');
                        form.setData('port', target.value === '' ? '' : Number(target.value));
                    }}
                />
            )}
        </Field>
    );
    const workerFields = (only?: keyof WorkerSettingsValue) => (
        <WorkerFields
            only={only}
            value={form.data}
            onChange={change}
            errors={errors}
            disabled={form.processing || !canManage}
            workerUnit={workerUnit}
        />
    );

    return (
        <Card as="section" aria-labelledby="site-settings-title">
            <CardHeader
                id="site-settings-title"
                title="Site settings"
                icon="settings"
                description={rows ? undefined : `Name, ${site.port ? 'port, ' : ''}queue workers and their queues.`}
            />
            <form ref={formRef} onSubmit={submit} noValidate className="flex flex-col">
                <fieldset
                    disabled={!canManage}
                    className={cn('flex min-w-0 flex-col', rows ? 'divide-y divide-line-muted' : 'gap-6 px-4 pb-4')}
                >
                    <legend className="sr-only">Site settings</legend>
                    {rows && (
                        <>
                            {Object.values(errors).some(Boolean) && (
                                <div className="p-4">
                                    <FormAlert messages={Object.values(errors)} />
                                </div>
                            )}
                            <SettingRow name="Name" title="Change the name" value={form.data.name} {...row('name')}>
                                {nameField}
                            </SettingRow>
                            {projects.length > 1 && (
                                <SettingRow
                                    name="Project"
                                    title="Change the project"
                                    value={projects.find((project) => project.id === form.data.project_id)?.name}
                                    {...row('project_id')}
                                >
                                    {projectField}
                                </SettingRow>
                            )}
                            {site.port !== undefined && (
                                <SettingRow
                                    name="Port"
                                    title="Change the port"
                                    about="A new port updates the server right away."
                                    value={form.data.port}
                                    {...row('port')}
                                >
                                    {portField}
                                </SettingRow>
                            )}
                            <SettingRow
                                name="Queue workers"
                                title="Change the workers"
                                about="A new number of workers updates the server right away."
                                value={form.data.workers}
                                {...row('workers')}
                            >
                                {workerFields('workers')}
                            </SettingRow>
                            <SettingRow
                                name="Queues"
                                title="Change the queues"
                                value={form.data.queues.join(', ') || 'default'}
                                {...row('queues')}
                            >
                                {workerFields('queues')}
                            </SettingRow>
                        </>
                    )}
                    {!rows && (
                        <>
                            {nameField}
                            {projects.length > 1 && projectField}
                            {site.port !== undefined && portField}
                            {workerFields()}
                            <FormAlert messages={[errors.domain]} />
                        </>
                    )}
                </fieldset>
                {canManage ? (
                    dirty || form.processing ? (
                        <ActionBar
                            sticky
                            cancel={() => {
                                form.setData(saved);
                                form.clearErrors();
                            }}
                            busy={form.processing}
                        >
                            <Button type="submit" loading={form.processing} loadingText="Saving">
                                Save {plural(changedCount, 'change')}
                            </Button>
                        </ActionBar>
                    ) : (
                        <p className="border-t border-line-muted px-4 py-3 text-meta text-fg-muted max-sm:hidden">
                            No unsaved changes.
                        </p>
                    )
                ) : (
                    <p className="border-t border-line-muted px-4 py-3 text-xs text-fg-muted">
                        Only owners and admins can change these settings.
                    </p>
                )}
            </form>
        </Card>
    );
}

type Page = Pick<
    SiteShowPageProps,
    | 'site'
    | 'daemons'
    | 'domains'
    | 'arrival'
    | 'ssh_access'
    | 'instead_sites'
    | 'database_choice'
    | 'database_host'
    | 'database_copy'
    | 'database_copies'
>;

export function SettingsPanel({
    page,
    state,
    canManage,
    onDirty,
}: {
    page: Page;
    state: Readiness;
    canManage: boolean;
    onDirty: (dirty: boolean) => void;
}) {
    const { site, daemons, domains, arrival, ssh_access } = page;
    const { deploying, environmentPending } = state;
    const roomy = useRoomy();
    return (
        <FormLayout
            // On a phone each of these stands in its own row.
            aside={
                roomy && (
                    <Context icon="settings" title="Current configuration">
                        <p>
                            {site.domain} · {site.server_name}
                        </p>
                        <p>
                            {site.repository} · {site.branch}
                        </p>
                        <p>
                            A new domain{site.port ? ', port' : ''} or number of workers updates the server right away.
                        </p>
                    </Context>
                )
            }
        >
            {site.setup_waiting && (
                <Banner
                    role="status"
                    title={
                        environmentPending
                            ? 'Waiting for the environment update to finish'
                            : deploying
                              ? 'Waiting for the deploy to finish'
                              : 'Your changes are on their way to the server'
                    }
                >
                    {environmentPending || deploying
                        ? 'The saved domains and settings reach the server right after it.'
                        : 'This takes a moment, or longer when other work on this site has to finish first.'}
                </Banner>
            )}
            <SiteDomainsCard site={site} domains={domains} arrival={arrival} canManage={canManage} />
            <SiteRunsCard site={site} canManage={canManage} />
            <SiteSettingsCard
                onDirty={onDirty}
                site={site}
                canManage={canManage}
                workerUnit={daemons.find((daemon) => daemon.kind === 'worker')?.unit_name}
            />
            {ssh_access && <SshAccessCard siteId={site.id} access={ssh_access} canManage={canManage} />}
            {!site.removal_error && canManage && canRemove(page) && (
                <Card as="section" className="p-4 text-ui">
                    <SiteRemoval {...page} />
                </Card>
            )}
        </FormLayout>
    );
}
