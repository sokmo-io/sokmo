import { Commit, withCommits } from '@/components/Commit';
import { tile } from '@/components/Tile';
import { useState, type ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { CircleCheck, CircleX, Release, Stop, Warning } from '@/components/icons';
import { PartMark } from '@/components/icons/Chips';
import { GuideLink } from '@/components/GuideLink';
import { StepButton } from '@/components/SiteStoryBanner';
import { formatMib } from '@/lib/build';
import { buildReason, buildRepair, type Repair } from '@/lib/buildStory';
import { buildEnded } from '@/lib/buildTrack';
import { cn } from '@/lib/cn';
import { formatList, shortSha } from '@/lib/format';
import { siteTabHref } from '@/lib/siteParts';
import { isFine, siteState, unknownError, type DeployStory, type StoryStep } from '@/lib/siteStory';
import type { DeploymentBuild, DeploymentCause, DeploymentDetail, DeploymentStep, SiteDetail } from '@/types/models';

import { startBuild, type BuildWish } from './startBuild';

const headings: Partial<Record<StoryStep['kind'], string>> = {
    'log-line': 'Look at the error, then push again',
    environment: 'Add the missing key',
    extensions: 'Add what is missing',
    redeploy: 'Deploy it again',
    server: 'Look at the server first',
    'host-key': 'Look at the server first',
};

function heading(step: StoryStep | null, cause?: DeploymentCause | null) {
    if (step?.kind === 'log-line' && cause?.error_line === null) return 'Check the failed step';
    return step && headings[step.kind];
}

/** Why the deploy after a good build failed. */
function deployReason({
    failed,
    deployment,
    site,
    cause,
    story,
}: {
    failed?: string;
    deployment: DeploymentDetail;
    site: SiteDetail;
    cause?: DeploymentCause | null;
    story: DeployStory;
}) {
    if (failed === 'try_release' && deployment.cause !== 'server')
        return `The new release was tried beside it, and ${site.health_path ?? 'its health page'} gave no good answer.`;
    if (failed === 'migrate') return cause?.migration_failure ?? unknownMigrateFailure(site);
    if (failed === 'before_live')
        return `Your command before going live failed.${cause?.migrated ? ' The database was migrated already.' : ''}`;
    return story.facts[0];
}

/** The step of a PHP app has more commands than the migrations. */
const unknownMigrateFailure = ({ runtime }: SiteDetail) =>
    runtime === 'php' ? 'The step with the migrations did not end well.' : 'A migration of the new release failed.';

/** A deploy that no visitor saw: what is live, why this one is not, and the one thing to do. */
export function BuildStory({
    build,
    deployment,
    site,
    steps,
    story,
    cause,
    newest,
    canDeploy,
    canManage,
    onRedeploy,
    onLogLine,
}: {
    build: DeploymentBuild;
    deployment: DeploymentDetail;
    site: SiteDetail;
    steps: DeploymentStep[];
    /** What today's deploy page says about it. */
    story: DeployStory;
    cause?: DeploymentCause | null;
    newest: boolean;
    canDeploy: boolean;
    canManage: boolean;
    onRedeploy: () => void;
    onLogLine: (line: number) => void;
}) {
    const ended = buildEnded(build);
    const fine = isFine(site);
    const down = site.status === 'down';
    const failed = steps.find(({ status }) => status === 'failed')?.key;
    const reason = ended ? buildReason(build) : deployReason({ failed, deployment, site, cause, story });
    const linked = (text: string) =>
        withCommits(
            text,
            site.repository,
            deployment.full_sha,
            site.release_sha,
            site.running_sha,
            deployment.previous_sha,
        );
    const stopped = build.state === 'stopped';
    return (
        <Card as="section" aria-labelledby="story-title">
            <div className="flex items-start gap-3.5 px-4 py-3.5 sm:items-center">
                <span
                    aria-hidden="true"
                    className={cn(
                        tile.md,
                        fine
                            ? 'bg-success-muted text-success-fg'
                            : down
                              ? 'bg-danger-muted text-danger-fg'
                              : 'bg-raised text-fg-2',
                    )}
                >
                    {fine ? <CircleCheck size={18} /> : <Warning size={18} />}
                </span>
                <div className="min-w-0">
                    <h2 id="story-title" className="text-answer text-pretty text-fg">
                        {fine && newest ? (
                            <>
                                The site is still live on <Commit sha={site.release_sha ?? ''} repo={site.repository} />
                                .
                            </>
                        ) : (
                            linked(siteState(site))
                        )}
                    </h2>
                    <p className="mt-0.5 flex items-start gap-1.5 text-[12.5px] leading-[18px] text-fg-2">
                        {stopped ? (
                            <Stop size={14} aria-hidden="true" className="mt-0.5 shrink-0 text-fg-muted" />
                        ) : (
                            <CircleX size={14} aria-hidden="true" className="mt-0.5 shrink-0 text-danger-fg" />
                        )}
                        <span className="min-w-0 text-pretty [overflow-wrap:anywhere]">{linked(reason)}</span>
                    </p>
                </div>
            </div>
            {!newest ? (
                <p className="border-t border-line-muted px-4 py-3 text-[12.5px] leading-[18px] text-fg-muted">
                    A newer deploy came after this one.
                </p>
            ) : ended && build.another_server ? (
                <p className="border-t border-line-muted px-4 py-3 text-meta text-fg-muted">
                    This build ran on a previous server. Check the log for details.
                </p>
            ) : ended ? (
                <BuildRepair
                    build={build}
                    deployment={deployment}
                    site={site}
                    cause={cause}
                    story={story}
                    repair={buildRepair({ build, sha: deployment.sha, site, canDeploy, canManage })}
                    onLogLine={onLogLine}
                />
            ) : (
                <Block
                    title={heading(story.step, cause)}
                    text={
                        <>
                            {linked(story.facts.slice(1).join(' '))}{' '}
                            {(failed === 'try_release' || failed === 'migrate') &&
                                'Migrations of this deploy that ran already stay.'}
                        </>
                    }
                    said={story.said}
                    help={<GuideLink to={story.guide} className="mt-1.5" />}
                    actions={
                        <>
                            {canDeploy && ![story.step, ...story.more].some((step) => step?.kind === 'redeploy') && (
                                <Button variant="default" onClick={onRedeploy}>
                                    Try again
                                </Button>
                            )}
                            {story.more.map((step) => (
                                <StepButton
                                    key={step.kind}
                                    step={step}
                                    size="md"
                                    variant="default"
                                    siteId={site.id}
                                    actions={{ onRedeploy, onLogLine }}
                                />
                            ))}
                            {story.step && (
                                <StepButton
                                    step={story.step}
                                    size="md"
                                    variant="primary"
                                    siteId={site.id}
                                    actions={{ onRedeploy, onLogLine }}
                                />
                            )}
                        </>
                    }
                />
            )}
        </Card>
    );
}

function buildActions(story: DeployStory) {
    return [story.step, ...story.more].filter(
        (step): step is StoryStep => step?.kind === 'log-line' || step?.kind === 'extensions',
    );
}

function BuildRepair({
    build,
    deployment,
    site,
    cause,
    story,
    repair,
    onLogLine,
}: {
    build: DeploymentBuild;
    deployment: DeploymentDetail;
    site: SiteDetail;
    cause?: DeploymentCause | null;
    story: DeployStory;
    repair: Repair;
    onLogLine: (line: number) => void;
}) {
    const [busy, setBusy] = useState<'main' | 'again' | null>(null);
    function start(which: 'main' | 'again', wish: BuildWish) {
        if (busy) return;
        setBusy(which);
        startBuild(deployment.id, wish, () => setBusy(null));
    }
    const { does, again } = repair;
    // A sentence that only points to the log explains nothing when no line of it is known.
    const said = story.said?.endsWith('The log says why.') ? null : story.said;
    const linked = (text: string) => withCommits(text, site.repository, deployment.full_sha);
    const unknown = does?.kind === 'log' && cause?.error_line === null && !said;
    return (
        <Block
            title={unknown ? 'Check the failed step' : linked(repair.title)}
            text={unknown ? unknownError : linked(repair.text)}
            said={cause?.error_line === null ? said : null}
            picture={pictureOf(build, deployment.sha, site.server_name)}
            actions={
                (does || again) && (
                    <>
                        {again && (
                            <Button
                                variant="default"
                                loading={busy === 'again'}
                                disabled={busy !== null}
                                onClick={() => start('again', {})}
                            >
                                Build again
                            </Button>
                        )}
                        {does?.kind === 'log' &&
                            buildActions(story).map((step) => (
                                <StepButton
                                    key={step.kind}
                                    step={step}
                                    size="md"
                                    variant={step === story.step ? 'primary' : 'default'}
                                    siteId={site.id}
                                    actions={{ onLogLine }}
                                />
                            ))}
                        {does?.kind === 'settings' && (
                            <Button variant="primary" href={siteTabHref(site.id, does.tab)}>
                                {does.label}
                            </Button>
                        )}
                        {does?.kind === 'build' && (
                            <Button
                                variant="primary"
                                icon="rocket"
                                loading={busy === 'main'}
                                loadingText={does.loading}
                                disabled={busy !== null}
                                onClick={() => start('main', does.body)}
                            >
                                {does.label}
                            </Button>
                        )}
                    </>
                )
            }
        />
    );
}

function Block({
    title,
    text,
    said,
    help,
    picture,
    actions,
}: {
    title?: ReactNode;
    text: ReactNode;
    /** The app's own words. */
    said?: string | null;
    help?: ReactNode;
    picture?: ReactNode;
    actions?: ReactNode;
}) {
    return (
        <div className="grid gap-x-10 gap-y-4 border-t border-line-muted p-4 lg:grid-cols-[minmax(0,1fr)_auto]">
            <div className="min-w-0 max-lg:order-2">
                {title && (
                    <h3 className="text-[13px] leading-5 font-medium [overflow-wrap:anywhere] text-fg">{title}</h3>
                )}
                <p className="mt-[3px] max-w-[62ch] text-[12.5px] leading-[18px] text-pretty [overflow-wrap:anywhere] text-fg-muted">
                    {text}
                </p>
                {said && (
                    <p className="mt-1.5 font-mono text-[12px] leading-[18px] [overflow-wrap:anywhere] text-fg">
                        {said}
                    </p>
                )}
                {help}
            </div>
            {picture}
            {actions && (
                <div
                    className={cn(
                        'action-bar flex items-center justify-end gap-2 max-lg:order-3 max-[359px]:flex-col-reverse max-[359px]:items-stretch',
                        Boolean(picture) && 'lg:col-span-full',
                    )}
                >
                    {actions}
                </div>
            )}
        </div>
    );
}

/** The one thing that was too small, or that is not there. */
function pictureOf(build: DeploymentBuild, sha: string, server = 'the server'): ReactNode {
    const { offer, problem, memory_mib } = build;
    if (offer?.kind === 'memory') {
        const now = (memory_mib / offer.memory_mib) * 100;
        const disk = ((offer.from_disk_mib ?? 0) / offer.memory_mib) * 100;
        return (
            <Bars>
                <Bar label="Now" value={formatMib(memory_mib)}>
                    <i className="rounded-l-full bg-cell-bad" style={{ width: `${now}%` }} />
                    <Limit at={now} />
                </Bar>
                <Bar label="After" value={formatMib(offer.memory_mib)}>
                    <i
                        className={cn('bg-cell-info', disk > 0 ? 'rounded-l-full' : 'rounded-full')}
                        style={{ width: `${100 - disk}%` }}
                    />
                    {disk > 0 && <i className="from-disk rounded-r-full" style={{ width: `${disk}%` }} />}
                </Bar>
                {disk > 0 && (
                    <p className="flex flex-wrap gap-x-5 text-[12px] leading-4 text-fg-muted">
                        <span className="flex items-center gap-2">
                            <i aria-hidden="true" className="size-2.5 rounded-[3px] bg-cell-info" />
                            Memory
                        </span>
                        <span className="flex items-center gap-2">
                            <i aria-hidden="true" className="from-disk size-2.5 rounded-[3px]" />
                            From the disk
                        </span>
                    </p>
                )}
            </Bars>
        );
    }
    if (problem?.code === 'server_memory' && problem.needed_mib && problem.free_mib !== null) {
        const most = Math.max(problem.needed_mib, problem.free_mib);
        return (
            <Bars>
                <Bar label={`Free on ${server}`} value={formatMib(problem.free_mib)}>
                    <i className="rounded-full bg-cell-bad" style={{ width: `${(problem.free_mib / most) * 100}%` }} />
                </Bar>
                <Bar label="Needed for a build" value={formatMib(problem.needed_mib)}>
                    <i
                        className="rounded-full bg-cell-info"
                        style={{ width: `${(problem.needed_mib / most) * 100}%` }}
                    />
                </Bar>
            </Bars>
        );
    }
    if (problem?.code === 'extension' && problem.missing.length > 0) {
        return (
            <div className="grid grid-cols-[minmax(0,1fr)_64px_minmax(0,1fr)] max-lg:order-1 lg:w-[360px]">
                <Part mark={<Release size={20} />} name={shortSha(sha)} note="the new code" />
                <span className="relative grid place-items-center">
                    <i
                        aria-hidden="true"
                        className="absolute inset-x-0 top-[calc(50%-1px)] border-t-2 border-dashed border-line-strong"
                    />
                    <span className="relative -top-3 text-[12px] leading-4 text-fg-muted">needs</span>
                </span>
                <Part mark={<PartMark part="php" size={24} />} name={formatList(problem.missing)} note="missing" open />
            </div>
        );
    }
    return null;
}

function Part({ mark, name, note, open = false }: { mark: ReactNode; name: string; note: string; open?: boolean }) {
    return (
        <div
            className={cn(
                'flex min-w-0 flex-col items-center justify-center rounded-xl border px-2 pt-3.5 pb-3 text-center',
                open ? 'border-dashed border-danger-line' : 'border-line-strong bg-raised',
            )}
        >
            <span aria-hidden="true" className="grid h-7 place-items-center text-fg-2">
                {mark}
            </span>
            <span className="mt-1 max-w-full font-mono text-[12.5px] leading-5 font-medium [overflow-wrap:anywhere] text-fg">
                {name}
            </span>
            <span className={cn('text-[12px] leading-4', open ? 'text-danger-fg' : 'text-fg-muted')}>{note}</span>
        </div>
    );
}

const Bars = ({ children }: { children: ReactNode }) => (
    <div className="grid content-center gap-3 max-lg:order-1 lg:w-[380px]">{children}</div>
);

function Bar({ label, value, children }: { label: string; value: string; children: ReactNode }) {
    return (
        <div className="grid grid-cols-[minmax(0,1fr)_auto] gap-x-3 gap-y-[5px] text-[12.5px] leading-[18px]">
            <span className="[overflow-wrap:anywhere] text-fg-muted">{label}</span>
            <span className="nums self-end font-medium text-fg">{value}</span>
            <span
                aria-hidden="true"
                className="relative col-span-full flex h-2.5 gap-0.5 rounded-full bg-line [&>i]:block [&>i]:h-full"
            >
                {children}
            </span>
        </div>
    );
}

const Limit = ({ at }: { at: number }) => (
    <u className="absolute -top-[3px] h-4 w-[3px] -translate-x-1/2 rounded-[2px] bg-fg" style={{ left: `${at}%` }} />
);
