import { ChevronRight, Plus } from '@/components/icons';
import { Link, usePage } from '@inertiajs/react';
import { useMemo } from 'react';

import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { SitesEmpty } from '@/components/FirstRun';
import { Icon } from '@/components/Icon';
import { SelectButton } from '@/components/MoveToProject';
import { PageHeader } from '@/components/PageHeader';
import { phpSentence } from '@/components/php/PhpFilters';
import { ProjectFilter } from '@/components/ProjectFilter';
import { ProjectsHint } from '@/components/ProjectsHint';
import { StateWord } from '@/components/ServerRack';
import { SitesList } from '@/components/SitesList';
import { usePermissions } from '@/hooks/usePermissions';
import { usePhpSites } from '@/hooks/usePhpSites';
import { useSelection } from '@/hooks/useSelection';
import { useRoomy } from '@/hooks/useWide';
import { formatNumber, plural } from '@/lib/format';
import { listedLook } from '@/lib/serverState';
import type { SitesIndexPageProps } from '@/types/pages';

function PanelServer({ server }: { server: SitesIndexPageProps['panel_server'] }) {
    if (!server) return null;
    const { label, tone } = listedLook(server);
    return (
        <Card>
            <Link
                href={`/servers/${server.id}`}
                className="flex min-h-11 items-center gap-2 rounded-lg px-4 text-title hover:bg-hover"
            >
                <Icon name="server" size={16} className="shrink-0 text-fg-2" />
                <span className="min-w-0 flex-1 truncate font-mono" title={server.name}>
                    {server.name}
                </span>
                <StateWord tone={tone} label={label} />
                <ChevronRight size={16} aria-hidden="true" className="shrink-0 text-fg-muted" />
            </Link>
        </Card>
    );
}

export default function SitesIndex({
    panel_server,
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

            <PanelServer server={panel_server} />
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
                    showServer={!panel_server}
                    unreachable={unreachable_servers}
                    project={project}
                    php={php}
                    selection={selection}
                />
            )}
        </>
    );
}
