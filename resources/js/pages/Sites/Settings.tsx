import { useForm, usePage } from '@inertiajs/react';
import { useLayoutEffect, useRef, useState, type FormEvent } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Field, TextInput } from '@/components/Field';
import { Banner, FormAlert } from '@/components/FormAlert';
import { SettingRow } from '@/components/PhoneRows';
import { HorizonChoice as WhoWorks } from '@/components/horizon/HorizonChoice';
import { named, Picker } from '@/components/Picker';
import { canRemove, SiteRemoval } from '@/components/site/SiteRemoval';
import { SiteDomainsCard } from '@/components/SiteDomains';
import { SiteRunsCard } from '@/components/SiteRuns';
import { SiteNameField, WorkerFields, type WorkerSettingsValue } from '@/components/SiteSettingsFields';
import { SshAccessCard } from '@/components/SshAccessCard';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { useRoomy } from '@/hooks/useWide';
import { FormLayout } from '@/layouts/FormLayout';
import { cn } from '@/lib/cn';
import { plural } from '@/lib/format';
import type { Readiness } from '@/lib/siteReadiness';
import type { HorizonChoice } from '@/types/horizon';
import type { PublicId, SiteDetail } from '@/types/models';
import type { SiteShowPageProps } from '@/types/pages';

/** Whether a field, or one item of its list (`queues.3`), came back with an error. */
const hasErrorFor = (errors: Record<string, string | undefined>, field: string) =>
    Object.keys(errors).some((key) => errors[key] && (key === field || key.startsWith(`${field}.`)));

type Settings = WorkerSettingsValue & { name: string; project_id?: PublicId; port: number | ''; horizon: boolean };

const settingsOf = (site: SiteDetail): Settings => ({
    name: site.name,
    project_id: site.project_id,
    port: site.port ?? '',
    workers: site.workers ?? 1,
    queues: site.queues ?? [],
    horizon: site.horizon ?? false,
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
    horizon,
    canManage,
}: {
    site: SiteDetail;
    /** Only for an app that has Laravel Horizon. */
    horizon?: HorizonChoice | null;
    onDirty: (dirty: boolean) => void;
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
    const row = (...keys: Array<keyof Settings>) => {
        const bad = keys.some((key) => hasErrorFor(errors, key));
        const changed = keys.some((key) => key in changes);
        return { done: true, bad, note: bad ? 'Needs a change' : changed ? 'Not saved yet' : undefined };
    };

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
                    A new name keeps the folder{' '}
                    <span className="font-mono text-fg-2 [overflow-wrap:anywhere]">{site.base_dir}</span>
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
    const works = form.data.horizon;
    // Horizon has both in a file of the app.
    const workerFields = (only: keyof WorkerSettingsValue) =>
        !works && (
            <WorkerFields
                only={only}
                value={form.data}
                onChange={change}
                errors={errors}
                disabled={form.processing || !canManage}
            />
        );

    const whoWorks = (
        <WhoWorks
            site={site}
            choice={horizon}
            on={form.data.horizon}
            disabled={form.processing || !canManage}
            error={errors.horizon}
            onChange={(on) => {
                form.clearErrors('horizon');
                form.setData('horizon', on);
            }}
        />
    );

    return (
        <Card as="section" aria-labelledby="site-settings-title">
            <CardHeader
                id="site-settings-title"
                title="Site settings"
                icon="settings"
                description={
                    rows
                        ? undefined
                        : `A new ${site.port ? 'port or ' : ''}number of workers updates the server right away.`
                }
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
                                value={works ? 'Horizon' : form.data.workers}
                                {...row('horizon', 'workers')}
                            >
                                <div className="flex flex-col gap-5">
                                    {whoWorks}
                                    {workerFields('workers')}
                                </div>
                            </SettingRow>
                            {!works && (
                                <SettingRow
                                    name="Queues"
                                    title="Change the queues"
                                    value={form.data.queues.join(', ') || 'default'}
                                    {...row('queues')}
                                >
                                    {workerFields('queues')}
                                </SettingRow>
                            )}
                        </>
                    )}
                    {!rows && (
                        <>
                            <div className="grid min-w-0 gap-6 xl:grid-cols-2">
                                {nameField}
                                {projects.length > 1 && projectField}
                                {site.port !== undefined && portField}
                            </div>
                            {whoWorks}
                            {!works && (
                                <div className="grid min-w-0 gap-6 xl:grid-cols-2">
                                    {workerFields('workers')}
                                    {workerFields('queues')}
                                </div>
                            )}
                            <FormAlert messages={[errors.domain]} />
                        </>
                    )}
                </fieldset>
                <SaveBar
                    canManage={canManage}
                    changed={changedCount}
                    busy={form.processing}
                    cancel={() => {
                        form.setData(saved);
                        form.clearErrors();
                    }}
                />
            </form>
        </Card>
    );
}

function SaveBar({
    canManage,
    changed,
    busy,
    cancel,
}: {
    canManage: boolean;
    changed: number;
    busy: boolean;
    cancel: () => void;
}) {
    if (!canManage) {
        return (
            <p className="border-t border-line-muted px-4 py-3 text-xs text-fg-muted">
                Only owners and admins can change these settings.
            </p>
        );
    }
    if (changed === 0 && !busy) {
        return null;
    }
    return (
        <ActionBar sticky cancel={cancel} busy={busy}>
            <Button type="submit" loading={busy} loadingText="Saving">
                Save {plural(changed, 'change')}
            </Button>
        </ActionBar>
    );
}

type Page = Pick<
    SiteShowPageProps,
    | 'site'
    | 'domains'
    | 'arrival'
    | 'ssh_access'
    | 'instead_sites'
    | 'horizon'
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
    const { site, domains, arrival, ssh_access } = page;
    const { deploying, environmentPending } = state;
    return (
        <FormLayout aside={null}>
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
            <SiteSettingsCard onDirty={onDirty} site={site} canManage={canManage} horizon={page.horizon} />
            {ssh_access && <SshAccessCard siteId={site.id} access={ssh_access} canManage={canManage} />}
            {!site.removal_error && canManage && canRemove(page) && (
                <Card as="section" className="p-4 text-ui">
                    <SiteRemoval {...page} />
                </Card>
            )}
        </FormLayout>
    );
}
