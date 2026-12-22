import { useCallback, useEffect, useRef } from 'react';
import { Link } from '@inertiajs/react';
import { StepIcon } from '@/components/Steps';
import { cn } from '@/lib/cn';
import { useChangedKeys } from '@/hooks/useChanges';
import { useListMotion } from '@/hooks/useListMotion';
import { useNow } from '@/hooks/useNow';
import { formatDuration } from '@/lib/format';
import { canMove } from '@/lib/motion';
import { stepStatusLabel } from '@/lib/status';
import type { DeploymentStep } from '@/types/models';
import { Elapsed } from './Elapsed';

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
    const rail = useRef<HTMLOListElement | null>(null);
    const listMotion = useListMotion<HTMLOListElement>(
        steps.map((step) => step.position),
        deploymentId,
    );
    const listRef = useCallback(
        (element: HTMLOListElement | null) => {
            rail.current = element;
            listMotion(element);
        },
        [listMotion],
    );
    const stepKey = (step: DeploymentStep) => `${deploymentId}:${step.position}`;
    const changed = useChangedKeys(Object.fromEntries(steps.map((step) => [stepKey(step), step.status])));
    const active = steps.findIndex((step) => step.status === 'running');
    const target = active >= 0 ? active : steps.findIndex((step) => step.status === 'failed');
    const opened = useRef(false);
    useEffect(() => {
        const smooth = opened.current && canMove();
        opened.current = true;
        const list = rail.current;
        const item = list?.children[target];
        if (!list || !item || list.contains(document.activeElement)) return;
        const bounds = list.getBoundingClientRect();
        const step = item.getBoundingClientRect();
        if (step.left < bounds.left || step.right > bounds.right)
            list.scrollBy({
                left: step.left - bounds.left - (bounds.width - step.width) / 2,
                behavior: smooth ? 'smooth' : 'instant',
            });
    }, [target]);
    const now = useNow(1000, active >= 0);
    return (
        <ol
            ref={listRef}
            aria-label="Deployment pipeline"
            // Phones: a compact list, one step per row. Wide screens: a horizontal rail.
            className="relative flex flex-col px-3 pt-1 pb-3 lg:flex-row lg:overflow-x-auto"
        >
            {steps.map((step) => {
                const state = step.key === 'rollback' && step.status === 'ok' ? 'rolled-back' : step.status;
                const status = state === 'rolled-back' ? 'rolled back' : stepStatusLabel[state];
                const selectable = hasLog?.(step.position) ?? step.status !== 'pending';
                const timed = step.duration_ms != null && state !== 'skipped' && state !== 'pending';
                const ticking = state === 'running' && step.started_at;
                const content = (
                    <>
                        <span className="relative z-10 grid size-6 shrink-0 place-items-center rounded-full border border-line bg-panel max-lg:size-5">
                            <StepIcon state={state} size={16} />
                        </span>
                        <span className="font-medium whitespace-nowrap lg:mt-1.5">
                            {labels[step.key ?? ''] ?? step.label}
                        </span>
                        <span
                            className={cn(
                                'nums text-[11px] text-fg-muted max-lg:ml-auto',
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
                        'tap-compact flex h-full w-full items-center gap-2.5 rounded-md px-1.5 py-1.5 text-xs focus-visible:outline-offset-[-2px] max-lg:min-h-11! lg:flex-col lg:gap-0 lg:px-1 lg:py-2 lg:text-center',
                        selectable && 'hover:bg-hover',
                    ),
                };
                return (
                    <li
                        key={step.position}
                        data-item={step.position}
                        className={cn(
                            changed.has(stepKey(step)) && 'ui-changed',
                            'ui-flash relative flex-1 rounded-md before:pointer-events-none before:absolute before:bg-line-strong max-lg:before:inset-y-0 max-lg:before:left-[15.5px] max-lg:before:w-px max-lg:first:before:top-1/2 max-lg:last:before:bottom-1/2 lg:min-w-[4.75rem] lg:before:inset-x-0 lg:before:top-5 lg:before:h-px lg:first:before:left-1/2 lg:last:before:right-1/2',
                        )}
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
