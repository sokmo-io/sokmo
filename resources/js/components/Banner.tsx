import type { ReactNode } from 'react';

import { cn } from '@/lib/cn';

import { Icon } from './Icon';
import type { IconName } from '@/lib/status';

export type BannerTone = 'bad' | 'warn' | 'info' | 'ok';

const tones: Record<BannerTone, { box: string; chip: string; icon: IconName }> = {
    bad: {
        box: 'border-danger-line bg-[linear-gradient(90deg,var(--color-danger-muted),transparent_60%)]',
        chip: 'bg-danger-muted text-danger-fg',
        icon: 'alert',
    },
    warn: {
        box: 'border-attention-line bg-[linear-gradient(90deg,var(--color-attention-muted),transparent_60%)]',
        chip: 'bg-attention-muted text-attention-fg',
        icon: 'rollback',
    },
    info: {
        box: 'border-info-line bg-[linear-gradient(90deg,var(--color-info-muted),transparent_60%)]',
        chip: 'bg-info-muted text-info-fg',
        icon: 'deploy',
    },
    ok: {
        box: 'border-success-line bg-[linear-gradient(90deg,var(--color-success-muted),transparent_60%)]',
        chip: 'bg-success-muted text-success-fg',
        icon: 'badge-up',
    },
};

/**
 * The one thing that is wrong, across the top of a page (direction E): a
 * tinted glyph tile, a bold first sentence, a mono line of facts and the
 * actions that fix it.
 */
export function Banner({
    tone,
    icon,
    title,
    children,
    meta,
    actions,
    className,
    role = 'status',
}: {
    tone: BannerTone;
    icon?: IconName;
    title: ReactNode;
    children?: ReactNode;
    meta?: ReactNode;
    actions?: ReactNode;
    className?: string;
    role?: 'status' | 'alert';
}) {
    const look = tones[tone];
    return (
        <div
            role={role}
            className={cn(
                'grid grid-cols-[28px_minmax(0,1fr)] items-start gap-x-3.5 gap-y-2.5 rounded-lg border bg-panel py-[11px] pr-3 pl-3.5 sm:flex sm:items-center',
                look.box,
                className,
            )}
        >
            <span aria-hidden="true" className={cn('grid size-7 shrink-0 place-items-center rounded-md', look.chip)}>
                <Icon name={icon ?? look.icon} size={16} />
            </span>
            <div className="min-w-0 flex-1">
                <p className="text-[13px] leading-snug text-fg">
                    <b className="font-semibold">{title}</b> {children}
                </p>
                {meta && <p className="num mt-0.5 truncate text-[11.5px] text-fg-muted">{meta}</p>}
            </div>
            {actions && <div className="col-start-2 flex flex-wrap gap-2 sm:ml-auto sm:shrink-0">{actions}</div>}
        </div>
    );
}
