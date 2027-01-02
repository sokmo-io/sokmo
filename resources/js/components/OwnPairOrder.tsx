import { router, useHttp, usePage } from '@inertiajs/react';
import { useRef, useState, type FormEvent, type ReactNode } from 'react';

import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { useQueryParam } from '@/hooks/useQueryParam';
import { useRoomy, useTwoColumns } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { formatGigabytes, formatMonth, plural } from '@/lib/format';
import { handoff, type InstallCommand } from '@/lib/installCommand';
import { placeOf } from '@/lib/places';
import type { PairDatabase, PairServer } from '@/types/making';
import type { DatabaseKind, PublicId, WebServer } from '@/types/models';

import { ActionBar } from './ActionBar';
import { Button } from './Button';
import { Card, CardHeader } from './Card';
import { Field, TextInput, ValidationMessage } from './Field';
import { InFilterSheet } from './FilterTiles';
import { FormAlert } from './FormAlert';
import { Icon } from './Icon';
import { BrandMark, PartMark, partName, ProviderMark } from './icons/Chips';
import { NAME, Pick, Setting, Tiles } from './PairOrder';
import { named, Picker } from './Picker';
import { Level } from './project/ServerParts';
import { Chain, PairCard, PairMap } from './ServerPair';

export interface OwnPairProps {
    /** Names this one form, so it can't make the two servers twice. */
    attempt: string;
    pair_databases: PairDatabase[];
    /** Servers in Sokmo that have no partner yet. */
    pair_servers: PairServer[];
    /** The panel has no address that a server could reach. */
    blocked: boolean;
}

type Role = 'app' | 'database';
type Half = { name?: string; server_id?: PublicId };
type Errors = Partial<Record<string, string>>;

interface OwnPair {
    attempt: string;
    project_id?: PublicId;
    web_server: WebServer;
    database_kind: DatabaseKind;
    database_version: string;
    app: Half;
    database: Half;
}

const ROLES = ['app', 'database'] as const;
const about = {
    app: {
        title: 'App server',
        text: 'Runs your sites',
        only: 'Servers that only keep databases are not in this list.',
        none: 'No app server of this project is free. One that has a database server already is not in this list.',
    },
    database: {
        title: 'Database server',
        text: 'Keeps their data',
        only: 'A database server that another server uses is not in this list.',
        none: 'No database server of this project is free. One that another server uses is not in this list.',
    },
};

/** A machine sold with 4 GB says that it has 3.8. */
const nominal = (bytes: number) => formatGigabytes(Math.ceil(bytes / 1024 ** 3) * 1024);

