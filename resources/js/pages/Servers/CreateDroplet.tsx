import { Link, router, useForm, usePage } from '@inertiajs/react';
import { useRef, useState, type FormEvent } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { ConfirmButton } from '@/components/Actions';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { DigitalOceanToken } from '@/components/DigitalOceanToken';
import { DropletSizes } from '@/components/DropletSizes';
import { Field, TextInput } from '@/components/Field';
import { Banner, FormAlert } from '@/components/FormAlert';
import { MissingAddress } from '@/components/MissingAddress';
import { PairOrder } from '@/components/PairOrder';
import { PageHeader } from '@/components/PageHeader';
import { PostgresVersion } from '@/components/PostgresVersion';
import { RoleChoices } from '@/components/ServerRole';
import { planOf, ServerPlan, type Plan } from '@/components/ServerPlan';
import { ServerSource } from '@/components/ServerSource';
import { Time } from '@/components/Time';
import { WebServerChoices } from '@/components/WebServer';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { useQueryParam } from '@/hooks/useQueryParam';
import { Context, FormLayout } from '@/layouts/FormLayout';
import { price, specs } from '@/lib/droplets';
import type { ServerRole, WebServer } from '@/types/models';
import type { CreateDropletPageProps } from '@/types/pages';
import { named, Picker } from '@/components/Picker';

interface DropletForm {
    attempt: string;
    replaces?: string;
    project_id?: string;
    name: string;
    region: string;
    size: string;
    image: string;
    price_monthly: string;
    role: ServerRole;
    web_server: WebServer;
    postgres_version: number;
}

const NAME = /^[a-z0-9]([a-z0-9-]*[a-z0-9])?$/;

/** A new server as a droplet in the team's own DigitalOcean account. */
export default function ServersCreateDroplet(props: CreateDropletPageProps) {
    const { account, again, offer, scopes } = props;
    const asked = useQueryParam('servers');
    const [plan, setPlan] = useState<Plan>(again ? 'one' : planOf(asked));
    const [replacing, setReplacing] = useState(false);
    const [busy, setBusy] = useState(false);
    // A refused order loads the offer again. The form keeps showing the last one meanwhile.
    const [shown, setShown] = useState(offer);
    if (offer && offer !== shown) {
        setShown(offer);
    }
    const onReplaceToken = () => setReplacing(true);

    return (
        <>
            <PageHeader
                icon="server"
                crumbs={[{ label: 'Servers', href: '/servers' }, { label: 'New' }]}
                title="Add a server"
            />
            <div className="grid min-w-0 grid-cols-1 gap-3.5">
                {props.missing_address && <MissingAddress address={props.missing_address} />}
                <ServerSource current="droplet" plan={plan} />
                {account && !again && <ServerPlan value={plan} onChange={setPlan} />}
                {account && plan === 'two' ? (
                    shown?.error ? (
                        <NoOffer offer={shown} onReplaceToken={onReplaceToken} />
                    ) : (
                        <PairOrder {...props} offer={shown} />
                    )
                ) : (
                    <FormLayout
                        aside={
                            <>
                                {account && <Account account={account} onReplace={onReplaceToken} />}
                                <Context icon="help" title="Good to know">
                                    <p>
                                        The droplet is yours. DigitalOcean bills you for it every month until you delete
                                        it there.
                                    </p>
                                    <p>Removing a server or the token from Sokmo never deletes a droplet.</p>
                                    <p>
                                        Sokmo connects it by itself. If you own this team and saved{' '}
                                        <Link href="/settings/ssh-keys" className="text-fg underline">
                                            your SSH key
                                        </Link>
                                        , setup starts right away. Otherwise Sokmo first asks how you can get back in.
                                    </p>
                                </Context>
                            </>
                        }
                    >
                        {account ? (
                            <Order key={plan} {...props} offer={shown} plan={plan} onReplaceToken={onReplaceToken} />
                        ) : (
                            <Card>
                                <CardHeader
                                    title="Connect DigitalOcean"
                                    icon="ssh-key"
                                    description="Once for the whole team"
                                />
                                <div className="p-5 pt-2">
                                    <DigitalOceanToken scopes={scopes} label="Connect account" cancel="/servers" />
                                </div>
                            </Card>
                        )}
                    </FormLayout>
                )}
            </div>
            <Dialog
                open={replacing}
                onClose={() => setReplacing(false)}
                locked={busy}
                className="w-[min(600px,calc(100vw-2rem))]"
                title="Replace the DigitalOcean token"
                description="Use a token of the same DigitalOcean account. Delete the old one there afterwards."
            >
                <DigitalOceanToken
                    scopes={scopes}
                    label="Replace token"
                    cancel={() => setReplacing(false)}
                    onDone={() => setReplacing(false)}
                    onBusy={setBusy}
                />
            </Dialog>
        </>
    );
}

