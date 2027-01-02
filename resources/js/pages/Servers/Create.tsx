import { useQueryParam } from '@/hooks/useQueryParam';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { BeforeYouStart } from '@/components/BeforeYouStart';
import { ProviderChoice } from '@/components/ProviderChoice';
import { RoleChoices } from '@/components/ServerRole';
import { WebServerChoices } from '@/components/WebServer';
import { OwnPairOrder, type OwnPairProps } from '@/components/OwnPairOrder';
import { planOf, ServerPlan, type Plan } from '@/components/ServerPlan';
import { ServerSource } from '@/components/ServerSource';
import type { ServerRole, WebServer } from '@/types/models';
import { FormLayout } from '@/layouts/FormLayout';
import { ActionBar } from '@/components/ActionBar';
import { router, useHttp, usePage } from '@inertiajs/react';
import { useRef, useState } from 'react';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Field, TextInput } from '@/components/Field';
import { PageHeader } from '@/components/PageHeader';
import { FormAlert } from '@/components/FormAlert';
import { useRoomy } from '@/hooks/useWide';
import { MissingAddress } from '@/components/MissingAddress';
import { PostgresVersion, type PostgresChoice } from '@/components/PostgresVersion';
import { FirstSiteWay, OnThisServer, WhereSitesRun } from '@/components/LocalServer';
import type { LocalServerChoice, PanelAddress } from '@/types/pages';
import { handoff, type InstallCommand } from '@/lib/installCommand';
import { named, Picker } from '@/components/Picker';

interface ServersCreateProps extends Pick<OwnPairProps, 'attempt' | 'pair_databases' | 'pair_servers'> {
    local_server?: LocalServerChoice;
    /** Nothing was added yet. */
    first_server?: boolean;
    missing_address: PanelAddress | null;
    postgres_versions: PostgresChoice[];
    postgres_default: number;
}

function AddServer({
    postgres_versions,
    postgres_default,
    missing_address,
    local_server,
    ...pair
}: ServersCreateProps) {
    const { projects = [] } = usePage().props;
    const wanted = useQueryParam('project');
    const asked = planOf(useQueryParam('servers'));
    const [plan, setPlan] = useState<Plan>(asked);
    const form = useHttp<
        {
            project_id?: string;
            role: ServerRole;
            web_server: WebServer;
            name: string;
            provider?: string;
            postgres_version: number;
        },
        InstallCommand
    >({
        project_id: projects.find((p) => p.id === wanted)?.id ?? projects[0]?.id,
        role: plan === 'part' ? 'app' : 'app_database',
        web_server: 'nginx',
        name: '',
        // Left out until one is picked: the install command then reads it from the machine.
        provider: undefined,
        postgres_version: postgres_default,
    });
    const [error, setError] = useState('');
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    async function submit() {
        setError('');
        try {
            const command = await form.post('/servers/connect');
            if (!command) return;
            handoff(command);
            router.visit('/servers/' + command.id);
        } catch {
            focusError();
            setError('Couldn’t get a command. Reload the page and try again.');
        }
    }
    const roomy = useRoomy();
    const before = (
        <BeforeYouStart
            role={form.data.role}
            webServer={form.data.web_server}
            postgresVersion={form.data.postgres_version}
        />
    );
    return (
        <>
            <PageHeader
                icon="server"
                crumbs={[{ label: 'Servers', href: '/servers' }, { label: 'New' }]}
                title="Add a server"
            />
            <div className="grid min-w-0 grid-cols-1 gap-3.5">
                {local_server && <OnThisServer server={local_server} />}
                {missing_address && <MissingAddress address={missing_address} />}
                <ServerSource current="existing" plan={plan} />
                <ServerPlan
                    value={plan}
                    onChange={(next) => {
                        setPlan(next);
                        form.setData('role', next === 'part' ? 'app' : 'app_database');
                    }}
                />
                {plan === 'two' && <OwnPairOrder {...pair} blocked={missing_address !== null} />}
            </div>
            {plan !== 'two' && (
                <FormLayout aside={roomy && before}>
                    {!roomy && before}
                    <Card>
                        <CardHeader title="Server details" icon="server" description="Connect an existing machine" />
                        <form
                            noValidate
                            ref={formRef}
                            className="grid gap-5 px-4 pb-4"
                            onSubmit={(event) => {
                                event.preventDefault();
                                void submit();
                            }}
                        >
                            {projects.length > 1 && (
                                <Field label="Project" error={form.errors.project_id}>
                                    {({ id, describedBy, invalid }) => (
                                        <Picker
                                            label="Project"
                                            id={id}
                                            describedBy={describedBy}
                                            invalid={invalid}
                                            name="project_id"
                                            value={form.data.project_id}
                                            searchPlaceholder="Find a project"
                                            options={named(projects)}
                                            onChange={(project) => form.setData('project_id', project)}
                                        />
                                    )}
                                </Field>
                            )}
                            {plan === 'part' && (
                                <RoleChoices
                                    only={['app', 'database']}
                                    value={form.data.role}
                                    onChange={(role) => form.setData('role', role)}
                                    error={form.errors.role}
                                />
                            )}
                            {form.data.role !== 'database' && (
                                <WebServerChoices
                                    value={form.data.web_server}
                                    onChange={(webServer) => form.setData('web_server', webServer)}
                                    error={form.errors.web_server}
                                />
                            )}
                            <ProviderChoice
                                value={form.data.provider}
                                onChange={(provider) => form.setData('provider', provider)}
                                error={form.errors.provider}
                            />
                            <Field label="Name (optional)" error={form.errors.name}>
                                {({ id, describedBy, invalid }) => (
                                    <TextInput
                                        id={id}
                                        aria-describedby={describedBy}
                                        aria-invalid={invalid}
                                        maxLength={64}
                                        placeholder="Taken from the server's hostname"
                                        value={form.data.name}
                                        onChange={(e) => form.setData('name', e.target.value)}
                                    />
                                )}
                            </Field>
                            {form.data.role !== 'app' && (
                                <PostgresVersion
                                    versions={postgres_versions}
                                    suggested={postgres_default}
                                    value={form.data.postgres_version}
                                    onChange={(version) => form.setData('postgres_version', version)}
                                    error={form.errors.postgres_version}
                                />
                            )}
                            <FormAlert messages={[(form.errors as Record<string, string | undefined>).panel]} />
                            {error && !form.hasErrors && (
                                <p role="alert" className="text-ui text-danger-fg">
                                    {error}
                                </p>
                            )}
                            <ActionBar cancel="/servers" busy={form.processing}>
                                <Button type="submit" loading={form.processing} disabled={missing_address !== null}>
                                    Get the install command
                                </Button>
                            </ActionBar>
                        </form>
                    </Card>
                </FormLayout>
            )}
        </>
    );
}

/** The first time it asks one thing only. A link that knows the answer already goes on to the form. */
export default function ServersCreate({ first_server, ...page }: ServersCreateProps) {
    const different = useQueryParam('different') !== null;
    const planned = useQueryParam('servers') !== null;
    if (!first_server || !page.local_server || page.local_server.refusal || different || planned) {
        return <AddServer {...page} local_server={different ? undefined : page.local_server} />;
    }
    return (
        <>
            <PageHeader
                icon="server"
                crumbs={[{ label: 'Servers', href: '/servers' }, { label: 'New' }]}
                title="Add a server"
            />
            <FirstSiteWay at={0} />
            <WhereSitesRun server={page.local_server} next="site" />
        </>
    );
}
