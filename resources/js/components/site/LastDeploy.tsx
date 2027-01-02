import { Commit } from '@/components/Commit';
import { Link } from '@inertiajs/react';

import { StatusPill } from '@/components/Badge';
import { Card, CardHeader } from '@/components/Card';
import { StepsBar } from '@/components/deploy/StepsBar';
import { StepTimeline } from '@/components/deploy/StepTimeline';
import { StepIcon } from '@/components/Steps';
import { Time } from '@/components/Time';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { stepLengths } from '@/lib/deployChanges';
import { formatDuration, plural } from '@/lib/format';
import { byWhom, deploymentLook, stepName } from '@/lib/status';
import type { DeploymentRow, DeploymentStep } from '@/types/models';

/** The steps of a deploy on a phone: those that went well are one line, the others are named. */
function ShortSteps({ steps, deploymentId }: { steps: DeploymentStep[]; deploymentId: string }) {
    const well = steps.filter((step) => step.status === 'ok' && step.key !== 'rollback');
    if (well.length < 2) return <StepTimeline steps={steps} deploymentId={deploymentId} />;
    const next = steps.filter((step) => step.status === 'pending').length;
    const others = steps.filter(
        (step) => !well.includes(step) && step.status !== 'pending' && step.status !== 'skipped',
    );
    const took = well.reduce((sum, step) => sum + (step.duration_ms ?? 0), 0);
    return (
        <>
            <Link
                href={`/deployments/${deploymentId}`}
                className={cn(
                    'focus-inset flex min-h-11 items-center gap-2.5 px-[18px] text-[12.5px] active:bg-hover',
                    others.length > 0 || next > 0 ? '' : 'rounded-b-lg pb-1',
                )}
            >
                <span className="grid size-5 shrink-0 place-items-center">
                    <StepIcon state="ok" size={16} />
                </span>
                <span className="font-medium">{plural(well.length, 'step')} went well</span>
                <span className="nums ml-auto text-[11px] text-fg-muted">{formatDuration(took)}</span>
            </Link>
            {others.length > 0 && <StepTimeline steps={others} deploymentId={deploymentId} />}
            {next > 0 && <p className="px-4 pb-3 pl-[48px] text-[12px] text-fg-muted">{plural(next, 'step')} to go</p>}
        </>
    );
}

/** The steps of a deploy that is over: how long they took, with the longest and a failed one by name. */
function DoneSteps({ steps, deploymentId }: { steps: DeploymentStep[]; deploymentId: string }) {
    const { ran, long, short, shortMs } = stepLengths(steps);
    return (
        <div className="px-4 pt-1 pb-3">
            <StepsBar steps={steps} />
            <ol className="nums mt-2 flex flex-wrap items-center gap-x-5 text-[12.5px] text-fg-muted">
                {long.map((step) => (
                    <li key={step.position}>
                        <Link
                            href={`/deployments/${deploymentId}#step-${step.position}`}
                            title={step.label}
                            className="tap-compact -mx-2 flex min-h-8 items-center gap-2 rounded-md px-2 hover:bg-hover"
                        >
                            {step.status === 'failed' && <StepIcon state="failed" size={14} />}
                            {stepName(step)}
                            {step.status === 'failed' && <span className="text-danger-fg">failed</span>}
                            <span className="text-fg">{formatDuration(step.duration_ms)}</span>
                        </Link>
                    </li>
                ))}
                {short.length > 0 && (
                    <li
                        title={short.map((step) => stepName(step)).join(', ')}
                        className="flex min-h-8 items-center gap-2"
                    >
                        {plural(short.length, 'short step')}
                        <span className="text-fg">{formatDuration(shortMs)}</span>
                    </li>
                )}
                {ran.every((step) => step.status === 'ok' && step.key !== 'rollback') && (
                    <li className="ml-auto flex min-h-8 items-center">{plural(ran.length, 'step')} went well</li>
                )}
            </ol>
        </div>
    );
}

export function LastDeploy({
    deployment,
    steps,
    repo,
}: {
    repo?: string;
    deployment: DeploymentRow;
    steps: DeploymentStep[];
}) {
    const look = deploymentLook(deployment);
    const roomy = useRoomy();
    const has = (status: DeploymentStep['status']) => steps.some((step) => step.status === status);
    const over =
        steps.some((step) => step.duration_ms != null) &&
        !has('running') &&
        !has('unknown') &&
        (has('failed') || !has('pending'));
    return (
        <Card as="section" aria-labelledby="last-deploy-title">
            <CardHeader
                id="last-deploy-title"
                title="Last deploy"
                icon="deploy"
                description={
                    <>
                        <Time at={deployment.created_at} className="text-fg-2" />,{' '}
                        {byWhom(deployment.trigger, deployment.actor)},{' '}
                        <Commit sha={deployment.sha} repo={repo} className="text-[11.5px]" />
                    </>
                }
                actions={<StatusPill tone={look.tone}>{look.label}</StatusPill>}
            />
            {roomy && over ? (
                <DoneSteps steps={steps} deploymentId={deployment.id} />
            ) : roomy ? (
                <StepTimeline steps={steps} deploymentId={deployment.id} />
            ) : (
                <ShortSteps steps={steps} deploymentId={deployment.id} />
            )}
        </Card>
    );
}
