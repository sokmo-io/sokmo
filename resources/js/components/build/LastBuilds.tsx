import { Link } from '@inertiajs/react';

import { Card, CardHeader, CardBody } from '@/components/Card';
import { StatusMark } from '@/components/StatusLed';
import { useRoomy } from '@/hooks/useWide';
import { formatMib } from '@/lib/build';
import { buildParts } from '@/lib/buildSettings';
import { cn } from '@/lib/cn';
import { formatDateTime, formatDuration, shortSha, timeAgo } from '@/lib/format';
import type { LastBuild } from '@/types/models';

import { PackagesUsed } from './PackagesUsed';

const said: Record<LastBuild['state'], string> = {
    waiting: 'waits for its turn',
    running: 'is on its way',
    built: 'finished',
    failed: 'failed',
    stopped: 'was stopped',
    unknown: 'Unknown',
};

/** Up to ten builds in time, the newest on the right. Each one opens its deploy. */
export function LastBuilds({ builds }: { builds: LastBuild[] }) {
    const roomy = useRoomy();
    const shown = [...builds].reverse();
    const parts = shown.map(buildParts);
    const longest = Math.max(1, ...parts.map(({ packages, other }) => packages + other));
    const last = builds.find(({ state, total_ms }) => state === 'built' && total_ms !== null);
    const share = (ms: number) => `${(ms / longest) * 100}%`;
    return (
        <Card as="section" aria-labelledby="last-builds-title">
            <CardHeader id="last-builds-title" title="Last builds" icon="clock" />
            <CardBody className="grid gap-x-8 gap-y-4 sm:grid-cols-[170px_minmax(0,1fr)]">
                <div className="flex flex-col justify-between gap-3">
                    {last ? (
                        <p>
                            <b className="nums block text-[24px] leading-[30px] font-semibold tracking-[-0.02em] text-fg">
                                {formatDuration(last.total_ms)}
                            </b>
                            <span className="nums block text-[12.5px] leading-[18px] text-fg-muted">
                                {timeAgo(last.at)}
                                {last.peak_mib !== null && `, with ${formatMib(last.peak_mib)}`}
                            </span>
                        </p>
                    ) : (
                        <p className="text-[12.5px] leading-[18px] text-fg-muted">None of them finished yet.</p>
                    )}
                    <p className="flex flex-wrap gap-x-4 gap-y-1 text-[12px] leading-4 text-fg-muted max-sm:hidden">
                        <Legend />
                    </p>
                </div>
                <ol className="flex min-w-0">
                    {shown.map((build, index) => {
                        const { deployment_id, sha, state, at, total_ms } = build;
                        const time = total_ms === null ? '' : formatDuration(total_ms);
                        const words = [`${shortSha(sha)} ${said[state]}`, time && `after ${time}`]
                            .filter(Boolean)
                            .join(' ');
                        const content = (
                            <>
                                <span className="sr-only">{words}</span>
                                <Bar
                                    {...parts[index]}
                                    share={share}
                                    state={state}
                                    newest={index === shown.length - 1}
                                />
                                <span
                                    aria-hidden="true"
                                    className="nums mt-1.5 truncate text-center font-mono text-[11px] leading-4 text-fg-muted group-hover:text-fg max-xl:hidden"
                                >
                                    {shortSha(sha)}
                                </span>
                            </>
                        );
                        const frame = 'group flex min-w-0 flex-1 flex-col rounded-md';
                        return (
                            <li key={deployment_id} className="flex min-w-0 flex-1">
                                {/* On a phone ten of them are too narrow for a finger. The page Deployments has them all. */}
                                {roomy ? (
                                    <Link
                                        href={`/deployments/${deployment_id}`}
                                        title={`${words}, ${formatDateTime(at)}`}
                                        className={cn('tap-compact', frame)}
                                    >
                                        {content}
                                    </Link>
                                ) : (
                                    <span className={frame}>{content}</span>
                                )}
                            </li>
                        );
                    })}
                </ol>
                <p className="flex flex-wrap gap-x-4 gap-y-1 text-[12px] leading-4 text-fg-muted sm:hidden">
                    <Legend />
                </p>
            </CardBody>
            <PackagesUsed packages={last?.packages} />
        </Card>
    );
}

function Bar({
    packages,
    other,
    share,
    state,
    newest,
}: ReturnType<typeof buildParts> & { share: (ms: number) => string; state: LastBuild['state']; newest: boolean }) {
    const part = cn(
        'mx-auto min-h-px w-[calc(100%-6px)] max-w-11 rounded-[3px] transition-opacity duration-[120ms] group-hover:opacity-100',
        !newest && 'opacity-50',
    );
    return (
        <span aria-hidden="true" className="flex h-[88px] flex-col justify-end gap-0.5 border-b border-line-strong">
            {state === 'built' ? (
                <>
                    <i className={cn(part, 'bg-info-emphasis')} style={{ height: share(packages) }} />
                    <i className={cn(part, 'bg-fg-subtle')} style={{ height: share(other) }} />
                </>
            ) : (
                <span className="grid place-items-center pb-2">
                    <StatusMark
                        tone={
                            state === 'failed' ? 'bad' : state === 'running' || state === 'waiting' ? 'info' : 'neutral'
                        }
                    />
                </span>
            )}
        </span>
    );
}

function Legend() {
    return (
        <>
            {[
                ['Packages', 'bg-info-emphasis'],
                ['Code and app', 'bg-fg-subtle'],
            ].map(([name, fill]) => (
                <span key={name} className="inline-flex items-center gap-1.5">
                    <i aria-hidden="true" className={cn('size-2.5 rounded-[3px]', fill)} />
                    {name}
                </span>
            ))}
        </>
    );
}
