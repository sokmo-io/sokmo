import { Fragment, useState, type ReactNode } from 'react';

import { PackagesUsed } from '@/components/build/PackagesUsed';
import { Card, CardHeader } from '@/components/Card';
import { Roll } from '@/components/charts';
import { ChevronDown } from '@/components/icons';
import { ReleaseMark, type ReleaseState } from '@/components/Release';
import { StepIcon, type StepState } from '@/components/Steps';
import { cn } from '@/lib/cn';
import { leftOut } from '@/lib/deployChanges';
import { plural } from '@/lib/format';
import { stepName } from '@/lib/status';
import type { DeploymentStep, PackagesOrigin } from '@/types/models';

import { StepTimeline } from './StepTimeline';

/** A release that a deploy touched, and what it is now. */
export interface TouchedRelease {
    sha: ReactNode;
    state: ReleaseState;
    note: string;
    tone: 'ok' | 'bad' | 'warn' | 'info' | 'muted';
}

const noteTone: Record<TouchedRelease['tone'], string> = {
    ok: 'text-success-fg',
    bad: 'text-danger-fg',
    warn: 'text-attention-fg',
    info: 'text-info-fg',
    muted: 'text-fg-muted',
};

/** All steps in one line, for a phone. */
export function stepsInOneLine(steps: DeploymentStep[]): { state: StepState; text: string } {
    const failed = steps.find((step) => step.status === 'failed');
    // Nothing stops after it: the release is live.
    if (failed?.key === 'after_live') return { state: 'failed', text: 'The command after going live failed' };
    if (failed) return { state: 'failed', text: `Stopped at ${stepName(failed)}` };
    const running = steps.find((step) => step.status === 'running');
    if (running) return { state: 'running', text: `Now at ${stepName(running)}` };
    const unknown = steps.find((step) => step.status === 'unknown');
    if (unknown) return { state: 'unknown', text: `${stepName(unknown)}: unknown` };
    if (steps.every((step) => step.status === 'ok' || step.status === 'skipped')) {
        const skipped = steps.filter(leftOut).length;
        if (skipped) return { state: 'ok', text: `${plural(skipped, 'step')} skipped` };
        return { state: 'ok', text: 'Every step is done' };
    }
    return { state: 'pending', text: 'Waiting to start' };
}

function Releases({ releases }: { releases: TouchedRelease[] }) {
    return (
        <span className="flex flex-wrap items-center gap-x-2 gap-y-1 text-[12.5px]">
            <span className="sr-only">Releases: </span>
            {releases.map((release, index) => (
                <Fragment key={index}>
                    {index > 0 && (
                        <span aria-hidden="true" className="text-fg-subtle">
                            →
                        </span>
                    )}
                    <span className="inline-flex items-center gap-1.5 whitespace-nowrap">
                        <ReleaseMark state={release.state} size={14} />
                        <span className="nums font-mono text-fg">{release.sha}</span>
                        <span className={cn('font-medium', noteTone[release.tone])}>{release.note}</span>
                    </span>
                </Fragment>
            ))}
        </span>
    );
}

/**
 * The one track of a deploy: the releases it touched and its steps. On a phone the steps fold into one line,
 * so the log below is near the top.
 */
export function DeploySteps({
    steps,
    releases,
    onSelect,
    hasLog,
    packages,
    unknown = false,
}: {
    /** In order. */
    steps: DeploymentStep[];
    releases: TouchedRelease[];
    onSelect: (position: number) => void;
    hasLog: (position: number) => boolean;
    packages?: PackagesOrigin[];
    /** Nobody knows what the deploy does, so nothing here says that it starts. */
    unknown?: boolean;
}) {
    const [open, setOpen] = useState(false);
    const done = steps.filter((step) => step.status === 'ok').length;
    const known = stepsInOneLine(steps);
    const line = unknown && known.state === 'pending' ? { state: 'unknown' as const, text: 'Unknown' } : known;
    return (
        <Card as="section" aria-labelledby="steps-title">
            <CardHeader
                id="steps-title"
                title="Steps"
                icon="logs"
                description={releases.length > 0 && <Releases releases={releases} />}
                actions={
                    steps.length > 0 && (
                        <span className="nums text-fg-muted">
                            <Roll value={done} text={String(done)} /> of {steps.length} done
                        </span>
                    )
                }
            />
            {steps.length > 0 ? (
                <>
                    <button
                        type="button"
                        aria-expanded={open}
                        aria-controls="deploy-steps"
                        onClick={() => setOpen((value) => !value)}
                        className="flex min-h-11 w-full items-center gap-2.5 rounded-b-lg px-4 pb-1 text-left text-[12.5px] font-medium hover:bg-hover lg:hidden"
                    >
                        <StepIcon state={line.state} size={16} />
                        <span className="min-w-0 flex-1 [overflow-wrap:anywhere]">{line.text}</span>
                        <ChevronDown
                            size={16}
                            aria-hidden="true"
                            className={cn('shrink-0 text-fg-muted', open && 'rotate-180')}
                        />
                    </button>
                    <div id="deploy-steps" className={cn(!open && 'max-lg:hidden')}>
                        <StepTimeline steps={steps} onSelect={onSelect} hasLog={hasLog} />
                    </div>
                </>
            ) : (
                <p className="mx-4 mb-4 rounded-md border border-dashed border-line-strong/70 px-3 py-3 text-[12px] text-fg-subtle">
                    {unknown ? 'Unknown' : 'Waiting in the queue. The steps appear as soon as the deploy starts.'}
                </p>
            )}
            <PackagesUsed packages={packages} />
        </Card>
    );
}
