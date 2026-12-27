import { MemoryCard } from '@/components/database/Memory';
import { WhatSokmoRuns } from '@/components/RepositoryFindings';
import { SitePlan } from '@/components/SitePlan';
import { WorkflowHelp } from '@/components/WorkflowHelp';
import { Context } from '@/layouts/FormLayout';
import { newDatabaseNames } from '@/lib/databaseChoice';
import { memoryWith } from '@/lib/databasePrograms';
import type { NewSite } from './useNewSite';

/** The plan of the site beside its form: where it goes, and what is still missing. */
export function NewSiteAside({ site }: { site: NewSite }) {
    const { stopped, runtime, onServer, server, binary_name, php_version, database } = site;
    const { repository, branch } = site.form.data;
    const { laravelApps, source, project, folder } = site.reading;
    const { memoryOf, memory, installs } = database;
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
                        database={
                            database.chosen && database.kind
                                ? {
                                      kind: database.kind,
                                      name: [
                                          newDatabaseNames[database.kind],
                                          database.program?.version ?? database.version,
                                      ]
                                          .filter(Boolean)
                                          .join(' '),
                                      on:
                                          database.place === 'server' && database.kind !== 'sqlite'
                                              ? database.keeper?.name
                                              : undefined,
                                  }
                                : null
                        }
                    />
                    {memoryOf && !stopped && (
                        <MemoryCard
                            className="max-xl:order-5"
                            server={memoryOf.name}
                            chosen={database.kind}
                            memory={memory ? memoryWith(memory, installs?.kind ?? null) : null}
                        />
                    )}
                </>
            )}
        </aside>
    );
}
