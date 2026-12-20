import { router, useHttp } from '@inertiajs/react';
import { useState } from 'react';
import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { Field, Select, TextInput } from '@/components/Field';
import { PageHeader } from '@/components/PageHeader';
import { handoff, type InstallCommand } from '@/lib/installCommand';

interface ServersCreateProps {
    postgres_versions: number[];
    postgres_default: number;
}

export default function ServersCreate({ postgres_versions, postgres_default }: ServersCreateProps) {
    const form = useHttp<{ name: string; postgres_version: number }, InstallCommand>({
        name: '',
        postgres_version: postgres_default,
    });
    const [error, setError] = useState('');
    async function submit() {
        setError('');
        try {
            const command = await form.post('/servers/connect');
            if (!command) return;
            handoff(command);
            router.visit('/servers/' + command.id);
        } catch {
            setError('Couldn’t get a command. Try again.');
        }
    }
    return (
        <>
            <PageHeader
                icon="server"
                crumbs={[{ label: 'Servers', href: '/servers' }, { label: 'New' }]}
                title="Add a server"
            />
            <Card className="max-w-xl">
                <form
                    className="grid gap-5 p-5"
                    onSubmit={(event) => {
                        event.preventDefault();
                        void submit();
                    }}
                >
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
                    <details>
                        <summary className="cursor-pointer text-ui text-fg-2">Advanced</summary>
                        <Field className="mt-3" label="PostgreSQL version" error={form.errors.postgres_version}>
                            {({ id }) => (
                                <Select
                                    id={id}
                                    value={form.data.postgres_version}
                                    onChange={(e) => form.setData('postgres_version', Number(e.target.value))}
                                >
                                    {postgres_versions.map((version) => (
                                        <option key={version}>{version}</option>
                                    ))}
                                </Select>
                            )}
                        </Field>
                    </details>
                    <div className="grid justify-items-start gap-2.5">
                        <Button type="submit" loading={form.processing} variant="primary">
                            Get the install command
                        </Button>
                        {error && !form.hasErrors && (
                            <p role="alert" className="text-ui text-danger-fg">
                                {error}
                            </p>
                        )}
                        <p className="text-xs leading-relaxed text-fg-muted">
                            Fresh Ubuntu 24.04 (x86-64) with at least 1 GB RAM and 2 GB free disk. Ports 22, 80 and 443
                            open.
                        </p>
                    </div>
                </form>
            </Card>
        </>
    );
}
