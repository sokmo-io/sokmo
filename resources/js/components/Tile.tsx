import type { ReactNode } from 'react';

import { Icon, type IconSource } from '@/components/Icon';
import { Check, Minus } from '@/components/icons';
import { StepIcon } from '@/components/Steps';
import { cn } from '@/lib/cn';

/*
 * The square around an icon or a logo. There are three, and no page makes another one:
 *   lg  44 px, for the answer of a page
 *   md  36 px, for rows and card heads
 *   sm  28 px, for banners and lists with little room
 */
export const tile = {
    lg: 'grid size-11 shrink-0 place-items-center rounded-tile',
    md: 'grid size-9 shrink-0 place-items-center rounded-lg',
    sm: 'grid size-7 shrink-0 place-items-center rounded-md',
} as const;
export type TileSize = keyof typeof tile;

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
export function StateTile({ state, large, children }: { state: TileState; large?: boolean; children: ReactNode }) {
    return (
        <span
            aria-hidden="true"
            className={cn(
                'relative grid shrink-0 place-items-center border text-fg-2 transition-colors duration-200',
                large ? 'size-[52px] rounded-xl' : 'size-11 rounded-tile',
                edge[state],
            )}
        >
            {children}
            {state === 'ok' && (
                <span className="absolute -right-[7px] -bottom-[7px] grid size-5 place-items-center rounded-full border-2 border-panel bg-cell-ok text-on-cell">
                    <Check size={12} />
                </span>
            )}
            {(state === 'running' || state === 'failed') && (
                <span className="absolute -right-[7px] -bottom-[7px] grid size-5 place-items-center rounded-full bg-panel">
                    <StepIcon state={state} size={14} />
                </span>
            )}
            {state === 'wait' && (
                <span className="absolute -right-[7px] -bottom-[7px] grid size-5 place-items-center rounded-full border-2 border-panel bg-attention-fg text-panel">
                    <Minus size={12} />
                </span>
            )}
        </span>
    );
}

export type IconTone = 'ok' | 'warn' | 'bad' | 'busy' | 'plain';

const inks: Record<IconTone, string> = {
    ok: 'border-success-line bg-success-muted text-success-fg',
    warn: 'border-attention-line bg-attention-muted text-attention-fg',
    bad: 'border-danger-line bg-danger-muted text-danger-fg',
    busy: 'border-info-line bg-info-muted text-info-fg',
    plain: 'border-line-strong bg-subtle text-fg-2',
};

const inside = { lg: 20, md: 18, sm: 16 } as const;

/** The icon before a sentence, in the colour of its state. */
export function IconTile({
    icon,
    tone = 'plain',
    size = 'md',
    className,
}: {
    icon: IconSource;
    tone?: IconTone;
    size?: TileSize;
    className?: string;
}) {
    return (
        <span aria-hidden="true" className={cn(tile[size], 'border', inks[tone], className)}>
            <Icon name={icon} size={inside[size]} />
        </span>
    );
}
