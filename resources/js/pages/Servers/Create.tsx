import { useForm } from '@inertiajs/react';
import { useRef, type FormEvent } from 'react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Choice, Field, TextInput } from '@/components/Field';
import { PageHeader } from '@/components/PageHeader';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { provisionLabels } from '@/lib/status';
import { checkIp, checkPort, checkRequired, compact, type Errors } from '@/lib/validate';
import type { ServerProvider } from '@/types/models';

interface ServerForm {
    name: string;
    ip_address: string;
    ssh_port: number;
    provider: ServerProvider;
    size_label: string;
    /** The PostgreSQL major version, as the radio's value. */
    postgres_version: string;
}

type ServerField = keyof ServerForm;

function check(data: ServerForm): Errors<ServerField> {
    return compact<ServerField>({
        name: checkRequired(data.name, 'a name, like sg-prod-1'),
        ip_address: checkIp(data.ip_address.trim()),
        ssh_port: checkPort(data.ssh_port, { min: 1, max: 65535 }),
    });
}

interface ServersCreateProps {
    /** The major versions a new server may run, newest first. */
    postgres_versions?: number[];
    postgres_default?: number;
}

/** What each version is, for the radio's description. */
function postgresNote(version: number, recommended: number): string {
    if (version === recommended) {
        return 'Recommended: mature, with a year of fixes';
    }
    return version > recommended ? 'Newest release, still early' : 'Older, still supported upstream';
}

