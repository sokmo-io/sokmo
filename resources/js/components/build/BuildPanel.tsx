import { Link, router } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { FormAlert } from '@/components/FormAlert';
import { HowThisWorks } from '@/components/PhoneRows';
import { useBranchAnswer, type BranchBuild } from '@/components/SiteRuns';
import { Skeleton } from '@/components/Skeleton';
import { StatusMark } from '@/components/StatusLed';
import { visitToast } from '@/components/Toast';
import { buildChanges, buildSummary, keptDraft, savedDraft } from '@/lib/buildSettings';
import { cn } from '@/lib/cn';
import { plural } from '@/lib/format';
import type { BuildsOn, SiteBuild, SiteDetail } from '@/types/models';

import { BuildCommands } from './BuildCommands';
import { BuildFrontend } from './BuildFrontend';
import { BuildMemory } from './BuildMemory';
import { BuildPlace } from './BuildPlace';
import { BuildSwitch } from './BuildSwitch';
import { BuildWay } from './BuildWay';
import { LastBuilds } from './LastBuilds';

/** How the last build went. It stands under the title of the page. */
export function BuildSummary({ site, build }: { site: SiteDetail; build?: SiteBuild | null }) {
    if (!build) return <Skeleton className="w-52" />;
    const { text, bad, open } = buildSummary(build, site.server_name ?? 'the server');
    return (
        <span className="flex items-start gap-2 text-[13px] leading-5 text-fg-2">
            <span className="grid h-5 place-items-center">
                <StatusMark tone={bad ? 'warn' : build.last.length > 0 && !open ? 'ok' : 'neutral'} />
            </span>
            <span className="min-w-0">
                {text}
                {open && (
                    <>
                        {' '}
                        <Link
                            href={`/deployments/${open}`}
                            className="tap-compact inline! py-2 font-medium text-accent-fg hover:underline"
                        >
                            {bad ? 'See why' : 'Open it'}
                        </Link>
                    </>
                )}
            </span>
        </span>
    );
}

/** Where a site is built, with which commands and how much memory. */
export function BuildPanel({
    site,
    build,
    canManage,
    canDeploy,
    onDirty,
}: {
    site: SiteDetail;
    /** Null while it loads. */
    build?: SiteBuild | null;
    canManage: boolean;
    canDeploy: boolean;
    onDirty: (dirty: boolean) => void;
}) {
    return build ? (
        <Loaded site={site} build={build} canManage={canManage} canDeploy={canDeploy} onDirty={onDirty} />
    ) : (
        <Loading />
    );
}

