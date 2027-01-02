import { cn } from '@/lib/cn';
import { stepLengths } from '@/lib/deployChanges';
import { formatDuration } from '@/lib/format';
import { stepName } from '@/lib/status';
import type { DeploymentStep } from '@/types/models';

/** How long each step took beside the others. It is as wide as its card, however many steps there are. */
export function StepsBar({ steps }: { steps: DeploymentStep[] }) {
    const { ran, long } = stepLengths(steps);
    return (
        <div aria-hidden="true" className="flex h-[26px] gap-[3px]">
            {ran.map((step) => (
                <i
                    key={step.position}
                    title={`${stepName(step)}, ${formatDuration(step.duration_ms)}`}
                    className={cn(
                        'min-w-[5px] rounded-sm',
                        step.status === 'failed' ? 'bg-cell-bad' : long.includes(step) ? 'bg-cell-ok' : 'bg-cell-quiet',
                    )}
                    style={{ flex: Math.max(step.duration_ms ?? 0, 1) }}
                />
            ))}
        </div>
    );
}
