import type { AnswerChange } from '@/lib/change';
import { cn } from '@/lib/cn';

import { Icon } from './Icon';
import { ArrowDown, ArrowUp, Minus } from './icons';

const arrow = { up: ArrowUp, down: ArrowDown, same: Minus };

/**
 * How a figure moved. It always stands at the top right of its card, as the `actions` of a CardHeader. Its words say
 * better or worse and against what; it has a colour only when somebody should look.
 */
export function Change({ change }: { change: AnswerChange | null }) {
    if (!change) return null;
    return (
        <p
            className={cn(
                'flex items-center gap-1.5 text-[12px] leading-4',
                change.look ? 'font-medium text-attention-fg' : 'text-fg-2',
            )}
        >
            <Icon name={arrow[change.way]} size={12} />
            {change.words}
        </p>
    );
}
