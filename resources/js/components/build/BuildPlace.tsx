import { Commit } from '@/components/Commit';
import { Card, CardBody, CardHeader } from '@/components/Card';
import { GitHub, Info } from '@/components/icons';
import { BuildOfBranch, type BranchBuild } from '@/components/SiteRuns';
import { StatusMark } from '@/components/StatusLed';
import { placeAdvice } from '@/lib/buildSettings';
import { cn } from '@/lib/cn';
import { firstLine } from '@/lib/commit';
import type { BuildsOn, SiteBuild, SiteDetail } from '@/types/models';

import { BuildPlaces } from './BuildPlaces';

const note = 'flex items-start gap-2.5 border-t border-line px-4 py-3 text-[12.5px] leading-[18px] text-fg-muted';

/** The choice between this server and GitHub Actions, and what speaks against one of them. */
export function BuildPlace({
    site,
    build,
    file,
    locked,
    onChange,
}: {
    site: SiteDetail;
    build: SiteBuild;
    /** What GitHub says about the branch. Missing without an answer. */
    file?: BranchBuild | null;
    locked: boolean;
    onChange: (place: BuildsOn) => void;
}) {
    const here = build.builds_on === 'server';
    const { refused, said, suggested } = placeAdvice(build, file?.server_build);
    return (
        <Card as="section" aria-labelledby="build-place-title">
            <CardHeader id="build-place-title" title="Where it is built" icon="rocket" />
            <CardBody>
                {build.builds_on === 'unknown' && (
                    <p className="mb-3 text-[13px] text-attention-fg">
                        Unknown. Update Sokmo or choose where to build this site.
                    </p>
                )}
                <BuildPlaces
                    value={build.builds_on}
                    onChange={onChange}
                    suggested={suggested}
                    refused={refused}
                    hasFile={file?.workflow === true}
                    locked={locked}
                    labelledBy="build-place-title"
                    describedBy={said ? 'build-refusal' : undefined}
                />
            </CardBody>
            {said && (
                <p id="build-refusal" className={cn(note, here && 'text-fg-2')}>
                    {here || !refused ? (
                        <span className="grid h-[18px] w-4 shrink-0 place-items-center">
                            <StatusMark tone="warn" />
                        </span>
                    ) : (
                        <Info size={16} aria-hidden="true" className="mt-px shrink-0" />
                    )}
                    <span className="min-w-0 text-pretty [overflow-wrap:anywhere]">{said}</span>
                </p>
            )}
            {build.builds_on === 'github' && file && !file.builds_branch && (
                <div className="border-t border-line p-4 text-[12.5px]">
                    <BuildOfBranch site={site} branch={site.branch ?? ''} build={file} />
                </div>
            )}
            <WaitingPush repo={site.repository} build={build} />
        </Card>
    );
}

function WaitingPush({ build, repo }: { repo?: string; build: SiteBuild }) {
    const push = build.waiting_push;
    if (!push) return null;
    return (
        <div className={note}>
            <GitHub size={16} aria-hidden="true" className="mt-px shrink-0" />
            <p className="max-w-xl min-w-0 flex-1">
                <span title={push.message} className="line-clamp-2 [overflow-wrap:anywhere] text-fg-2">
                    {firstLine(push.message)}
                </span>
                <span className="block text-pretty">
                    <Commit sha={push.sha} repo={repo} />{' '}
                    {push.unsure_since
                        ? 'waits. Sokmo asks GitHub which commit is the newest before it builds.'
                        : build.builds_on === 'unknown'
                          ? 'waits until you choose where to build this site.'
                          : 'is next. It builds when the build that runs now has ended.'}
                </span>
            </p>
        </div>
    );
}
