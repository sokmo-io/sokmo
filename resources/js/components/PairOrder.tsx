import { useForm, usePage } from '@inertiajs/react';
import { useRef, useState, type FormEvent, type ReactNode } from 'react';

import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { useQueryParam } from '@/hooks/useQueryParam';
import { useRoomy, useTwoColumns } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { memory, price, specs, sum } from '@/lib/droplets';
import { formatMonth } from '@/lib/format';
import { placeOf } from '@/lib/places';
import type { DatabaseKind, WebServer } from '@/types/models';
import type { CreateDropletPageProps, DropletSize } from '@/types/pages';

import { ActionBar } from './ActionBar';
import { Button } from './Button';
import { Card, CardHeader } from './Card';
import { ChoiceBadge } from './ChoiceBadge';
import { Dialog } from './Dialog';
import { DropletSizes } from './DropletSizes';
import { Field, TextInput, ValidationMessage } from './Field';
import { filterRow, InFilterSheet } from './FilterTiles';
import { FormAlert } from './FormAlert';
import { Icon } from './Icon';
import { ChevronRight } from './icons';
import { BrandMark, PartMark, partName } from './icons/Chips';
import { Flag } from './icons/Flag';
import { named, Picker, type PickOption } from './Picker';
import { Chain, PairCard, PairMap, PrivateNetwork } from './ServerPair';
import { Skeleton } from './Skeleton';

interface Half {
    name: string;
    size: string;
    price_monthly: string;
}

interface PairForm {
    attempt: string;
    project_id?: string;
    region: string;
    image: string;
    web_server: WebServer;
    database_kind: DatabaseKind;
    database_version: string;
    app: Half;
    database: Half;
}

type Role = 'app' | 'database';
type Errors = Partial<Record<string, string>>;

/** A name that a new server can have. */
export const NAME = /^[a-z0-9]([a-z0-9-]*[a-z0-9])?$/;
const roles = {
    app: { title: 'App server', text: 'Runs your sites', suggested: 2048 },
    database: { title: 'Database server', text: 'Keeps their data', suggested: 4096 },
};
/** The sizes that stand on the card itself. */
const USUAL = [2048, 4096, 8192];
/** The bar of a size with this much memory is full. */
const FULL = 16384;

const cheapest = (sizes: DropletSize[], memory_mb: number) =>
    sizes
        .filter((size) => size.memory_mb === memory_mb)
        .reduce<DropletSize | undefined>(
            (best, size) => (best && Number(best.price_monthly) <= Number(size.price_monthly) ? best : size),
            undefined,
        );

