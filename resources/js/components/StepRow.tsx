import type { ReactNode } from 'react';

import { Icon, type IconSource } from '@/components/Icon';
import { StepIcon, type StepState } from '@/components/Steps';
import { tile } from '@/components/Tile';
import { cn } from '@/lib/cn';

/** One step of what Sokmo does or will do, in an `<ol>`. A line leads to the next one. */
export function StepRow({
    icon,
    title,
    state,
    last = false,
    children,
}: {
    icon: IconSource;
    title: string;
    /** Only while it runs. */
    state?: StepState;
    last?: boolean;
    children: ReactNode;
}) {
    return (
        <li className={cn('relative flex gap-3', !last && 'pb-5')} aria-current={state === 'running' || undefined}>
            {!last && <i aria-hidden="true" className="absolute top-9 bottom-0 left-[17.5px] border-l border-line" />}
            <span
                aria-hidden="true"
                className={cn(tile.md, 'border border-line bg-raised text-fg-2', state === 'pending' && 'opacity-60')}
            >
                {state && state !== 'pending' ? <StepIcon state={state} size={16} /> : <Icon name={icon} size={18} />}
            </span>
            <div className="min-w-0">
                <h3 className="text-[13px] leading-[18px] font-medium text-fg">{title}</h3>
                <p className="text-[12.5px] leading-[18px] text-pretty text-fg-muted">{children}</p>
            </div>
        </li>
    );
}
