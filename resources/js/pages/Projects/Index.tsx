import { Link } from '@inertiajs/react';
import { useState } from 'react';
import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { Icon } from '@/components/Icon';
import { ChevronRight, Plus } from '@/components/icons';
import { PageHeader } from '@/components/PageHeader';
import { DeleteProject, ProjectDialog } from '@/components/ProjectDialogs';
import { RoleChip } from '@/components/ServerRole';
import { useRoomy } from '@/hooks/useWide';
import { formatNumber, plural } from '@/lib/format';
import type { ServerRole } from '@/types/models';
import type { Project } from '@/types/shared';

interface Row extends Project {
    servers: { id: string; name: string; role: ServerRole }[];
    sites: number;
    sites_down: number;
    databases: number;
    /** The status page about this project. */
    status_page: string | null;
}

const uses = [
    { icon: 'site', text: 'Give each product or client its own list of sites, on any server.' },
    { icon: 'filter', text: 'Filter the overview, sites, servers and deploys to one project.' },
    { icon: 'database', text: 'Stop a site from using another product’s database server.' },
] as const;

/** Two lines each. The page of a project has its servers, its status page and the buttons to change it. */
function PhoneProjects({ rows, about }: { rows: Row[]; about: string }) {
    return (
        <Card as="section" aria-label="All projects">
            <ul className="divide-y divide-line-muted">
                {rows.map((project) => (
                    <li
                        key={project.id}
                        className="relative flex min-h-14 items-center gap-3 px-4 py-2.5 transition-colors duration-100 active:bg-hover"
                    >
                        <Icon name="folder" className="shrink-0 text-fg-2" />
                        <div className="flex min-w-0 flex-1 flex-col gap-0.5">
                            <div className="flex items-center gap-3">
                                <h2 className="flex min-w-0 flex-1 text-[13px] leading-5 font-medium">
                                    <Link
                                        href={`/projects/${project.id}`}
                                        prefetch
                                        title={project.name}
                                        className="stretch-link min-w-0 truncate"
                                    >
                                        {project.name}
                                    </Link>
                                </h2>
                                {project.sites_down > 0 && (
                                    <span className="nums shrink-0 text-[12px] font-medium text-danger-fg">
                                        {formatNumber(project.sites_down)} down
                                    </span>
                                )}
                            </div>
                            <p className="nums truncate text-[12px] leading-[18px] text-fg-muted">
                                {[
                                    plural(project.sites, 'site'),
                                    plural(project.servers.length, 'server'),
                                    plural(project.databases, 'database'),
                                ].join(' · ')}
                            </p>
                        </div>
                        <ChevronRight size={16} aria-hidden="true" className="-mr-1 shrink-0 text-fg-subtle" />
                    </li>
                ))}
            </ul>
            <p className="border-t border-line px-4 py-2.5 text-[12px] text-pretty text-fg-muted">{about}</p>
        </Card>
    );
}

/** More servers than this are one press away, on the project's page. */
const SHOWN_SERVERS = 5;

export default function Projects({ rows, can_manage }: { rows: Row[]; can_manage: boolean }) {
    const [edit, setEdit] = useState<{ open: boolean; project?: Project }>({ open: false });
    const [remove, setRemove] = useState<Project | null>(null);
    const roomy = useRoomy();
    const about = 'A project is a product or a client: its sites, and the servers that belong to it.';
    return (
        <>
            <PageHeader
                icon="folder"
                title="Projects"
                description={roomy && about}
                actions={
                    can_manage && (
                        <Button icon={Plus} variant="primary" onClick={() => setEdit({ open: true })}>
                            New project
                        </Button>
                    )
                }
            />
            <div className="grid grid-cols-[repeat(auto-fit,minmax(min(100%,22rem),1fr))] items-start gap-3.5">
                {!roomy && <PhoneProjects rows={rows} about={about} />}
                {(roomy ? rows : []).map((project) => (
                    <Card as="section" key={project.id} aria-label={project.name}>
                        <div className="flex items-start gap-3 border-b border-line-muted px-4 pt-4 pb-3">
                            <Icon name="folder" className="mt-0.5 text-fg-2" />
                            <div className="min-w-0 flex-1">
                                <h2 className="text-answer [overflow-wrap:anywhere]">
                                    <Link
                                        href={`/projects/${project.id}`}
                                        className="relative hover:underline pointer-coarse:after:absolute pointer-coarse:after:-inset-x-2 pointer-coarse:after:-inset-y-3.5"
                                    >
                                        {project.name}
                                    </Link>
                                </h2>
                                <p className="mt-0.5 text-ui text-fg-muted">
                                    {plural(project.sites, 'site')}
                                    {project.sites_down > 0 && (
                                        <span className="text-danger-fg">
                                            {' '}
                                            · {formatNumber(project.sites_down)} down
                                        </span>
                                    )}{' '}
                                    · {plural(project.databases, 'database')}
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
                                    <Button
                                        size="sm"
                                        variant="default"
                                        onClick={() => setEdit({ open: true, project })}
                                    >
                                        Rename
                                    </Button>
                                    {rows.length > 1 && !project.servers.length && !project.sites && (
                                        <Button size="sm" variant="danger" onClick={() => setRemove(project)}>
                                            Delete
                                        </Button>
                                    )}
                                </div>
                            )}
                        </div>
                        {project.servers.length > 0 ? (
                            <ul className="divide-y divide-line-muted py-1">
                                {project.servers.slice(0, SHOWN_SERVERS).map((server) => (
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
                                {project.servers.length > SHOWN_SERVERS && (
                                    <li>
                                        <Link
                                            href={`/servers?project=${project.id}`}
                                            className="flex min-h-11 items-center px-4 text-ui text-accent-fg hover:underline"
                                        >
                                            See all {formatNumber(project.servers.length)} servers
                                            <span className="sr-only"> of {project.name}</span>
                                        </Link>
                                    </li>
                                )}
                            </ul>
                        ) : (
                            <p className="flex min-h-11 flex-wrap items-center gap-x-2 px-4 py-2 text-ui text-fg-muted">
                                No servers of its own.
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
                        <h2 id="why-projects" className="text-answer">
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
                open={edit.open}
                project={edit.project}
                close={() => setEdit((last) => ({ ...last, open: false }))}
            />
            <DeleteProject project={remove} close={() => setRemove(null)} />
        </>
    );
}