/** An app server and a database server, ordered in one step. */
export function PairOrder({
    attempt,
    offer,
    missing_address,
    pair_databases,
}: Pick<CreateDropletPageProps, 'attempt' | 'missing_address' | 'pair_databases'> & {
    /** The last one that came, also while a new one loads. */
    offer: CreateDropletPageProps['offer'];
}) {
    const { projects = [] } = usePage().props;
    const wanted = useQueryParam('project');
    const roomy = useRoomy();
    /** The card of a server has room for the version and its last day on one line. */
    const wide = useTwoColumns();
    const catalog = offer?.catalog;
    const form = useForm<PairForm>({
        // Stays the same however often the button is pressed, so one form makes two servers.
        attempt,
        project_id: projects.find((project) => project.id === wanted)?.id ?? projects[0]?.id,
        region: '',
        image: '',
        web_server: 'nginx',
        database_kind: pair_databases[0].kind,
        database_version: pair_databases[0].suggested,
        app: { name: 'app-1', size: '', price_monthly: '' },
        database: { name: 'db-1', size: '', price_monthly: '' },
    });
    const { data } = form;
    const errors: Errors = form.errors;
    const [confirming, setConfirming] = useState(false);
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, errors);

    const region = catalog?.regions.find((item) => item.slug === data.region);
    const image = catalog?.images.find((item) => item.slug === data.image) ?? catalog?.images[0];
    const program = pair_databases.find((item) => item.kind === data.database_kind) ?? pair_databases[0];
    const programName = partName(program.kind);
    const here = (catalog?.sizes ?? []).filter((size) => !region || size.regions.includes(region.slug));
    const sizes = {
        app: here,
        database: here.filter((size) => size.memory_mb >= program.least_memory_mb),
    };
    const chosen = (role: Role) =>
        data[role].size
            ? sizes[role].find((size) => size.slug === data[role].size)
            : cheapest(
                  sizes[role].filter((size) => size.family === sizes[role][0]?.family),
                  roles[role].suggested,
              );
    const size = { app: chosen('app'), database: chosen('database') };

    function set(values: Partial<PairForm>, ...cleared: string[]) {
        form.setData((current) => ({ ...current, ...values }));
        form.clearErrors(...([...Object.keys(values), ...cleared] as Array<keyof PairForm>));
    }
    const setHalf = (role: Role, half: Partial<Half>) =>
        set({ [role]: { ...data[role], ...half } }, ...Object.keys(half).map((field) => `${role}.${field}`));

    function review(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        const problems: Errors = {};
        if (!region) problems.region = 'Pick a region.';
        for (const role of ['app', 'database'] as const) {
            if (!NAME.test(data[role].name)) {
                problems[`${role}.name`] = 'Use lowercase letters, digits and dashes, like app-1.';
            }
            if (!size[role]) problems[`${role}.size`] = 'Pick a size.';
        }
        if (data.app.name === data.database.name) problems['database.name'] = 'Give the two servers different names.';
        form.clearErrors();
        if (Object.keys(problems).length > 0) {
            form.setError(problems as Record<keyof PairForm, string>);
            focusError();
            return;
        }
        setConfirming(true);
    }

    function create() {
        const { app, database } = size;
        if (!app || !database || !image) return;
        form.transform((current) => ({
            ...current,
            image: image.slug,
            app: { ...current.app, size: app.slug, price_monthly: app.price_monthly },
            database: { ...current.database, size: database.slug, price_monthly: database.price_monthly },
        }));
        form.post('/server-pairs', {
            preserveScroll: true,
            onError: () => {
                setConfirming(false);
                focusError();
            },
        });
    }

    const pick = { roomy, loading: !catalog };
    const cards = (['app', 'database'] as const).map((role) => {
        const { title, text, suggested } = roles[role];
        const half = data[role];
        const error = { name: errors[`${role}.name`], size: errors[`${role}.size`] };
        const usual = sizes[role].filter((item) => item.family === sizes[role][0]?.family);
        return (
            <PairCard key={role} role={role} title={title} text={text} label={title}>
                <div className="@container border-line max-sm:border-t sm:grid sm:gap-3.5 sm:px-4 sm:pt-0.5 sm:pb-4">
                    <Setting roomy={roomy} label="Name" of={title} value={half.name} error={error.name}>
                        <Field label="Name" error={error.name}>
                            {({ id, describedBy, invalid }) => (
                                <TextInput
                                    id={id}
                                    mono
                                    required
                                    maxLength={63}
                                    autoComplete="off"
                                    autoCapitalize="none"
                                    spellCheck={false}
                                    data-autofocus=""
                                    aria-describedby={describedBy}
                                    aria-invalid={invalid}
                                    value={half.name}
                                    onChange={(event) => setHalf(role, { name: event.target.value })}
                                />
                            )}
                        </Field>
                    </Setting>
                    <Setting
                        roomy={roomy}
                        label="Size"
                        of={title}
                        value={
                            size[role]
                                ? `${memory(size[role])} · ${size[role].vcpus} vCPU · ${size[role].disk_gb} GB`
                                : catalog
                                  ? 'Pick a size'
                                  : 'Loading…'
                        }
                        mark={size[role] && <MemoryBar size={size[role]} className="w-11 max-[359px]:hidden" on />}
                        error={error.size}
                    >
                        <SizeChoice
                            role={role}
                            server={title}
                            loading={!catalog}
                            all={sizes[role]}
                            usual={USUAL.flatMap((memory_mb) => cheapest(usual, memory_mb) ?? [])}
                            suggested={suggested}
                            value={size[role]}
                            onChange={(slug) => setHalf(role, { size: slug })}
                            error={error.size}
                        />
                    </Setting>
                    {role === 'app' ? (
                        <Setting
                            roomy={roomy}
                            label="Web server"
                            of={title}
                            value={partName(data.web_server)}
                            mark={
                                <span className="grid w-6 place-items-center">
                                    <BrandMark name={data.web_server} size={data.web_server === 'caddy' ? 22 : 18} />
                                </span>
                            }
                            error={errors.web_server}
                        >
                            <Tiles
                                legend="Web server"
                                name="web_server"
                                options={[
                                    { value: 'nginx', mark: <BrandMark name="nginx" size={22} />, suggested: true },
                                    { value: 'caddy', mark: <BrandMark name="caddy" size={28} /> },
                                ]}
                                value={data.web_server}
                                onChange={(web_server) => set({ web_server })}
                                error={errors.web_server}
                            >
                                <p className="text-[12px] leading-4 text-fg-muted">
                                    Both get HTTPS certificates by themselves. You can’t change this after setup starts.
                                </p>
                            </Tiles>
                        </Setting>
                    ) : (
                        <Setting
                            roomy={roomy}
                            label="Database"
                            of={title}
                            value={`${programName} ${data.database_version}`}
                            mark={
                                <span className="grid w-7 place-items-center">
                                    <PartMark part={program.kind} size={18} />
                                </span>
                            }
                            error={errors.database_kind ?? errors.database_version}
                        >
                            <Tiles
                                legend="Database"
                                name="database_kind"
                                options={pair_databases.map(({ kind }, index) => ({
                                    value: kind,
                                    mark: <PartMark part={kind} size={24} />,
                                    suggested: index === 0,
                                }))}
                                value={program.kind}
                                onChange={(kind) =>
                                    set({
                                        database_kind: kind,
                                        database_version: pair_databases.find((item) => item.kind === kind)?.suggested,
                                    })
                                }
                                error={errors.database_kind}
                            >
                                <Picker
                                    label={`${programName} version`}
                                    value={data.database_version}
                                    invalid={Boolean(errors.database_version)}
                                    options={program.versions.map(({ version, until }) => ({
                                        value: version,
                                        label: `Version ${version}`,
                                        [wide ? 'hint' : 'detail']: `Fixes until ${formatMonth(until)}`,
                                        badge: version === program.suggested ? 'suggested' : undefined,
                                    }))}
                                    onChange={(database_version) => set({ database_version })}
                                />
                                {errors.database_version && (
                                    <ValidationMessage>{errors.database_version}</ValidationMessage>
                                )}
                                {program.kind !== 'postgresql' && (
                                    <p className="text-[12px] leading-4 text-fg-muted">
                                        The setup of a database server installs PostgreSQL too.
                                    </p>
                                )}
                            </Tiles>
                        </Setting>
                    )}
                </div>
            </PairCard>
        );
    });

    const total = size.app && size.database && sum([size.app.price_monthly, size.database.price_monthly]);
    return (
        <form noValidate ref={formRef} className="grid min-w-0 gap-3.5" onSubmit={review}>
            {!catalog && (
                <p role="status" className="sr-only">
                    Loading regions and sizes from DigitalOcean…
                </p>
            )}
            <InFilterSheet value={!roomy}>
                <Card
                    className={cn(
                        'grid grid-cols-1 sm:gap-4 sm:px-4 sm:pt-3.5 sm:pb-4',
                        projects.length > 1 ? 'sm:grid-cols-3' : 'sm:grid-cols-2',
                    )}
                >
                    {projects.length > 1 && (
                        <Pick
                            {...pick}
                            loading={false}
                            label="Project"
                            value={data.project_id}
                            searchPlaceholder="Find a project"
                            options={named(projects)}
                            onChange={(project_id) => set({ project_id })}
                            error={errors.project_id}
                        />
                    )}
                    <Pick
                        {...pick}
                        label="Region"
                        aside="The same for both"
                        value={region?.slug}
                        placeholder="Pick a region"
                        searchPlaceholder="Find a region"
                        options={(catalog?.regions ?? []).map(({ slug, name }) => {
                            const country = placeOf('digitalocean', slug)?.country;
                            return { value: slug, label: name, icon: country && <Flag country={country} /> };
                        })}
                        onChange={(slug) => set({ region: slug })}
                        error={errors.region}
                    />
                    <Pick
                        {...pick}
                        label="System"
                        value={image?.slug}
                        options={(catalog?.images ?? []).map(({ slug, name }) => ({
                            value: slug,
                            label: name,
                            icon: <BrandMark name="ubuntu" />,
                        }))}
                        onChange={(slug) => set({ image: slug })}
                        error={errors.image}
                    />
                </Card>
            </InFilterSheet>
            <PairMap
                app={cards[0]}
                database={cards[1]}
                wire="connected"
                mark={<Icon name="link" size={12} />}
                label={<PrivateNetwork />}
            />
            <Card as="section" aria-labelledby="connects-title">
                <CardHeader id="connects-title" icon="agent" title="Sokmo connects them by itself" />
                <Chain
                    parts={[
                        { icon: 'network', title: 'Private network', text: 'Both servers join the same one' },
                        { icon: 'firewall', title: 'Firewall', text: `Only the app server reaches ${programName}` },
                        { icon: 'ssh-key', title: 'Login', text: 'Each site gets its own' },
                        { icon: 'env', title: '.env', text: 'Written for each site' },
                    ]}
                />
            </Card>
            <FormAlert
                messages={[errors.attempt, errors.panel, errors['app.price_monthly'], errors['database.price_monthly']]}
            />
            <div className="flex items-center justify-between gap-3.5 max-sm:flex-col max-sm:items-stretch">
                <p className="text-[12px] leading-4 text-fg-muted">
                    DigitalOcean bills you for both. You see the price before anything is made.
                </p>
                <ActionBar cancel="/servers" busy={form.processing} className="w-auto! shrink-0 max-sm:*:flex-auto!">
                    <Button type="submit" disabled={!catalog || missing_address !== null}>
                        Create both servers
                    </Button>
                </ActionBar>
            </div>
            {total && size.app && size.database && region && (
                <Dialog
                    open={confirming}
                    onClose={() => setConfirming(false)}
                    locked={form.processing}
                    title={`Create both servers for ${price(total)} a month?`}
                    description="DigitalOcean bills you, not Sokmo, until you delete the droplets there. Taxes and extra traffic can come on top."
                >
                    <ul className="divide-y divide-line rounded-lg border border-line bg-subtle text-ui">
                        {(['app', 'database'] as const).map((role) => (
                            <li key={role} className="flex items-start gap-3 px-3 py-2.5">
                                <span className="grid min-w-0 flex-1 gap-0.5">
                                    <span className="font-mono font-medium [overflow-wrap:anywhere]">
                                        {data[role].name}
                                    </span>
                                    <span className="text-[12px] leading-4 text-fg-muted">
                                        {size[role] && specs(size[role])}
                                    </span>
                                </span>
                                <span className="shrink-0 font-medium tabular-nums">
                                    {size[role] && price(size[role].price_monthly)}
                                </span>
                            </li>
                        ))}
                        <li className="flex justify-between gap-3 px-3 py-2.5 font-semibold">
                            <span>Both, a month</span>
                            <span className="tabular-nums">{price(total)}</span>
                        </li>
                    </ul>
                    <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1.5 text-ui">
                        <dt className="text-fg-muted">Region</dt>
                        <dd>{region.name}</dd>
                        <dt className="text-fg-muted">System</dt>
                        <dd>{image?.name}</dd>
                        <dt className="text-fg-muted">Software</dt>
                        <dd>
                            {partName(data.web_server)}, {programName} {data.database_version}
                        </dd>
                    </dl>
                    <ActionBar cancel={() => setConfirming(false)} busy={form.processing} focusCancel>
                        <Button loading={form.processing} loadingText="Creating" onClick={create}>
                            Create both for {price(total)} a month
                        </Button>
                    </ActionBar>
                </Dialog>
            )}
        </form>
    );
}

