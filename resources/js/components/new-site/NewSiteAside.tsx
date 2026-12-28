import { MemoryCard } from '@/components/database/Memory';
import { WhatSokmoRuns } from '@/components/RepositoryFindings';
import { SitePlan } from '@/components/SitePlan';
import { WorkflowHelp } from '@/components/WorkflowHelp';
import { Context } from '@/layouts/FormLayout';
import { newDatabaseNames } from '@/lib/databaseChoice';
import { memoryWith } from '@/lib/databasePrograms';
import type { NewSite } from './useNewSite';

/** The database that Sokmo will make, for the picture. */
function planned({ chosen, kind, program, version, place, keeper }: NewSite['database']) {
    if (!chosen || !kind) return null;
    return {
        kind,
        name: [newDatabaseNames[kind], program?.version ?? version].filter(Boolean).join(' '),
        on: place === 'server' && kind !== 'sqlite' ? keeper?.name : undefined,
    };
}

/** The memory of the server of the database, with what this site adds there. */
function plannedMemory({ database, server, redis }: NewSite) {
    const { memoryOf, memory, installs } = database;
    // Redis goes to the server of the site.
    return memory ? memoryWith(memory, installs?.kind ?? null, memoryOf?.id === server?.id ? redis.kept : 0) : null;
}

/** The plan of the site beside its form: where it goes, and what is still missing. */
export function NewSiteAside({ site }: { site: NewSite }) {
    const { stopped, runtime, onServer, server, binary_name, php_version, database } = site;
    const { repository, branch } = site.form.data;
    const { laravelApps, source, project, folder } = site.reading;
    const { memoryOf } = database;
    return (
        <aside
            className={
                stopped && !laravelApps.length
                    ? 'text-ui text-fg-muted max-xl:col-span-full'
                    : 'contents flex-col gap-3.5 *:min-w-0 xl:sticky xl:top-17 xl:row-span-2 xl:flex'
            }
        >
            {stopped && !laravelApps.length ? (
                <Context icon="site" title="What Sokmo runs">
                    <WhatSokmoRuns />
                </Context>
            ) : (
                <>
                    {source.data?.workflow === false && !onServer && runtime && !folder && (
                        <div className="text-ui text-fg-muted max-xl:order-3 max-xl:col-span-full xl:order-last">
                            <WorkflowHelp
                                repository={repository}
                                branch={branch}
                                binary_name={binary_name}
                                runtime={runtime}
                                php_version={php_version}
                                packages={project?.package_manager.value}
                                files={source.data.build_files}
                                again={source.retry}
                                busy={source.loading}
                            />
                        </div>
                    )}
                    {/* A phone has no room to say the same again. */}
                    <SitePlan
                        className={memoryOf && !stopped ? 'max-xl:order-4 max-sm:hidden' : 'max-xl:hidden'}
                        repository={repository}
                        build={runtime ? (source.data?.workflow ?? null) : null}
                        here={onServer}
                        server={server?.name}
                        site={site.name}
                        app={runtime && site.app}
                        domain={site.address}
                        redis={site.redis.offered && site.redis.chosen}
                        database={planned(database)}
                    />
                    {memoryOf && !stopped && (
                        <MemoryCard
                            className="max-xl:order-5"
                            server={memoryOf.name}
                            chosen={database.kind}
                            memory={plannedMemory(site)}
                        />
                    )}
                </>
            )}
        </aside>
    );
}