/** An app server and a database server that somebody has already. Each new one gets a command. */
export function OwnPairOrder({ attempt, pair_databases, pair_servers, blocked }: OwnPairProps) {
    const { projects = [] } = usePage().props;
    const wanted = useQueryParam('project');
    const roomy = useRoomy();
    const wide = useTwoColumns();
    const [project, setProject] = useState(projects.find(({ id }) => id === wanted)?.id ?? projects[0]?.id);
    const [here, setHere] = useState({ app: false, database: false });
    const [picked, setPicked] = useState<Partial<Record<Role, PublicId>>>({});
    const [names, setNames] = useState({ app: 'app-1', database: 'db-1' });
    const [webServer, setWebServer] = useState<WebServer>('nginx');
    const [kind, setKind] = useState(pair_databases[0].kind);
    const [version, setVersion] = useState(pair_databases[0].suggested);
    const [local, setLocal] = useState<Errors>({});
    const [error, setError] = useState('');
    const http = useHttp<OwnPair, { project_id: PublicId; commands: InstallCommand[] }>({
        attempt,
        web_server: webServer,
        database_kind: kind,
        database_version: version,
        app: {},
        database: {},
    });
    const errors: Errors = { ...(http.errors as Errors), ...local };
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, errors);

    const free = pair_servers.filter((server) => !project || server.project_id === project);
    const servers = {
        app: free.filter((server) => !server.keeps),
        database: free.filter((server) => server.keeps),
    };
    const chosen = (role: Role) => servers[role].find(({ id }) => id === picked[role]) ?? servers[role].at(0);
    const offer = pair_databases.find((item) => item.kind === kind) ?? pair_databases[0];
    const fresh = ROLES.filter((role) => !here[role]);
    const program = here.database ? (chosen('database')?.program ?? kind) : kind;
    const missing = ROLES.some((role) => here[role] && !chosen(role));

    const clear = (...fields: string[]) => {
        setError('');
        setLocal({});
        http.clearErrors(...(fields as Parameters<typeof http.clearErrors>));
    };
    const half = (role: Role): Half => (here[role] ? { server_id: chosen(role)?.id } : { name: names[role] });
    const nameOf = (role: Role) => (here[role] ? chosen(role)?.name : names[role]);

    async function submit(event: FormEvent) {
        event.preventDefault();
        if (http.processing) return;
        const problems: Errors = {};
        for (const role of fresh) {
            if (!NAME.test(names[role])) {
                problems[`${role}.name`] = 'Use lowercase letters, digits and dashes, like app-1.';
            }
        }
        if (nameOf('app') === nameOf('database')) {
            problems[here.database ? 'app.name' : 'database.name'] ??= 'Give the two servers different names.';
        }
        setError('');
        setLocal(problems);
        if (Object.keys(problems).length > 0) {
            focusError();
            return;
        }
        http.transform(() => ({
            attempt,
            project_id: project,
            web_server: webServer,
            database_kind: kind,
            database_version: version,
            app: half('app'),
            database: half('database'),
        }));
        try {
            const made = await http.post('/server-pairs/own');
            if (!made) return;
            handoff(...made.commands);
            router.visit(`/projects/${made.project_id}`);
        } catch {
            focusError();
            setError(fresh.length > 0 ? 'Couldn’t get the commands. Try again.' : 'Couldn’t connect them. Try again.');
        }
    }

    const fields: Record<Role, ReactNode> = {
        app: (
            <Setting
                roomy={roomy}
                label="Web server"
                of={about.app.title}
                value={partName(webServer)}
                mark={
                    <span className="grid w-6 place-items-center">
                        <BrandMark name={webServer} size={webServer === 'caddy' ? 22 : 18} />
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
                    value={webServer}
                    onChange={setWebServer}
                    error={errors.web_server}
                >
                    <p className="text-[12px] leading-4 text-fg-muted">
                        Both get HTTPS certificates by themselves. You can’t change this after setup starts.
                    </p>
                </Tiles>
            </Setting>
        ),
        database: (
            <Setting
                roomy={roomy}
                label="Database"
                of={about.database.title}
                value={`${partName(kind)} ${version}`}
                mark={
                    <span className="grid w-7 place-items-center">
                        <PartMark part={kind} size={18} />
                    </span>
                }
                error={errors.database_kind ?? errors.database_version}
            >
                <Tiles
                    legend="Database"
                    name="database_kind"
                    options={pair_databases.map((item, index) => ({
                        value: item.kind,
                        mark: <PartMark part={item.kind} size={24} />,
                        suggested: index === 0,
                    }))}
                    value={kind}
                    onChange={(next) => {
                        clear('database_kind', 'database_version');
                        setKind(next);
                        setVersion(pair_databases.find((item) => item.kind === next)?.suggested ?? version);
                    }}
                    error={errors.database_kind}
                >
                    <Picker
                        label={`${partName(kind)} version`}
                        value={version}
                        invalid={Boolean(errors.database_version)}
                        options={offer.versions.map((item) => ({
                            value: item.version,
                            label: `Version ${item.version}`,
                            [wide ? 'hint' : 'detail']: `Fixes until ${formatMonth(item.until)}`,
                            badge: item.version === offer.suggested ? 'suggested' : undefined,
                        }))}
                        onChange={setVersion}
                    />
                    {errors.database_version && <ValidationMessage>{errors.database_version}</ValidationMessage>}
                    {kind !== 'postgresql' && (
                        <p className="text-[12px] leading-4 text-fg-muted">
                            The setup of a database server installs PostgreSQL too.
                        </p>
                    )}
                </Tiles>
            </Setting>
        ),
    };

    const card = (role: Role) => {
        const { title, text } = about[role];
        const invalid = errors[`${role}.name`];
        return (
            <PairCard role={role} title={title} text={text} label={title}>
                <div className="@container max-sm:pt-0.5 sm:grid sm:content-start sm:gap-3.5 sm:px-4 sm:pt-0.5 sm:pb-4">
                    {free.length > 0 && (
                        <Which
                            role={role}
                            here={here[role]}
                            onChange={(value) => {
                                clear(`${role}.name`, `${role}.server_id`, role);
                                setHere({ ...here, [role]: value });
                            }}
                        />
                    )}
                    {here[role] ? (
                        <Known
                            role={role}
                            servers={servers[role]}
                            server={chosen(role)}
                            error={errors[`${role}.server_id`]}
                            onChange={(id) => {
                                clear(`${role}.server_id`);
                                setPicked({ ...picked, [role]: id });
                            }}
                        />
                    ) : (
                        <div className="contents max-sm:block max-sm:border-t max-sm:border-line-muted">
                            <Setting roomy={roomy} label="Name" of={title} value={names[role]} error={invalid}>
                                <Field label="Name in Sokmo" error={invalid}>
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
                                            value={names[role]}
                                            onChange={(event) => {
                                                clear(`${role}.name`);
                                                setNames({ ...names, [role]: event.target.value });
                                            }}
                                        />
                                    )}
                                </Field>
                            </Setting>
                            {fields[role]}
                        </div>
                    )}
                </div>
            </PairCard>
        );
    };

    const memory =
        here.database || offer.least_memory_mb <= 1024
            ? '1 GB memory'
            : fresh.length === 2
              ? `1 GB memory, ${formatGigabytes(offer.least_memory_mb)} for ${partName(kind)}`
              : `${formatGigabytes(offer.least_memory_mb)} memory`;
    const several = projects.length > 1;
    return (
        <form noValidate ref={formRef} className="grid min-w-0 grid-cols-1 gap-3.5" onSubmit={submit}>
            {(several || fresh.length > 0) && (
                <Card className="grid grid-cols-1 sm:flex sm:items-start sm:gap-6 sm:px-4 sm:pt-3.5 sm:pb-4">
                    {several && (
                        <div
                            className={cn(
                                'min-w-0 sm:w-[260px] sm:shrink-0',
                                fresh.length > 0 && 'max-sm:border-b max-sm:border-line-muted',
                            )}
                        >
                            <InFilterSheet value={!roomy}>
                                <Pick
                                    roomy={roomy}
                                    loading={false}
                                    label="Project"
                                    value={project}
                                    searchPlaceholder="Find a project"
                                    options={named(projects)}
                                    onChange={(id) => {
                                        clear('project_id', 'app.server_id', 'database.server_id');
                                        setProject(id);
                                        if (!pair_servers.some((server) => server.project_id === id)) {
                                            setHere({ app: false, database: false });
                                        }
                                    }}
                                    error={errors.project_id}
                                />
                            </InFilterSheet>
                        </div>
                    )}
                    {fresh.length > 0 && (
                        <div className="grid min-w-0 flex-1 gap-1.5 max-sm:px-4 max-sm:py-3.5">
                            <h2 className="text-[12.5px] leading-[18px] font-medium text-fg">
                                {fresh.length === 2 ? 'Each server needs' : 'The new server needs'}
                            </h2>
                            <ul className="flex flex-wrap items-center gap-x-6 gap-y-2 sm:min-h-8 sm:pointer-coarse:min-h-11">
                                <Need mark={<BrandMark name="ubuntu" size={16} />}>Ubuntu 24.04 or 26.04</Need>
                                <Need mark={<Icon name="memory" size={16} />}>{memory}</Need>
                                <Need mark={<Icon name="disk" size={16} />}>2 GB free storage</Need>
                            </ul>
                        </div>
                    )}
                </Card>
            )}
            <PairMap
                app={card('app')}
                database={card('database')}
                wire="untested"
                mark={<Icon name="link" size={12} />}
                label="Sokmo links them"
            />
            <Card as="section" aria-labelledby="does-title">
                <CardHeader id="does-title" icon="sokmo" title="Sokmo does this by itself" />
                <Chain
                    parts={[
                        ...(fresh.length > 0
                            ? [
                                  {
                                      icon: 'health',
                                      title: 'Checks',
                                      text: 'Nothing is installed before they pass',
                                  } as const,
                              ]
                            : []),
                        { icon: 'network', title: 'Network', text: 'Private if they share one, else encrypted' },
                        {
                            icon: 'firewall',
                            title: 'Firewall',
                            text: `Only the app server reaches ${partName(program)}`,
                        },
                        ...(fresh.length === 0
                            ? [
                                  {
                                      icon: 'health',
                                      title: 'Test',
                                      text: `The app server tries to reach ${partName(program)}`,
                                  } as const,
                              ]
                            : []),
                        { icon: 'env', title: 'Login and .env', text: 'Made with each new site' },
                    ]}
                />
            </Card>
            <FormAlert messages={[errors.panel, errors.attempt, http.hasErrors ? undefined : error]} />
            <div className="flex items-center justify-between gap-3.5 max-sm:flex-col max-sm:items-stretch">
                <p className="text-[12px] leading-4 text-fg-muted">
                    {fresh.length === 2
                        ? 'Nothing changes yet. You get one command for each server.'
                        : fresh.length === 1
                          ? `Nothing changes yet. You get one command, for the ${about[fresh[0]].title.toLowerCase()}.`
                          : 'Both servers keep what is on them.'}
                </p>
                <ActionBar cancel="/servers" busy={http.processing} className="w-auto! shrink-0 max-sm:*:flex-auto!">
                    <Button type="submit" loading={http.processing} disabled={missing || (blocked && fresh.length > 0)}>
                        {fresh.length === 2
                            ? 'Get both commands'
                            : fresh.length === 1
                              ? 'Get the command'
                              : 'Connect both servers'}
                    </Button>
                </ActionBar>
            </div>
        </form>
    );
}