/** One of a list: a field with its label, or a row that opens a sheet on a phone. */
export function Pick({
    roomy,
    loading,
    label,
    aside,
    error,
    placeholder,
    ...picker
}: {
    roomy: boolean;
    loading: boolean;
    label: string;
    aside?: string;
    error?: string;
    value: string | undefined;
    placeholder?: string;
    searchPlaceholder?: string;
    options: PickOption[];
    onChange: (value: string) => void;
}) {
    const shared = { ...picker, label, disabled: loading, placeholder: loading ? 'Loading…' : placeholder };
    if (!roomy) {
        return (
            <div className="border-t border-line-muted first:border-t-0">
                <Picker {...shared} size="bar" invalid={Boolean(error)} />
                {error && <RowError>{error}</RowError>}
            </div>
        );
    }
    return (
        <Field
            label={
                <span className="flex items-baseline justify-between gap-2">
                    {label}
                    {aside && <span className="text-[12px] font-normal text-fg-muted">{aside}</span>}
                </span>
            }
            error={error}
        >
            {({ id, describedBy, invalid }) => (
                <Picker {...shared} id={id} describedBy={describedBy} invalid={invalid} />
            )}
        </Field>
    );
}

const RowError = ({ children }: { children: ReactNode }) => (
    <div className="px-4 pb-3">
        <ValidationMessage>{children}</ValidationMessage>
    </div>
);

