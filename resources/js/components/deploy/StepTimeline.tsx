import { useEffect, useRef } from 'react';
import { Link } from '@inertiajs/react';
import { StepIcon } from '@/components/Steps';
import { cn } from '@/lib/cn';
import { formatDuration } from '@/lib/format';
import { stepStatusLabel } from '@/lib/status';
import type { DeploymentStep } from '@/types/models';
import { Elapsed, useNow } from './Elapsed';

const labels: Record<string, string> = {
    download: 'Download',
    link_shared: 'Link',
    migrate: 'Migrate',
    switch: 'Switch',
    restart: 'Restart',
    schedule_interrupt: 'Scheduler',
    health_check: 'Health check',
    rollback: 'Rollback',
};

interface TimelineProps {
    steps: DeploymentStep[];
    deploymentId?: string;
    onSelect?: (position: number) => void;
    hasLog?: (position: number) => boolean;
}

export function StepTimeline({ steps, deploymentId, onSelect, hasLog }: TimelineProps) {
    const rail = useRef<HTMLOListElement>(null);
    const active = steps.findIndex((step) => step.status === 'running');
    const target = active >= 0 ? active : steps.findIndex((step) => step.status === 'failed');
    useEffect(() => {
        const list = rail.current;
        const item = list?.children[target];
        if (!list || !item || list.contains(document.activeElement)) return;
        const bounds = list.getBoundingClientRect();
        const step = item.getBoundingClientRect();
        if (step.left < bounds.left || step.right > bounds.right)
            list.scrollLeft += step.left - bounds.left - (bounds.width - step.width) / 2;
    }, [target]);
    const now = useNow(1000, active >= 0);
    return (
        <ol
            ref={rail}
            aria-label="Deployment pipeline"
            className="grid grid-cols-3 sm:grid-cols-4 lg:flex lg:overflow-x-auto px-3 pt-1 pb-3"
        >
            {steps.map((step) => {
                const state = step.key === 'rollback' && step.status === 'ok' ? 'rolled-back' : step.status;
                const status = state === 'rolled-back' ? 'rolled back' : stepStatusLabel[state];
                const selectable = hasLog?.(step.position) ?? step.status !== 'pending';
                const timed = step.duration_ms != null && state !== 'skipped' && state !== 'pending';
                const ticking = state === 'running' && step.started_at;
                const content = (
                    <>
                        <span className="relative z-10 grid size-6 place-items-center rounded-full border border-line bg-panel">
                            <StepIcon state={state} size={16} />
                        </span>
                        <span className="mt-1.5 font-medium">{labels[step.key ?? ''] ?? step.label}</span>
                        <span
                            className={cn(
                                'nums text-[11px] text-fg-muted',
                                state === 'failed' && 'font-medium text-danger-fg',
                                state === 'running' && 'text-info-fg',
                            )}
                        >
                            {ticking ? (
                                <Elapsed since={Date.parse(ticking)} now={now} />
                            ) : timed ? (
                                formatDuration(step.duration_ms)
                            ) : (
                                status
                            )}
                            {timed && state === 'failed' && ' · failed'}
                            {(ticking || (timed && state !== 'failed')) && <span className="sr-only"> {status}</span>}
                        </span>
                    </>
                );
                const props = {
                    title: [step.label, status, step.command].filter(Boolean).join(' · '),
                    className: cn(
                        'flex h-full w-full flex-col items-center rounded-md px-1 py-2 text-center text-xs focus-visible:outline-offset-[-2px]',
                        selectable && 'hover:bg-hover',
                    ),
                };
                return (
                    <li
                        key={step.position}
                        className="relative lg:min-w-[4.75rem] max-lg:before:hidden flex-1 before:pointer-events-none before:absolute before:inset-x-0 before:top-5 before:h-px before:bg-line-strong first:before:left-1/2 last:before:right-1/2"
                    >
                        {!selectable ? (
                            <span {...props}>{content}</span>
                        ) : deploymentId ? (
                            <Link {...props} href={`/deployments/${deploymentId}#step-${step.position}`}>
                                {content}
                            </Link>
                        ) : (
                            <button type="button" {...props} onClick={() => onSelect?.(step.position)}>
                                {content}
                            </button>
                        )}
                    </li>
                );
            })}
        </ol>
    );
}
