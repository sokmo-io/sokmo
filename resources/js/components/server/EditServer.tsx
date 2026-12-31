import { useForm, usePage } from '@inertiajs/react';
import { useRef, useState } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { Field, TextInput } from '@/components/Field';
import { FormAlert } from '@/components/FormAlert';
import { ProviderMark, providerChoices, providerName } from '@/components/icons/Chips';
import { MoveToProject } from '@/components/MoveToProject';
import { Picker } from '@/components/Picker';
import { RoleChoices } from '@/components/ServerRole';
import { WebServerChoices } from '@/components/WebServer';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import type { ServerDetail } from '@/types/models';

export function EditServer({ server, manual = false, size }: { server: ServerDetail; manual?: boolean; size?: 'sm' }) {
    const [open, setOpen] = useState(false);
    const waiting = server.status === 'waiting';
    const roleOnly = waiting && !manual && server.ip_address === '0.0.0.0';
    const form = useForm({
        role: server.role,
        web_server: server.web_server ?? ('nginx' as const),
        name: server.name,
        provider: server.provider,
        ip_address: manual && server.ip_address === '0.0.0.0' ? '' : server.ip_address,
        ssh_port: String(server.ssh_port),
    });
    const listed = providerChoices.some((choice) => choice === form.data.provider);
    const needsProvider = !waiting && !listed;
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);
    const close = () => {
        setOpen(false);
        form.reset();
        form.clearErrors();
    };
    return (
        <>
            <Button variant="default" size={size} onClick={() => setOpen(true)}>
                {manual ? 'Enter server details' : roleOnly ? 'Edit setup' : waiting ? 'Edit' : 'Edit provider'}
            </Button>
            <Dialog open={open} title="Edit server" onClose={close} locked={form.processing}>
                <form
                    ref={formRef}
                    noValidate
                    className="grid gap-4"
                    onSubmit={(event) => {
                        event.preventDefault();
                        if (needsProvider) return;
                        form.transform((data) => (roleOnly || !listed ? { ...data, provider: undefined } : data));
                        form.put(`/servers/${server.id}`, {
                            onError: focusError,
                            onSuccess: () => {
                                form.setDefaults();
                                setOpen(false);
                            },
                        });
                    }}
                >
                    {waiting && (
                        <RoleChoices
                            value={form.data.role}
                            onChange={(role) => form.setData('role', role)}
                            error={form.errors.role}
                        />
                    )}
                    {waiting && form.data.role !== 'database' && form.data.web_server !== 'unknown' && (
                        <WebServerChoices
                            value={form.data.web_server}
                            onChange={(webServer) => form.setData('web_server', webServer)}
                            error={form.errors.web_server}
                        />
                    )}
                    {!roleOnly && (
                        <Field label="Provider" error={form.errors.provider}>
                            {({ id, describedBy, invalid }) => (
                                <Picker
                                    label="Provider"
                                    id={id}
                                    describedBy={describedBy}
                                    invalid={invalid}
                                    name="provider"
                                    className="w-fit min-w-52"
                                    value={form.data.provider}
                                    options={providerChoices.map((choice) => ({
                                        value: choice,
                                        label: providerName(choice) ?? choice,
                                        icon: <ProviderMark provider={choice} size={16} />,
                                    }))}
                                    onChange={(provider) =>
                                        form.setData('provider', provider as ServerDetail['provider'])
                                    }
                                />
                            )}
                        </Field>
                    )}
                    {waiting &&
                        !roleOnly &&
                        (
                            [
                                ['name', 'Name'],
                                ['ip_address', 'IP address'],
                                ['ssh_port', 'SSH port'],
                            ] as const
                        ).map(([key, label]) => (
                            <Field key={key} label={label} error={form.errors[key]}>
                                {({ id, describedBy, invalid }) => (
                                    <TextInput
                                        id={id}
                                        aria-describedby={describedBy}
                                        aria-invalid={invalid}
                                        type={key === 'ssh_port' ? 'number' : 'text'}
                                        required
                                        value={form.data[key]}
                                        onChange={(e) => form.setData(key, e.target.value)}
                                    />
                                )}
                            </Field>
                        ))}
                    <FormAlert
                        messages={Object.entries(form.errors)
                            .filter(([key]) => key === 'server')
                            .map(([, value]) => value)}
                    />
                    <ActionBar>
                        <Button variant="default" onClick={close} disabled={form.processing}>
                            Cancel
                        </Button>
                        <Button type="submit" disabled={needsProvider} loading={form.processing}>
                            Save changes
                        </Button>
                    </ActionBar>
                </form>
            </Dialog>
        </>
    );
}

/** The project of a server, when there is more than one to choose from. */
export function useServerProject(server: ServerDetail) {
    const { projects = [] } = usePage().props;
    return projects.length < 2 ? undefined : projects.find((project) => project.id === server.project_id);
}

export function ServerProject({
    server,
    manage,
    row = false,
}: {
    server: ServerDetail;
    manage: boolean;
    /** In a row that already names the project. */
    row?: boolean;
}) {
    const project = useServerProject(server);
    const [open, setOpen] = useState(false);
    if (!project) return null;
    const name = `Project · ${project.name}`;
    if (!manage) return <span className="max-w-full truncate text-ui text-fg-muted">{name}</span>;
    return (
        <>
            <Button
                variant="default"
                size={row ? 'sm' : 'md'}
                className="max-w-full min-w-0 sm:max-w-56 [&>span]:min-w-0"
                aria-label={`Move server from ${project.name}`}
                onClick={() => setOpen(true)}
            >
                {/* The padding leaves room below the letters, which `truncate` would cut off. */}
                <span className="-my-1 block truncate py-1">{row ? 'Move' : name}</span>
            </Button>
            <MoveToProject
                open={open}
                onClose={() => setOpen(false)}
                kind="server"
                items={[server]}
                from={project.id}
            />
        </>
    );
}
