import { Commit } from '@/components/Commit';
import { Link } from '@inertiajs/react';
import { useState } from 'react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { ExternalLink } from '@/components/icons';
import { SheetRow } from '@/components/Phone';
import { Time } from '@/components/Time';
import { useRoomy } from '@/hooks/useWide';
import { firstLine } from '@/lib/commit';
import { formatNumber } from '@/lib/format';
import type { FailedBuild } from '@/types/models';

const FEW = 3;

const reasons: Record<FailedBuild['reason'], string> = {
    failed: 'Failed',
    timed_out: 'Took too long',
    not_started: 'Could not start',
};

function BuildResult({ build }: { build: FailedBuild }) {
    const { site, live_sha, live_unknown } = build;
    return (
        <>
            <Commit repo={site.repository} sha={build.full_sha ?? build.sha} /> was not deployed.{' '}
            {live_unknown ? (
                'The live release is unknown.'
            ) : live_sha ? (
                <>
                    <Commit repo={site.repository} sha={build.live_full_sha ?? live_sha} /> is still live.
                </>
            ) : (
                'Nothing is live yet.'
            )}
        </>
    );
}

function PhoneBuild({ build }: { build: FailedBuild }) {
    const message = firstLine(build.message) || 'Commit message unavailable';
    return (
        <li>
            <SheetRow
                title={build.site.name}
                end={<span className="font-medium text-danger-fg">{reasons[build.reason]}</span>}
                line={message}
                lineEnd={<Time at={build.failed_at} mode="short" className="nums text-[11.5px]" />}
                about={message}
            >
                <p className="text-[13px] leading-relaxed text-fg-2">
                    {reasons[build.reason]} <Time at={build.failed_at} />. <BuildResult build={build} />
                </p>
                <div className="flex justify-end gap-2">
                    <Button variant="default" href={`/sites/${build.site.id}`}>
                        Open the site
                    </Button>
                    <Button href={build.url} external newTab>
                        Open the build
                    </Button>
                </div>
            </SheetRow>
        </li>
    );
}

/** Builds that never became a deploy. The newest one of each site, until a good one comes after it. */
export function FailedBuilds({ builds }: { builds: FailedBuild[] }) {
    const [all, setAll] = useState(false);
    const roomy = useRoomy();
    const shown = all ? builds : builds.slice(0, FEW);
    return (
        <Card as="section" aria-labelledby="failed-builds-title">
            <CardHeader
                id="failed-builds-title"
                icon="github"
                title={
                    <>
                        Failed on GitHub <span className="nums text-fg-muted">{formatNumber(builds.length)}</span>
                    </>
                }
                description="These builds were not deployed"
            />
            {!roomy ? (
                <ul className="divide-y divide-line-muted border-t border-line">
                    {shown.map((build) => (
                        <PhoneBuild key={build.site.id} build={build} />
                    ))}
                </ul>
            ) : (
                <ul className="flex flex-col px-2 pb-2">
                    {shown.map((build) => (
                        <li
                            key={build.site.id}
                            className="relative flex flex-wrap items-center gap-x-4 gap-y-1.5 rounded-md px-2 py-2.5 [&+&]:before:absolute [&+&]:before:inset-x-2 [&+&]:before:top-0 [&+&]:before:h-px [&+&]:before:bg-line"
                        >
                            <div className="flex min-w-0 flex-[1_1_16rem] flex-col gap-0.5">
                                <p className="text-[12.5px] leading-snug [overflow-wrap:anywhere]">
                                    <Link
                                        href={`/sites/${build.site.id}`}
                                        className="tap-compact font-semibold text-fg hover:text-accent-fg hover:underline"
                                    >
                                        {build.site.name}
                                    </Link>{' '}
                                    <span title={build.message ?? undefined} className="text-fg-2">
                                        {firstLine(build.message) || 'Commit message unavailable'}
                                    </span>
                                </p>
                                <p className="text-[12px] text-fg-muted">
                                    <span className="font-medium text-danger-fg">{reasons[build.reason]}</span>{' '}
                                    <Time at={build.failed_at} />. <BuildResult build={build} />
                                </p>
                            </div>
                            <a
                                href={build.url}
                                target="_blank"
                                rel="noopener noreferrer"
                                className="inline-flex items-center gap-1.5 text-[12px] text-accent-fg hover:underline pointer-coarse:min-h-11"
                            >
                                Open the build
                                <span className="sr-only"> of {build.site.name} (opens in a new tab)</span>
                                <ExternalLink size={14} aria-hidden="true" />
                            </a>
                        </li>
                    ))}
                </ul>
            )}
            {builds.length > FEW && (
                <button
                    type="button"
                    aria-expanded={all}
                    onClick={() => setAll((value) => !value)}
                    className="mx-2 mb-2 inline-flex min-h-8 items-center rounded-md px-2 text-[12px] text-accent-fg hover:underline pointer-coarse:min-h-11"
                >
                    {all ? 'Show fewer' : `Show all ${formatNumber(builds.length)}`}
                </button>
            )}
        </Card>
    );
}