function Loaded({
    site,
    build,
    canManage,
    canDeploy,
    onDirty,
}: {
    site: SiteDetail;
    build: SiteBuild;
    canManage: boolean;
    canDeploy: boolean;
    onDirty: (dirty: boolean) => void;
}) {
    const here = build.builds_on === 'server';
    const known = build.builds_on !== 'unknown';
    const server = site.server_name ?? 'the server';
    const [asked, setAsked] = useState<BuildsOn>();
    const [asks, setAsks] = useState(false);
    const [draft, setDraft] = useState(() => savedDraft(build));
    const [saving, setSaving] = useState(false);
    const [errors, setErrors] = useState<Record<string, string | undefined>>({});
    const file = useBranchAnswer<BranchBuild>(
        site.branch ? `/sites/${site.id}/branch?${new URLSearchParams({ branch: site.branch })}` : null,
    );
    const changes = buildChanges(build, draft);
    const count = Object.keys(changes).length;
    const dirty = count > 0;
    useEffect(() => {
        onDirty(dirty);
        return () => onDirty(false);
    }, [dirty, onDirty]);
    const [shown, setShown] = useState(build);
    if (build !== shown) {
        setShown(build);
        setDraft(keptDraft(draft, shown, build));
    }

    function save() {
        const toast = visitToast({ loading: 'Saving how it is built…', failed: 'Couldn’t save it. Try again.' });
        router.put(`/sites/${site.id}/build`, changes, {
            preserveScroll: true,
            onStart: () => {
                setSaving(true);
                setErrors({});
                toast.onStart();
            },
            onError: (said) => {
                setErrors(said);
                toast.onError(said);
            },
            onFinish: () => {
                setSaving(false);
                toast.onFinish();
            },
        });
    }

    const locked = !canManage || saving;
    return (
        <>
            {!canManage && canDeploy && (
                <p className="text-[12.5px] text-fg-muted">Only owners and admins can change this.</p>
            )}
            {/* Beside a field that has its own words, they are not said again. */}
            <FormAlert messages={[errors.build, errors.memory_mib]} />
            <div className={cn('grid grid-cols-1 gap-3.5', known && 'xl:grid-cols-[minmax(0,1fr)_340px]')}>
                <div className="flex min-w-0 flex-col gap-3.5">
                    <BuildPlace
                        site={site}
                        build={build}
                        file={file.data}
                        locked={locked}
                        onChange={(place) => {
                            setAsked(place);
                            setAsks(true);
                        }}
                    />
                    <BuildCommands
                        site={site}
                        build={build}
                        draft={draft}
                        onChange={(commands) => setDraft({ ...draft, commands: { ...draft.commands, ...commands } })}
                        errors={errors}
                        locked={locked || !known}
                    />
                </div>
                {known && (
                    <div className="flex min-w-0 flex-col gap-3.5">
                        <BuildWay site={site} build={build} />
                        {here && (
                            <BuildMemory
                                build={build}
                                server={server}
                                value={draft.memory}
                                onChange={(memory) => setDraft({ ...draft, memory })}
                                locked={locked}
                            />
                        )}
                    </div>
                )}
            </div>
            {here && build.frontend && (
                <BuildFrontend
                    frontend={build.frontend}
                    draft={draft.frontend}
                    onChange={(frontend) => setDraft({ ...draft, frontend })}
                    errors={errors}
                    locked={locked}
                />
            )}
            {build.last.length > 0 && <LastBuilds builds={build.last} />}
            {here && (
                <HowThisWorks>
                    <p>
                        A build runs beside your sites with a limit for memory. It cannot reach {server} itself, private
                        networks or the metadata address of a cloud.
                    </p>
                    <p>It can reach the internet, because the packages of an app come from many places.</p>
                    <p>
                        The code comes as a copy from GitHub. That copy has no submodules, no Git LFS files and no files
                        marked with <code className="font-mono text-[0.95em]">export-ignore</code>.
                    </p>
                </HowThisWorks>
            )}
            {dirty && canManage && (
                <div
                    role="region"
                    aria-label="Changes that are not saved"
                    className="php-save sticky bottom-[calc(var(--tabs-height)+8px)] z-20 flex flex-wrap items-center gap-x-4 gap-y-2.5 rounded-lg border border-line-strong bg-overlay px-4 py-3 shadow-popover lg:bottom-4 [@media(max-height:240px)]:static"
                >
                    <p className="min-w-0 flex-[1_1_9rem] text-[12.5px] leading-[18px] text-fg-muted">
                        <b className="font-semibold text-fg">{plural(count, 'change')} not saved</b>
                        <span className="max-sm:hidden"> · for the next build</span>
                    </p>
                    <div className="ml-auto flex items-center gap-2">
                        <Button
                            variant="invisible"
                            disabled={saving}
                            onClick={() => {
                                setDraft(savedDraft(build));
                                setErrors({});
                            }}
                        >
                            Discard
                        </Button>
                        <Button onClick={save} loading={saving} loadingText="Saving">
                            Save
                        </Button>
                    </div>
                </div>
            )}
            {asked && (
                <BuildSwitch
                    site={site}
                    build={build}
                    to={asked}
                    file={file.data}
                    open={asks}
                    onClose={() => setAsks(false)}
                />
            )}
        </>
    );
}

/** As tall as what comes, so that nothing jumps. */
function Loading() {
    return (
        <div role="status" className="grid grid-cols-1 gap-3.5 xl:grid-cols-[minmax(0,1fr)_340px]">
            <span className="sr-only">Loading how it is built</span>
            {['h-[136px]', 'h-[290px]'].map((height) => (
                <Card key={height} className={cn('p-4', height)}>
                    <Skeleton className="w-36" />
                </Card>
            ))}
        </div>
    );
}