const Need = ({ mark, children }: { mark: ReactNode; children: ReactNode }) => (
    <li className="flex min-w-0 items-center gap-2 text-[12.5px] leading-[18px] text-fg-2">
        <span aria-hidden="true" className="grid w-[18px] shrink-0 place-items-center">
            {mark}
        </span>
        {children}
    </li>
);

/** Whether the server is new or in Sokmo already: two halves of one bar, in the look of `Segmented`. */
function Which({ role, here, onChange }: { role: Role; here: boolean; onChange: (here: boolean) => void }) {
    return (
        <fieldset className="grid grid-cols-2 gap-[3px] rounded-inner border border-line bg-sunken p-[3px] max-sm:mx-4 max-sm:mb-3">
            <legend className="sr-only">Which {about[role].title.toLowerCase()}</legend>
            {[false, true].map((value) => (
                <label
                    key={String(value)}
                    className="tap-compact flex h-6 min-w-0 cursor-pointer items-center justify-center rounded-knob px-1.5 text-[12px] font-medium whitespace-nowrap text-fg-muted hover:text-fg has-checked:bg-raised light:has-checked:bg-panel has-checked:text-fg has-checked:shadow-[inset_0_0_0_1px_var(--color-line-strong)] has-focus-visible:outline-2 has-focus-visible:outline-(--color-ring) max-sm:h-8 pointer-coarse:h-8"
                >
                    <input
                        type="radio"
                        name={`${role}_here`}
                        checked={here === value}
                        onChange={() => onChange(value)}
                        className="sr-only"
                    />
                    <span className="trim-text">{value ? 'Already in Sokmo' : 'Not in Sokmo yet'}</span>
                </label>
            ))}
        </fieldset>
    );
}

