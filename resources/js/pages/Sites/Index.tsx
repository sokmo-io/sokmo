import { Plus } from '@/components/icons';
import { usePage } from '@inertiajs/react';
import { useMemo } from 'react';

import { Button } from '@/components/Button';
import { SitesEmpty } from '@/components/FirstRun';
import { SelectButton } from '@/components/MoveToProject';
import { PageHeader } from '@/components/PageHeader';
import { phpSentence } from '@/components/php/PhpFilters';
import { ProjectFilter } from '@/components/ProjectFilter';
import { ProjectsHint } from '@/components/ProjectsHint';
import { SitesList } from '@/components/SitesList';
import { usePermissions } from '@/hooks/usePermissions';
import { usePhpSites } from '@/hooks/usePhpSites';
import { useSelection } from '@/hooks/useSelection';
import { useRoomy } from '@/hooks/useWide';
import { formatNumber, plural } from '@/lib/format';
import type { SitesIndexPageProps } from '@/types/pages';

export default function SitesIndex({
    sites,
    unreachable_servers,
    project,
    projects_hint,
    php_filter,
    php_choices,
}: SitesIndexPageProps) {
    const { manage } = usePermissions();
    const roomy = useRoomy();
    const { projects = [] } = usePage().props;
    const up = sites.filter((site) => site.status === 'up').length;
    const unchecked = sites.filter((site) => site.status === 'unchecked' || site.status === 'unknown').length;
    const php = usePhpSites(php_filter, php_choices);
    const none = sites.length === 0 && !php.filter;
    const selection = useSelection(useMemo(() => sites.map((site) => site.id), [sites]));
    // Projects come up once there is something to sort: a second project or a long list.
    const canMove = manage && sites.length > 1 && (projects.length > 1 || sites.length > 10);

    return (
        <>
            <PageHeader
                title="Sites"
                description={
                    php.filter
                        ? roomy
                            ? phpSentence(php.filter, sites.length)
                            : `${plural(sites.length, 'site')} found.`
                        : sites.length > 0
                          ? `${formatNumber(up)} of ${plural(sites.length, 'site')} up${unchecked > 0 ? `, ${formatNumber(unchecked)} not checked` : ''}.${roomy ? ' Pick one to view its releases and logs.' : ''}`
                          : undefined
                }
                actionsClassName="max-sm:w-auto"
                actions={
                    !none && (
                        <>
                            <Button href="/sites/protection" icon="security" variant="default">
                                Protection
                            </Button>
                            {manage && (
                                <>
                                    {canMove && roomy && <SelectButton selection={selection} />}
                                    <Button
                                        href={'/sites/create' + (project ? `?project=${project.id}` : '')}
                                        icon={Plus}
                                        variant="primary"
                                    >
                                        Create a site
                                    </Button>
                                </>
                            )}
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

            {none ? (
                <SitesEmpty project={project} />
            ) : (
                <SitesList
                    sites={sites}
                    unreachable={unreachable_servers}
                    project={project}
                    php={php}
                    selection={selection}
                />
            )}
        </>
    );
}
