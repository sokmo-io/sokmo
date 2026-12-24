import type { ReactNode } from 'react';

import { Check, Minus } from '@/components/icons';
import { StepIcon } from '@/components/Steps';
import { cn } from '@/lib/cn';

/** `todo`: not there yet. `wait`: not there, and it holds something up. */
export type TileState = 'ok' | 'running' | 'todo' | 'wait' | 'failed' | 'plain';

const edge: Record<TileState, string> = {
    ok: 'border-success-line bg-subtle',
    running: 'border-info-line bg-subtle',
    failed: 'border-danger-line bg-danger-muted',
    wait: 'border-attention-line bg-attention-muted',
    todo: 'border-dashed border-line-strong text-fg-muted',
    plain: 'border-line-strong bg-subtle',
};

/** A picture of a thing or a place, with its state as a mark on the corner. */
export function Tile({ state, large, children }: { state: TileState; large?: boolean; children: ReactNode }) {
    return (
        <span
            aria-hidden="true"
            className={cn(
                'relative grid shrink-0 place-items-center border text-fg-2 transition-colors duration-200',
                large ? 'size-[52px] rounded-xl' : 'size-11 rounded-[11px]',
                edge[state],
            )}
        >
            {children}
            {state === 'ok' && (
                <span className="absolute -right-[7px] -bottom-[7px] grid size-5 place-items-center rounded-full border-2 border-panel bg-cell-ok text-on-cell">
                    <Check size={10} strokeWidth={2.25} />
                </span>
            )}
            {(state === 'running' || state === 'failed') && (
                <span className="absolute -right-[7px] -bottom-[7px] grid size-5 place-items-center rounded-full bg-panel">
                    <StepIcon state={state} size={13} />
                </span>
            )}
            {state === 'wait' && (
                <span className="absolute -right-[7px] -bottom-[7px] grid size-5 place-items-center rounded-full border-2 border-panel bg-attention-fg text-panel">
                    <Minus size={10} strokeWidth={2.5} />
                </span>
            )}
        </span>
    );
}