/** A setting of one server. On a phone it is a row that says what is chosen, and a press opens the rest. */
export function Setting({
    roomy,
    label,
    of,
    value,
    mark,
    error,
    children,
}: {
    roomy: boolean;
    label: string;
    of: string;
    value: string;
    mark?: ReactNode;
    error?: string;
    children: ReactNode;
}) {
    const [open, setOpen] = useState(false);
    if (roomy) return children;
    return (
        <div className="border-t border-line-muted first:border-t-0">
            <button
                type="button"
                aria-haspopup="dialog"
                aria-label={`${label}: ${value}`}
                aria-invalid={error ? true : undefined}
                onClick={() => setOpen(true)}
                className={filterRow}
            >
                <span className="shrink-0 text-fg-muted">{label}</span>
                <span className="-my-1 min-w-0 flex-1 truncate py-1 text-right font-medium">{value}</span>
                {mark}
                <ChevronRight size={16} aria-hidden="true" className="-mr-1 shrink-0 text-fg-subtle" />
            </button>
            {error && <RowError>{error}</RowError>}
            <Dialog open={open} onClose={() => setOpen(false)} title={of}>
                <div
                    className="@container"
                    onKeyDown={(event) => {
                        // Enter would send the form behind the sheet.
                        if (event.key === 'Enter' && event.target instanceof HTMLInputElement) {
                            event.preventDefault();
                            setOpen(false);
                        }
                    }}
                >
                    {children}
                </div>
                <ActionBar>
                    <Button onClick={() => setOpen(false)}>Done</Button>
                </ActionBar>
            </Dialog>
        </div>
    );
}