function Account({
    account,
    onReplace,
}: {
    account: NonNullable<CreateDropletPageProps['account']>;
    onReplace: () => void;
}) {
    const [busy, setBusy] = useState(false);
    return (
        <Context icon="ssh-key" title="DigitalOcean account">
            <p>
                Token <span className="font-mono text-fg-2">{account.token_hint}</span>
                {' · '}
                <Time at={account.token_changed_at} mode="date" prefix="saved " />
            </p>
            <div className="flex flex-wrap gap-2">
                <Button variant="default" onClick={onReplace}>
                    Replace token
                </Button>
                <ConfirmButton
                    variant="danger"
                    question="Remove the DigitalOcean token?"
                    description="Sokmo can’t create droplets until you connect an account again. Your droplets and servers stay as they are. Delete the token at DigitalOcean too."
                    confirmLabel="Remove token"
                    busyLabel="Removing"
                    busy={busy}
                    onConfirm={() =>
                        router.delete('/digitalocean', {
                            preserveScroll: true,
                            onStart: () => setBusy(true),
                            onFinish: () => setBusy(false),
                        })
                    }
                >
                    Remove
                </ConfirmButton>
            </div>
        </Context>
    );
}

/** DigitalOcean did not say what there is to order. */
function NoOffer({
    offer,
    onReplaceToken,
}: {
    offer: NonNullable<CreateDropletPageProps['offer']>;
    onReplaceToken: () => void;
}) {
    return (
        <Card>
            <CardHeader title="Droplet details" icon="server" />
            <div className="grid gap-4 p-5 pt-2">
                <FormAlert title="Couldn’t load regions and sizes" messages={[offer.error]} />
                <ActionBar cancel="/servers">
                    {offer.token_problem ? (
                        <Button onClick={onReplaceToken}>Replace token</Button>
                    ) : (
                        <Button onClick={() => router.reload({ only: ['offer'] })}>Load again</Button>
                    )}
                </ActionBar>
            </div>
        </Card>
    );
}

