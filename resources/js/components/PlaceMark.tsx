import type { ReactNode } from 'react';

import { cn } from '@/lib/cn';
import type { Tone } from '@/lib/status';

import { StatusMark } from './StatusLed';

/** The tile of a place with a problem has its colour. A healthy one stays quiet. */
const tile: Partial<Record<Tone, string>> = {
    bad: 'border-danger-line bg-danger-muted',
    warn: 'border-attention-line bg-attention-muted',
};

/** What a site or a server looks like, with its state as a shape on the corner. */
export function PlaceMark({ tone, small, children }: { tone: Tone; small?: boolean; children: ReactNode }) {
    return (
        <span
            className={cn(
                'relative grid shrink-0 place-items-center border',
                small ? 'size-7 rounded-md' : 'size-9 rounded-lg',
                tile[tone] ?? 'border-line bg-subtle',
            )}
        >
            {children}
            <span
                className={cn(
                    'absolute grid place-items-center rounded-full',
                    small ? '-right-1 -bottom-1 size-3 bg-overlay' : '-right-[5px] -bottom-[5px] size-[15px] bg-panel',
                )}
            >
                <StatusMark tone={tone} size={small ? 8 : 10} pulse={small ? false : undefined} />
            </span>
        </span>
    );
}