export default function ServersCreate({ postgres_versions = [19, 18, 17], postgres_default = 18 }: ServersCreateProps) {
    const form = useForm<ServerForm>({
        name: '',
        ip_address: '',
        ssh_port: 22,
        provider: 'digitalocean',
        size_label: '',
        postgres_version: String(postgres_default),
    });
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);

    /** Sets a value, and re-checks the field if it is already showing an error. */
    function set<K extends ServerField>(field: K, value: ServerForm[K]) {
        form.setData((data) => ({ ...data, [field]: value }));
        if (form.errors[field]) {
            const message = check({ ...form.data, [field]: value })[field];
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
            form.setError(problems as Record<ServerField, string>);
            focusError();
            return;
        }
        form.transform((data) => ({
            ...data,
            name: data.name.trim(),
            ip_address: data.ip_address.trim(),
            size_label: data.size_label.trim() || null,
            postgres_version: Number(data.postgres_version),
        }));
        form.post('/servers', { onError: focusError });
    }

    return (
        <>
            <PageHeader
                crumbs={[{ label: 'Servers', href: '/servers' }, { label: 'New' }]}
                title="Add a server"
                description="Add a fresh Ubuntu 24.04 server you can reach as root over SSH. Sokmo sets it up in eight steps, then monitors it."
            />

            <div className="grid grid-cols-1 items-start gap-x-4 gap-y-4 lg:grid-cols-[minmax(0,1fr)_300px]">
                <Card as="section" aria-labelledby="details-title" className="min-w-0">
                    <CardHeader
                        id="details-title"
                        title="Server details"
                        icon="server"
                        description="reachable as root over SSH"
                    />
                    <form ref={formRef} onSubmit={submit} className="flex flex-col" noValidate>
                        <div className="flex flex-col gap-5 border-t border-line px-4 pt-4 pb-5">
                            <Field
                                label="Name"
                                hint="Something short you'll recognise, like sg-prod-1."
                                error={form.errors.name}
                            >
                                {({ id, describedBy, invalid }) => (
                                    <TextInput
                                        id={id}
                                        aria-describedby={describedBy}
                                        aria-invalid={invalid}
                                        value={form.data.name}
                                        onChange={(event) => set('name', event.target.value)}
                                        autoComplete="off"
                                        spellCheck={false}
                                        required
                                    />
                                )}
                            </Field>

                            <div className="grid grid-cols-1 gap-5 sm:grid-cols-[minmax(0,1fr)_120px]">
                                <Field label="IP address" error={form.errors.ip_address}>
                                    {({ id, describedBy, invalid }) => (
                                        <TextInput
                                            id={id}
                                            mono
                                            inputMode="decimal"
                                            aria-describedby={describedBy}
                                            aria-invalid={invalid}
                                            value={form.data.ip_address}
                                            onChange={(event) => set('ip_address', event.target.value)}
                                            placeholder="203.0.113.10"
                                            autoComplete="off"
                                            spellCheck={false}
                                            required
                                        />
                                    )}
                                </Field>
                                <Field label="SSH port" error={form.errors.ssh_port}>
                                    {({ id, describedBy, invalid }) => (
                                        <TextInput
                                            id={id}
                                            mono
                                            type="number"
                                            min={1}
                                            max={65535}
                                            aria-describedby={describedBy}
                                            aria-invalid={invalid}
                                            value={form.data.ssh_port}
                                            onChange={(event) => set('ssh_port', Number(event.target.value))}
                                            required
                                        />
                                    )}
                                </Field>
                            </div>

                            <Choice<ServerProvider>
                                legend="Where does it live?"
                                name="provider"
                                value={form.data.provider}
                                onChange={(value) => form.setData('provider', value)}
                                error={form.errors.provider}
                                options={[
                                    {
                                        value: 'digitalocean',
                                        label: 'DigitalOcean',
                                        description: 'A droplet you created',
                                    },
                                    {
                                        value: 'custom',
                                        label: 'Somewhere else',
                                        description: 'Any Ubuntu 24.04 server',
                                    },
                                ]}
                            />

                            <Choice<string>
                                legend="PostgreSQL"
                                name="postgres_version"
                                value={form.data.postgres_version}
                                onChange={(value) => form.setData('postgres_version', value)}
                                error={form.errors.postgres_version}
                                options={postgres_versions.map((version) => ({
                                    value: String(version),
                                    label: `PostgreSQL ${version}`,
                                    description: postgresNote(version, postgres_default),
                                }))}
                            />

                            <Field
                                label="Size (optional)"
                                hint="For your own reference, like 2 vCPU · 2 GB."
                                error={form.errors.size_label}
                            >
                                {({ id, describedBy, invalid }) => (
                                    <TextInput
                                        id={id}
                                        aria-describedby={describedBy}
                                        aria-invalid={invalid}
                                        value={form.data.size_label}
                                        onChange={(event) => form.setData('size_label', event.target.value)}
                                        autoComplete="off"
                                    />
                                )}
                            </Field>
                        </div>
                        <div className="flex flex-wrap gap-2 border-t border-line px-4 py-3">
                            <Button
                                type="submit"
                                icon="server"
                                variant="primary"
                                loading={form.processing}
                                loadingText="Adding…"
                            >
                                Add server
                            </Button>
                            <Button href="/servers" variant="default">
                                Cancel
                            </Button>
                        </div>
                    </form>
                </Card>

                <Card as="aside" aria-labelledby="plan-title" className="lg:sticky lg:top-6">
                    <CardHeader id="plan-title" title="What happens next" icon="scheduler" />
                    <p className="border-t border-line px-4 pt-3 pb-2 text-[12.5px] leading-relaxed text-fg-muted">
                        After you add it, you get an SSH key for root&apos;s authorized_keys. Once it is on the server,
                        press Start and Sokmo works through these steps.
                    </p>
                    <ol className="px-4 pt-1 pb-3">
                        {provisionLabels.map((label, index) => (
                            <li
                                key={label}
                                className="relative flex min-h-9 items-center gap-3 text-[12.5px] text-fg-2"
                            >
                                <span
                                    aria-hidden="true"
                                    className={`absolute left-[10.5px] w-px bg-line ${index === 0 ? 'top-1/2' : 'top-0'} ${index === provisionLabels.length - 1 ? 'bottom-1/2' : 'bottom-0'}`}
                                />
                                <span
                                    aria-hidden="true"
                                    className="num relative z-[1] grid size-[22px] shrink-0 place-items-center rounded-full border border-line-strong bg-panel text-[10.5px] text-fg-muted"
                                >
                                    {index + 1}
                                </span>
                                {label}
                            </li>
                        ))}
                    </ol>
                </Card>
            </div>
        </>
    );
}