function Order({
    attempt,
    again,
    offer,
    plan,
    missing_address,
    postgres_versions,
    postgres_default,
    onReplaceToken,
}: CreateDropletPageProps & { plan: Plan; onReplaceToken: () => void }) {
    const { projects = [] } = usePage().props;
    const wanted = useQueryParam('project');
    const catalog = offer?.catalog;
    const form = useForm<DropletForm>({
        // Stays the same however often the button is pressed, so one form makes one droplet.
        attempt,
        replaces: again?.server_id,
        project_id: projects.find((project) => project.id === wanted)?.id ?? projects[0]?.id,
        name: again?.name ?? '',
        region: again?.region ?? '',
        size: '',
        image: again?.image ?? '',
        price_monthly: '',
        role: again?.role ?? (plan === 'part' ? 'app' : 'app_database'),
        // A database server was never asked for one.
        web_server: again && again.role !== 'database' ? again.web_server : 'nginx',
        postgres_version: again?.postgres_version ?? postgres_default,
    });
    const { data, errors } = form;
    const [confirming, setConfirming] = useState(false);
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, errors);

    const region = catalog?.regions.find((item) => item.slug === data.region);
    const sizes = (catalog?.sizes ?? []).filter((size) => !region || size.regions.includes(region.slug));
    const size = sizes.find((item) => item.slug === data.size);
    const image = catalog?.images.find((item) => item.slug === data.image) ?? catalog?.images[0];

    function set<K extends keyof DropletForm>(field: K, value: DropletForm[K]) {
        form.setData((current) => ({ ...current, [field]: value }));
        if (errors[field]) form.clearErrors(field);
    }

    function review(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        const problems: Partial<Record<keyof DropletForm, string>> = {};
        if (!NAME.test(data.name)) problems.name = 'Use lowercase letters, digits and dashes, like sg-prod-1.';
        if (!region) problems.region = 'Pick a region.';
        if (!size) problems.size = 'Pick a size.';
        form.clearErrors();
        if (Object.keys(problems).length > 0) {
            form.setError(problems as Record<keyof DropletForm, string>);
            focusError();
            return;
        }
        setConfirming(true);
    }

    function create() {
        if (!size || !image) return;
        form.transform((current) => ({ ...current, image: image.slug, price_monthly: size.price_monthly }));
        form.post('/servers/droplets', {
            preserveScroll: true,
            onError: () => {
                setConfirming(false);
                focusError();
            },
        });
    }

    if (offer?.error) return <NoOffer offer={offer} onReplaceToken={onReplaceToken} />;

    return (
        <Card>
            <CardHeader title="Droplet details" icon="server" description="In your DigitalOcean account" />
            <form noValidate ref={formRef} className="@container grid gap-5 p-5" onSubmit={review}>
                {again && (
                    <Banner title={`This takes the place of ${again.name}`}>
                        Sokmo removes the failed entry when it creates this droplet. Pick a size again.
                        {again.paired && ' The other server stays, and Sokmo connects the two.'}
                    </Banner>
                )}
                {projects.length > 1 && (
                    <Field label="Project" error={errors.project_id}>
                        {({ id, describedBy, invalid }) => (
                            <Picker
                                label="Project"
                                id={id}
                                describedBy={describedBy}
                                invalid={invalid}
                                value={data.project_id}
                                searchPlaceholder="Find a project"
                                options={named(projects)}
                                onChange={(project) => set('project_id', project)}
                            />
                        )}
                    </Field>
                )}
                <Field
                    label="Name"
                    hint="The droplet’s hostname. Lowercase letters, digits and dashes."
                    error={errors.name}
                >
                    {({ id, describedBy, invalid }) => (
                        <TextInput
                            id={id}
                            name="name"
                            mono
                            required
                            maxLength={63}
                            autoComplete="off"
                            autoCapitalize="none"
                            spellCheck={false}
                            placeholder="sg-prod-1"
                            aria-describedby={describedBy}
                            aria-invalid={invalid}
                            value={data.name}
                            onChange={(event) => set('name', event.target.value)}
                        />
                    )}
                </Field>
                {(plan === 'part' || (again && !again.paired)) && (
                    <RoleChoices
                        only={again ? undefined : ['app', 'database']}
                        value={data.role}
                        onChange={(role) => set('role', role)}
                        error={errors.role}
                    />
                )}
                {data.role !== 'database' && (
                    <WebServerChoices
                        value={data.web_server}
                        onChange={(webServer) => set('web_server', webServer)}
                        error={errors.web_server}
                    />
                )}
                {!catalog && (
                    <p role="status" className="sr-only">
                        Loading regions and sizes from DigitalOcean…
                    </p>
                )}
                <div className="grid grid-cols-1 gap-5 @lg:grid-cols-2">
                    <Field label="Region" error={errors.region}>
                        {({ id, describedBy, invalid }) => (
                            <Picker
                                label="Region"
                                id={id}
                                describedBy={describedBy}
                                invalid={invalid}
                                disabled={!catalog || again?.paired}
                                value={region?.slug ?? ''}
                                placeholder={catalog ? 'Pick a region' : 'Loading…'}
                                searchPlaceholder="Find a region"
                                options={(catalog?.regions ?? []).map(({ slug, name }) => ({
                                    value: slug,
                                    label: name,
                                }))}
                                onChange={(slug) => set('region', slug)}
                            />
                        )}
                    </Field>
                    <Field label="Ubuntu version" error={errors.image}>
                        {({ id, describedBy, invalid }) => (
                            <Picker
                                label="Ubuntu version"
                                id={id}
                                describedBy={describedBy}
                                invalid={invalid}
                                disabled={!catalog}
                                value={image?.slug ?? ''}
                                placeholder="Loading…"
                                options={(catalog?.images ?? []).map(({ slug, name }) => ({
                                    value: slug,
                                    label: name,
                                }))}
                                onChange={(slug) => set('image', slug)}
                            />
                        )}
                    </Field>
                </div>
                <DropletSizes
                    loading={!catalog}
                    sizes={sizes}
                    value={size?.slug}
                    onChange={(slug) => set('size', slug)}
                    error={errors.size}
                />
                {data.role !== 'app' && (
                    <PostgresVersion
                        versions={postgres_versions}
                        suggested={postgres_default}
                        value={data.postgres_version}
                        onChange={(version) => set('postgres_version', version)}
                        error={errors.postgres_version}
                    />
                )}
                <FormAlert messages={[errors.attempt, errors.replaces, errors.price_monthly]} />
                <ActionBar cancel="/servers" busy={form.processing}>
                    <Button type="submit" disabled={!catalog || missing_address !== null}>
                        Create droplet
                    </Button>
                </ActionBar>
            </form>
            {size && region && (
                <Dialog
                    open={confirming}
                    onClose={() => setConfirming(false)}
                    locked={form.processing}
                    title={`Create ${data.name} for ${price(size.price_monthly)} a month?`}
                    description="DigitalOcean bills you, not Sokmo, until you delete the droplet there. Taxes and extra traffic can come on top."
                >
                    <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1.5 text-ui">
                        <dt className="text-fg-muted">Region</dt>
                        <dd>{region.name}</dd>
                        <dt className="text-fg-muted">Size</dt>
                        <dd>{specs(size)}</dd>
                        <dt className="text-fg-muted">System</dt>
                        <dd>{image?.name}</dd>
                    </dl>
                    <ActionBar cancel={() => setConfirming(false)} busy={form.processing} focusCancel>
                        <Button loading={form.processing} loadingText="Creating" onClick={create}>
                            Create for {price(size.price_monthly)} a month
                        </Button>
                    </ActionBar>
                </Dialog>
            )}
        </Card>
    );
}
