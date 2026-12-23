import { usePage } from '@inertiajs/react';
import { useMemo } from 'react';

import { Button } from '@/components/Button';
import { SitesEmpty } from '@/components/FirstRun';
import { SelectButton } from '@/components/MoveToProject';
import { PageHeader } from '@/components/PageHeader';
import { ProjectFilter } from '@/components/ProjectFilter';
import { ProjectsHint } from '@/components/ProjectsHint';
import { SitesList } from '@/components/SitesList';
import { usePermissions } from '@/hooks/usePermissions';
import { useSelection } from '@/hooks/useSelection';
import { useRoomy } from '@/hooks/useWide';
import { formatNumber, plural } from '@/lib/format';
import type { SitesIndexPageProps } from '@/types/pages';

export default function SitesIndex({ sites, unreachable_servers, project, projects_hint }: SitesIndexPageProps) {
    const { manage } = usePermissions();
    const roomy = useRoomy();
    const { projects = [] } = usePage().props;
    const up = sites.filter((site) => site.status === 'up').length;
    const selection = useSelection(useMemo(() => sites.map((site) => site.id), [sites]));
    // Projects come up once there is something to sort: a second project or a long list.
    const canMove = manage && sites.length > 1 && (projects.length > 1 || sites.length > 10);

    return (
        <>
            <PageHeader
                title="Sites"
                description={
                    sites.length > 0
                        ? `${formatNumber(up)} of ${plural(sites.length, 'site')} up.${roomy ? ' Pick one to view its releases and logs.' : ''}`
                        : undefined
                }
                actionsClassName="max-sm:w-auto"
                actions={
                    manage &&
                    sites.length > 0 && (
                        <>
                            {canMove && roomy && <SelectButton selection={selection} />}
                            <Button
                                href={'/sites/create' + (project ? `?project=${project.id}` : '')}
                                icon="site"
                                variant="primary"
                            >
                                Create a site
                            </Button>
                        </>
                    )
                }
            />

            {canMove && !roomy ? (
                <div className="flex gap-2">
                    <ProjectFilter project={project} className="max-w-none min-w-0 flex-1" />
                    <SelectButton selection={selection} />
                </div>
            ) : (
                <ProjectFilter project={project} />
            )}
            {projects_hint && !selection.on && <ProjectsHint onSelect={selection.start} />}

            {sites.length === 0 ? (
                <SitesEmpty project={project} />
            ) : (
                <SitesList sites={sites} unreachable={unreachable_servers} project={project} selection={selection} />
            )}
        </>
    );
}
