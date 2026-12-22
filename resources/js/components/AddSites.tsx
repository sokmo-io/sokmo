import { useForm, usePage } from '@inertiajs/react';
import { useEffect, useMemo } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { FormAlert } from '@/components/FormAlert';
import { SiteChooser } from '@/components/SiteChooser';
import { Spinner } from '@/components/Spinner';
import { plural } from '@/lib/format';
import { loadSearchIndex, refreshSearchIndex, useSearchIndex } from '@/lib/searchIndex';
import { usualSections } from '@/lib/statusPages';
import type { StatusSiteOption } from '@/types/models';
import type { Project } from '@/types/shared';

/** Moves sites of other projects into this one. */
export function AddSites({ open, project, close }: { open: boolean; project: Project; close: () => void }) {
    return (
        <Dialog
            open={open}
            onClose={close}
            title={<span className="[overflow-wrap:anywhere]">Add sites to {project.name}</span>}
            description="They move here from their project. They stay on their servers and keep running."
            className="w-[min(560px,calc(100vw-2rem))]"
        >
            <AddSitesForm project={project} close={close} />
        </Dialog>
    );
}

function AddSitesForm({ project, close }: { project: Project; close: () => void }) {
    const { projects = [] } = usePage().props;
    const { index, problem } = useSearchIndex();
    const form = useForm({ sites: [] as string[], project_id: project.id });
    const errors = form.errors as Record<string, string | undefined>;
    useEffect(() => void loadSearchIndex(), []);
    const options = useMemo(() => {
        const projectNames = new Map(projects.map(({ id, name }) => [id, name]));
        const serverNames = new Map(index?.servers.map(({ id, name }) => [id, name]));
        return (index?.sites ?? [])
            .filter((site) => site.project_id !== project.id)
            .map(({ id, name, domain, project_id = '', server_id = '' }): StatusSiteOption => ({
                id,
                name,
                domain,
                project_id,
                project: projectNames.get(project_id) ?? 'Other',
                server_id,
                server: serverNames.get(server_id) ?? 'Other',
            }));
    }, [index, projects, project.id]);
    const chosen = new Set(form.data.sites);

    return (
        <form
            className="flex min-w-0 flex-col gap-3"
            onSubmit={(event) => {
                event.preventDefault();
                form.put('/site-projects', {
                    preserveScroll: true,
                    onSuccess: () => {
                        close();
                        void refreshSearchIndex();
                    },
                });
            }}
        >
            {index ? (
                <SiteChooser
                    options={options}
                    chosen={chosen}
                    onChoose={(ids, on) => {
                        form.clearErrors();
                        form.setData(
                            'sites',
                            on ? [...new Set([...chosen, ...ids])] : form.data.sites.filter((id) => !ids.includes(id)),
                        );
                    }}
                    startBy={usualSections(options)}
                    listClassName="max-h-[min(24rem,calc(100dvh-24rem))]"
                    empty="Every site of this team is in this project already."
                />
            ) : problem ? (
                <div role="alert" className="flex items-center justify-between gap-3 text-[12.5px] text-danger-fg">
                    Couldn’t load your sites.
                    <Button size="sm" variant="default" onClick={() => void loadSearchIndex()}>
                        Try again
                    </Button>
                </div>
            ) : (
                <p role="status" className="flex items-center gap-2 py-3 text-[12.5px] text-fg-muted">
                    <Spinner size={14} /> Loading sites…
                </p>
            )}
            <FormAlert messages={[errors.sites, errors.project_id]} />
            <ActionBar cancel={close} busy={form.processing}>
                <Button type="submit" disabled={chosen.size === 0} loading={form.processing} loadingText="Adding…">
                    {chosen.size > 0 ? `Add ${plural(chosen.size, 'site')}` : 'Add sites'}
                </Button>
            </ActionBar>
        </form>
    );
}