function MemoryBar({ size, on = false, className }: { size: DropletSize; on?: boolean; className?: string }) {
    return (
        <span
            aria-hidden="true"
            className={cn('block h-2 shrink-0 overflow-hidden rounded-[5px] bg-line-muted', className)}
        >
            <span
                style={{ width: `${Math.min(100, (size.memory_mb / FULL) * 100)}%` }}
                className={cn('block h-full rounded-[5px]', on ? 'bg-accent-fg' : 'bg-fg-subtle')}
            />
        </span>
    );
}

const sizeRow =
    'grid grid-cols-[14px_minmax(0,1fr)_auto] items-center gap-x-2.5 px-[9px] @min-[24.5rem]:grid-cols-[14px_44px_minmax(0,1fr)_104px_70px]';

/** The usual sizes with their memory as a bar, and all others in a dialog. */
function SizeChoice({
    role,
    server,
    loading,
    all,
    usual,
    suggested,
    value,
    onChange,
    error,
}: {
    role: Role;
    server: string;
    loading: boolean;
    all: DropletSize[];
    usual: DropletSize[];
    suggested: number;
    value?: DropletSize;
    onChange: (slug: string) => void;
    error?: string;
}) {
    const [choosing, setChoosing] = useState(false);
    const shown = value && !usual.some((size) => size.slug === value.slug) ? [...usual, value] : usual;
    const errorId = `${role}-size-error`;
    return (
        <div className="grid gap-1.5">
            <div className="flex items-center justify-between text-[12.5px] leading-[18px] font-medium text-fg">
                Size
                {!loading && (
                    <button
                        type="button"
                        aria-haspopup="dialog"
                        onClick={() => setChoosing(true)}
                        className="tap-compact rounded-sm text-[12px] font-normal text-accent-fg hover:underline"
                    >
                        All sizes
                    </button>
                )}
            </div>
            <div
                role="radiogroup"
                aria-label={`Size of the ${server.toLowerCase()}`}
                aria-invalid={error ? true : undefined}
                aria-describedby={error ? errorId : undefined}
                className="rounded-[10px] border border-line p-1"
            >
                <div
                    aria-hidden="true"
                    className={cn(
                        sizeRow,
                        'h-[22px] text-[11px] whitespace-nowrap text-fg-muted @max-[24.49rem]:hidden',
                    )}
                >
                    <span className="col-start-2">Memory</span>
                    <span className="col-span-2 col-start-4">Processors and storage</span>
                </div>
                {loading &&
                    USUAL.map((memory_mb) => (
                        <div
                            key={memory_mb}
                            aria-hidden="true"
                            className="flex h-14 items-center gap-2.5 px-[9px] @min-[24.5rem]:h-[34px]"
                        >
                            <Skeleton className="size-3.5 rounded-full" />
                            <Skeleton className="w-40" />
                        </div>
                    ))}
                {shown.map((size) => (
                    <label
                        key={size.slug}
                        className={cn(
                            sizeRow,
                            'group/size h-14 cursor-pointer content-center gap-y-[5px] rounded-[7px] text-[12.5px] whitespace-nowrap transition-colors duration-[120ms] hover:bg-hover has-checked:bg-accent-muted has-focus-visible:outline-2 has-focus-visible:-outline-offset-2 has-focus-visible:outline-(--color-ring) @min-[24.5rem]:h-[34px] pointer-coarse:@min-[24.5rem]:h-11',
                        )}
                    >
                        <input
                            type="radio"
                            name={`${role}_size`}
                            value={size.slug}
                            checked={size.slug === value?.slug}
                            onChange={() => onChange(size.slug)}
                            className="size-3.5 accent-accent-fg focus-visible:outline-none"
                        />
                        <span className="font-medium text-fg tabular-nums">{memory(size)}</span>
                        <MemoryBar
                            size={size}
                            on={size.slug === value?.slug}
                            className="col-start-2 row-start-2 @min-[24.5rem]:col-start-3 @min-[24.5rem]:row-start-1"
                        />
                        <span className="col-start-3 row-start-2 text-[12px] text-fg-muted tabular-nums group-has-checked/size:text-fg @min-[24.5rem]:col-start-4 @min-[24.5rem]:row-start-1">
                            {size.vcpus} vCPU · {size.disk_gb} GB
                        </span>
                        {size.memory_mb === suggested && size === cheapest(usual, suggested) && (
                            <ChoiceBadge
                                mark="suggested"
                                className="col-start-3 row-start-1 justify-self-end @min-[24.5rem]:col-start-5"
                            />
                        )}
                    </label>
                ))}
                {!loading && shown.length === 0 && (
                    <p className="px-2.5 py-2 text-[12.5px] text-fg-muted">Open “All sizes” to pick one.</p>
                )}
            </div>
            {error && <ValidationMessage id={errorId}>{error}</ValidationMessage>}
            <Dialog
                open={choosing}
                onClose={() => setChoosing(false)}
                className="w-[min(560px,calc(100vw-2rem))]"
                title={`Size of the ${server.toLowerCase()}`}
            >
                <DropletSizes name={`${role}_all_sizes`} sizes={all} value={value?.slug} onChange={onChange} />
                <ActionBar>
                    <Button onClick={() => setChoosing(false)}>Done</Button>
                </ActionBar>
            </Dialog>
        </div>
    );
}

