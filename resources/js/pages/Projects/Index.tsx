import { Link, useForm } from '@inertiajs/react';
import { useState } from 'react';
import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { Field, TextInput } from '@/components/Field';
import { FormAlert } from '@/components/FormAlert';
import { Icon } from '@/components/Icon';
import { PageHeader } from '@/components/PageHeader';
import { RoleChip } from '@/components/ServerRole';
import { plural } from '@/lib/format';
import type { ServerRole } from '@/types/models';
import type { Project } from '@/types/shared';

interface Row extends Project {
    servers: { id: string; name: string; role: ServerRole }[];
    sites: number;
    databases: number;
    /** The status page about this project. */
    status_page: string | null;
}

const uses = [
    { icon: 'server', text: 'Keep the app and database servers of each product together.' },
    { icon: 'filter', text: 'Filter the overview, sites and deploys to one project.' },
    { icon: 'database', text: 'Stop a site from using another product’s database server.' },
] as const;

export default function Projects({ rows, can_manage }: { rows: Row[]; can_manage: boolean }) {
    // Each opening gets a new id, so its form starts fresh while the last one may still be closing.
    const [edit, setEdit] = useState<{ id: number; open: boolean; project?: Project }>({ id: 0, open: false });
    const openEdit = (project?: Project) => setEdit(({ id }) => ({ id: id + 1, open: true, project }));
    const [remove, setRemove] = useState<Project | null>(null);
    const deletion = useForm({ project: '' });
    const close = () => {
        setRemove(null);
        deletion.clearErrors();
    };
    return (
        <>
            <PageHeader
                icon="folder"
                title="Projects"
                description="Keep each product’s servers together. Sites can only use database servers in their own project."
                actions={
                    can_manage && (
                        <Button variant="primary" onClick={() => openEdit()}>
                            New project
                        </Button>
                    )
                }
            />
            <div className="grid grid-cols-[repeat(auto-fit,minmax(min(100%,22rem),1fr))] items-start gap-3.5">
                {rows.map((project) => (
                    <Card as="section" key={project.id} aria-label={project.name}>
                        <div className="flex items-start gap-3 border-b border-line-muted px-4 pt-4 pb-3">
                            <Icon name="folder" className="mt-0.5 text-fg-2" />
                            <div className="min-w-0 flex-1">
                                <h2 className="text-sm font-semibold [overflow-wrap:anywhere]">{project.name}</h2>
                                <p className="mt-0.5 text-ui text-fg-muted">
                                    {plural(project.sites, 'site')} · {plural(project.databases, 'database')}
                                </p>
                                {(project.status_page || (can_manage && project.sites > 0)) && (
                                    <Link
                                        href={
                                            project.status_page
                                                ? `/status-pages/${project.status_page}`
                                                : `/status-pages/create?project=${project.id}`
                                        }
                                        className="mt-1 inline-flex items-center text-ui text-accent-fg hover:underline pointer-coarse:min-h-11"
                                    >
                                        {project.status_page ? 'Status page' : 'Create a status page'}
                                        <span className="sr-only"> of {project.name}</span>
                                    </Link>
                                )}
                            </div>
                            {can_manage && (
                                <div className="flex shrink-0 gap-2">
                                    <Button size="sm" variant="default" onClick={() => openEdit(project)}>
                                        Rename
                                    </Button>
                                    {rows.length > 1 && !project.servers.length && (
                                        <Button size="sm" variant="danger" onClick={() => setRemove(project)}>
                                            Delete
                                        </Button>
                                    )}
                                </div>
                            )}
                        </div>
                        {project.servers.length > 0 ? (
                            <ul className="divide-y divide-line-muted py-1">
                                {project.servers.map((server) => (
                                    <li key={server.id}>
                                        <Link
                                            href={`/servers/${server.id}`}
                                            className="flex min-h-11 items-center justify-between gap-3 px-4 text-ui text-fg hover:text-accent-fg"
                                        >
                                            <span className="min-w-0 truncate">{server.name}</span>
                                            <RoleChip role={server.role} />
                                        </Link>
                                    </li>
                                ))}
                            </ul>
                        ) : (
                            <p className="flex min-h-11 flex-wrap items-center gap-x-2 px-4 py-2 text-ui text-fg-muted">
                                No servers yet.
                                {can_manage && (
                                    <Link
                                        href={`/servers/create?project=${project.id}`}
                                        className="inline-flex items-center text-accent-fg hover:underline pointer-coarse:min-h-11"
                                    >
                                        Add a server
                                    </Link>
                                )}
                            </p>
                        )}
                    </Card>
                ))}
                {rows.length === 1 && (
                    <Card as="section" aria-labelledby="why-projects" className="p-4">
                        <h2 id="why-projects" className="text-sm font-semibold">
                            More than one product?
                        </h2>
                        <ul className="mt-3 grid gap-3 text-ui text-fg-2">
                            {uses.map(({ icon, text }) => (
                                <li key={text} className="flex gap-3">
                                    <Icon name={icon} className="mt-0.5 text-fg-muted" />
                                    {text}
                                </li>
                            ))}
                        </ul>
                    </Card>
                )}
            </div>
            <ProjectDialog
                key={edit.id}
                open={edit.open}
                project={edit.project}
                close={() => setEdit((last) => ({ ...last, open: false }))}
            />
            <Dialog
                open={!!remove}
                title={<span className="[overflow-wrap:anywhere]">Delete {remove?.name}?</span>}
                onClose={close}
                locked={deletion.processing}
            >
                <FormAlert messages={[deletion.errors.project]} />
                <ActionBar cancel={close} busy={deletion.processing} focusCancel>
                    <Button
                        variant="destructive"
                        loading={deletion.processing}
                        onClick={() => deletion.delete(`/projects/${remove?.id}`, { onSuccess: close })}
                    >
                        Delete project
                    </Button>
                </ActionBar>
            </Dialog>
        </>
    );
}

function ProjectDialog({ open, project, close }: { open: boolean; project?: Project; close: () => void }) {
    const form = useForm({ name: project?.name ?? '' });
    return (
        <Dialog open={open} title={project ? 'Rename project' : 'New project'} onClose={close} locked={form.processing}>
            <form
                className="grid gap-4"
                onSubmit={(e) => {
                    e.preventDefault();
                    if (project) form.put(`/projects/${project.id}`, { onSuccess: close });
                    else form.post('/projects', { onSuccess: close });
                }}
            >
                <Field label="Project name" error={form.errors.name}>
                    {({ id, describedBy, invalid }) => (
                        <TextInput
                            id={id}
                            aria-describedby={describedBy}
                            aria-invalid={invalid}
                            data-autofocus
                            required
                            maxLength={60}
                            value={form.data.name}
                            onChange={(e) => form.setData('name', e.target.value)}
                        />
                    )}
                </Field>
                <ActionBar cancel={close} busy={form.processing}>
                    <Button type="submit" loading={form.processing}>
                        {project ? 'Save name' : 'Create project'}
                    </Button>
                </ActionBar>
            </form>
        </Dialog>
    );
}
