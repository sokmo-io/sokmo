import { useForm } from '@inertiajs/react';
import { useRef, type FormEvent } from 'react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Choice, Field, TextInput } from '@/components/Field';
import { PageHeader } from '@/components/PageHeader';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { provisionLabels } from '@/lib/oyen';
import { checkIp, checkPort, checkRequired, compact, type Errors } from '@/lib/validate';
import type { ServerProvider } from '@/types/models';

interface ServerForm {
    name: string;
    ip_address: string;
    ssh_port: number;
    provider: ServerProvider;
    size_label: string;
}

type ServerField = keyof ServerForm;

function check(data: ServerForm): Errors<ServerField> {
    return compact<ServerField>({
        name: checkRequired(data.name, 'a name, like sg-prod-1'),
        ip_address: checkIp(data.ip_address.trim()),
        ssh_port: checkPort(data.ssh_port, { min: 1, max: 65535 }),
    });
}

export default function ServersCreate() {
    const form = useForm<ServerForm>({
        name: '',
        ip_address: '',
        ssh_port: 22,
        provider: 'digitalocean',
        size_label: '',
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
        }));
        form.post('/servers', { onError: focusError });
    }

    return (
        <>
            <PageHeader
                icon="server"
                crumbs={[{ label: 'Servers', href: '/servers' }, { label: 'New' }]}
                title="Add a server"
                description="Give Oyen a fresh Ubuntu 24.04 server you can reach as root over SSH. He sets it up in seven steps and then watches it for you."
            />

            <div className="grid grid-cols-1 items-start gap-6 lg:grid-cols-[minmax(0,1fr)_340px]">
                <section aria-label="Server details" className="min-w-0 max-w-2xl">
                    <form ref={formRef} onSubmit={submit} className="flex flex-col gap-5" noValidate>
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
                                { value: 'digitalocean', label: 'DigitalOcean', description: 'A droplet you created' },
                                { value: 'custom', label: 'Somewhere else', description: 'Any Ubuntu 24.04 server' },
                            ]}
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

                        <div className="flex flex-wrap gap-2 border-t border-line-muted pt-5">
                            <Button type="submit" icon="server" loading={form.processing} loadingText="Adding…">
                                Add server
                            </Button>
                            <Button href="/servers" variant="default">
                                Cancel
                            </Button>
                        </div>
                    </form>
                </section>

                <Card as="aside" aria-labelledby="plan-title" className="lg:sticky lg:top-6">
                    <CardHeader
                        id="plan-title"
                        title="What Oyen will do"
                        description="After you add it, you get an SSH key for root's authorized_keys. Once it is on the server, press Start and Oyen works through these steps."
                    />
                    <ol className="flex flex-col divide-y divide-line-muted">
                        {provisionLabels.map((label, index) => (
                            <li key={label} className="flex min-h-10 items-center gap-3 px-4 py-2 text-sm">
                                <span
                                    aria-hidden="true"
                                    className="nums grid size-5 shrink-0 place-items-center rounded-full border border-line bg-subtle text-[11px] font-semibold text-fg-muted"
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