/** A few programs with their logos, next to each other where there is room. */
export function Tiles<T extends string>({
    legend,
    name,
    options,
    value,
    onChange,
    error,
    children,
}: {
    legend: string;
    name: string;
    /** `refusal` is why it cannot be chosen. */
    options: { value: T; mark: ReactNode; suggested?: boolean; refusal?: string | null }[];
    value: T;
    onChange: (value: T) => void;
    error?: string;
    children?: ReactNode;
}) {
    return (
        <fieldset className="grid gap-2">
            <legend className="mb-1.5 text-[12.5px] leading-[18px] font-medium text-fg">{legend}</legend>
            <div
                className={cn(
                    'grid grid-cols-1 gap-2',
                    // Three stand beside each other or under each other, never two and one.
                    options.length === 3 ? '@min-[38rem]:grid-cols-3' : '@min-[27rem]:grid-cols-2',
                )}
            >
                {options.map((option) => (
                    <label
                        key={option.value}
                        className={cn(
                            'flex min-h-[52px] items-center gap-[7px] rounded-lg border border-line bg-subtle px-2.5 text-[13px] text-fg-2 has-checked:border-accent-line has-checked:bg-accent-muted has-checked:text-fg has-focus-visible:outline-2 has-focus-visible:outline-accent-fg @min-[27rem]:min-h-12 @min-[29rem]:gap-2.5 @min-[29rem]:px-3',
                            option.refusal
                                ? 'cursor-not-allowed py-2'
                                : 'ui-lift cursor-pointer hover:border-line-strong',
                        )}
                    >
                        <span
                            aria-hidden="true"
                            className={cn('grid w-9 shrink-0 place-items-center', option.refusal && 'opacity-50')}
                        >
                            {option.mark}
                        </span>
                        <span className="min-w-0 flex-1">
                            <span className={cn('font-medium', option.refusal ? 'text-fg-2' : 'text-fg')}>
                                {partName(option.value)}
                            </span>
                            {option.refusal && (
                                <span className="block text-[12px] leading-4 text-pretty [overflow-wrap:anywhere] text-fg-muted">
                                    {option.refusal}
                                </span>
                            )}
                        </span>
                        {option.suggested && <ChoiceBadge mark="suggested" />}
                        <input
                            type="radio"
                            name={name}
                            value={option.value}
                            checked={option.value === value}
                            disabled={Boolean(option.refusal)}
                            onChange={() => onChange(option.value)}
                            className="size-3.5 shrink-0 accent-accent-fg focus-visible:outline-none"
                        />
                    </label>
                ))}
            </div>
            {error && <ValidationMessage>{error}</ValidationMessage>}
            {children}
        </fieldset>
    );
}
