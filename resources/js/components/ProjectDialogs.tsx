import { useForm } from '@inertiajs/react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { Field, TextInput } from '@/components/Field';
import { FormAlert } from '@/components/FormAlert';
import { Cut, Line, Side } from '@/components/RemovalPicture';
import type { Project } from '@/types/shared';

/** Names a new project, or renames one. */
export function ProjectDialog({ open, project, close }: { open: boolean; project?: Project; close: () => void }) {
    return (
        <Dialog open={open} title={project ? 'Rename project' : 'New project'} onClose={close}>
            <ProjectForm project={project} close={close} />
        </Dialog>
    );
}

function ProjectForm({ project, close }: { project?: Project; close: () => void }) {
    const form = useForm({ name: project?.name ?? '' });
    return (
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
    );
}

/** Shows what goes with an empty project. It holds nothing, so one step is enough. */
export function DeleteProject({ project, close }: { project: Project | null; close: () => void }) {
    return (
        <Dialog
            open={!!project}
            title={<span className="[overflow-wrap:anywhere]">Delete {project?.name}?</span>}
            onClose={close}
            className="w-[min(560px,calc(100vw-2rem))]"
        >
            {project && <DeleteForm project={project} close={close} />}
        </Dialog>
    );
}

function DeleteForm({ project, close }: { project: Project; close: () => void }) {
    const form = useForm({ project: '' });
    return (
        <div className="grid gap-4 text-ui">
            <div className="grid sm:grid-cols-[minmax(0,1fr)_2.75rem_minmax(0,1fr)]">
                <Side title="Deleted" icon="folder" going>
                    <Line icon="folder">{project.name} and its page</Line>
                </Side>
                <Cut />
                <Side title="Stays" icon="grid">
                    <Line icon="site">All your sites and servers. None is in this project</Line>
                </Side>
            </div>
            <FormAlert messages={[form.errors.project]} />
            <ActionBar cancel={close} busy={form.processing} focusCancel>
                <Button
                    variant="destructive"
                    loading={form.processing}
                    onClick={() => form.delete(`/projects/${project.id}`, { onSuccess: close })}
                >
                    Delete project
                </Button>
            </ActionBar>
        </div>
    );
}
