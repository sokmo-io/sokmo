import { Commit } from '@/components/Commit';
import { Link } from '@inertiajs/react';

import { StatusPill } from '@/components/Badge';
import { Card, CardHeader } from '@/components/Card';
import { StepTimeline } from '@/components/deploy/StepTimeline';
import { StepIcon } from '@/components/Steps';
import { Time } from '@/components/Time';
import { useRoomy } from '@/hooks/useWide';
import { cn } from '@/lib/cn';
import { formatDuration, plural } from '@/lib/format';
import { byWhom, deploymentLook } from '@/lib/status';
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
            {roomy ? (
                <StepTimeline steps={steps} deploymentId={deployment.id} />
            ) : (
                <ShortSteps steps={steps} deploymentId={deployment.id} />
            )}
        </Card>
    );
}