/** A server that is in Sokmo already, with what is on it. */
function Known({
    role,
    servers,
    server,
    error,
    onChange,
}: {
    role: Role;
    servers: PairServer[];
    server?: PairServer;
    error?: string;
    onChange: (id: PublicId) => void;
}) {
    const roomy = useRoomy();
    if (!server) {
        return (
            <p className="text-[12.5px] leading-[18px] text-fg-muted max-sm:border-t max-sm:border-line-muted max-sm:px-4 max-sm:py-3.5">
                {about[role].none}
            </p>
        );
    }
    const picker = {
        label: 'Server',
        value: server.id,
        options: servers.map(({ id, name, provider, region, ip_address, memory }) => ({
            value: id,
            label: name,
            icon: <ProviderMark provider={provider} size={18} />,
            detail: [ip_address, memory && nominal(memory[1]), placeOf(provider, region)?.city]
                .filter(Boolean)
                .join(' · '),
        })),
        onChange,
        searchPlaceholder: 'Find a server',
        note: about[role].only,
    };
    const app = role === 'app';
    return (
        <>
            {roomy ? (
                <Field label="Server" error={error}>
                    {({ id, describedBy, invalid }) => (
                        <Picker {...picker} id={id} describedBy={describedBy} invalid={invalid} />
                    )}
                </Field>
            ) : (
                <InFilterSheet value>
                    <div className="border-y border-line-muted">
                        <Picker {...picker} size="bar" invalid={Boolean(error)} />
                        {error && (
                            <div className="px-4 pb-3">
                                <ValidationMessage>{error}</ValidationMessage>
                            </div>
                        )}
                    </div>
                </InFilterSheet>
            )}
            <div className="grid grid-cols-2 gap-4 max-sm:px-4 max-sm:py-3.5">
                <Level what="Memory" use={server.memory} />
                <Level what="Storage" use={server.storage} />
            </div>
            <ul className="divide-y divide-line-muted border-t border-line-muted sm:-mx-4 sm:-mb-4">
                <Stays
                    mark={
                        app ? (
                            <BrandMark name={server.web_server} size={server.web_server === 'caddy' ? 28 : 22} />
                        ) : (
                            <PartMark part={server.program} size={24} />
                        )
                    }
                    title={app ? partName(server.web_server) : `${partName(server.program)} ${server.version}`}
                >
                    Is on it already, and stays
                </Stays>
                {app && server.sites > 0 && (
                    <Stays
                        mark={<Icon name="site" size={20} className="text-fg-2" />}
                        title={plural(server.sites, 'site')}
                    >
                        {server.sites === 1 ? 'Keeps running as it is' : 'Keep running as they are'}
                    </Stays>
                )}
            </ul>
        </>
    );
}

const Stays = ({ mark, title, children }: { mark: ReactNode; title: string; children: ReactNode }) => (
    <li className="flex min-h-16 items-center gap-3 px-4">
        <span aria-hidden="true" className="grid w-9 shrink-0 place-items-center">
            {mark}
        </span>
        <span className="grid min-w-0">
            <span className="text-[13px] leading-[18px] font-medium text-fg">{title}</span>
            <span className="text-[12px] leading-4 text-fg-muted">{children}</span>
        </span>
    </li>
);
