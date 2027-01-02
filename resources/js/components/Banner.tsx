import type { ReactNode } from 'react';

import { cn } from '@/lib/cn';
import type { GuideName } from '@/lib/guides';

import { useRoomy } from '@/hooks/useWide';

import { GuideLink } from './GuideLink';
import { Icon, type IconSource } from './Icon';
import { FoldedNotice } from './Phone';
import { tile } from './Tile';
import type { IconName } from '@/lib/status';

export type BannerTone = 'bad' | 'warn' | 'info' | 'ok';

const tones: Record<BannerTone, { box: string; chip: string; icon: IconName }> = {
    bad: {
        box: 'border-danger-line bg-danger-muted',
        chip: 'bg-danger-muted text-danger-fg',
        icon: 'alert',
    },
    warn: {
        box: 'border-attention-line bg-attention-muted',
        chip: 'bg-attention-muted text-attention-fg',
        icon: 'rollback',
    },
    info: {
        box: 'border-info-line bg-info-muted',
        chip: 'bg-info-muted text-info-fg',
        icon: 'deploy',
    },
    ok: {
        box: 'border-success-line bg-success-muted',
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
    detail,
    meta,
    guide,
    actions,
    wide = false,
    thin = false,
    plain = false,
    folded = false,
    className,
    role = 'status',
}: {
    tone: BannerTone;
    icon?: IconSource;
    title: ReactNode;
    children?: ReactNode;
    /** A block of its own under the sentences. */
    detail?: ReactNode;
    meta?: ReactNode;
    guide?: GuideName;
    actions?: ReactNode;
    /** It has much to say: the actions stay below the text until there is room beside it. */
    wide?: boolean;
    /** Only a title: the action sits beside it on a phone too, as long as both fit. */
    thin?: boolean;
    /** Good news: only the tile has the colour. */
    plain?: boolean;
    /** On a phone it is one row with the title, and the rest stands in its sheet. */
    folded?: boolean;
    className?: string;
    role?: 'status' | 'alert';
}) {
    const look = tones[tone];
    // By day the tint is solid, and a tile of the same tint would not show on it.
    const chip = cn(look.chip, !plain && 'light:bg-panel');
    const roomy = useRoomy();
    if (folded && !roomy) {
        return (
            <FoldedNotice
                look={{ box: look.box, chip }}
                icon={icon ?? look.icon}
                role={role}
                title={title}
                actions={actions}
            >
                {children}
                {detail}
                {meta && <p className="nums mt-1 text-[12px] text-fg-muted">{meta}</p>}
                {guide && <GuideLink to={guide} className="mt-2 flex" />}
            </FoldedNotice>
        );
    }
    return (
        <div
            role={role}
            className={cn(
                'gap-x-3 gap-y-2.5 rounded-lg border py-[11px] px-4',
                thin ? 'flex flex-wrap items-center' : 'grid grid-cols-[28px_minmax(0,1fr)] items-start',
                !thin && (wide ? 'xl:flex xl:items-center' : 'sm:flex sm:items-center'),
                plain ? 'card-face' : look.box,
                className,
            )}
        >
            <span aria-hidden="true" className={cn(tile.sm, chip)}>
                <Icon name={icon ?? look.icon} size={16} />
            </span>
            <div className={cn('min-h-7 min-w-0 content-center', thin ? 'flex-auto' : 'flex-1')}>
                <p className="text-[13px] leading-snug text-fg">
                    <b className="font-semibold">{title}</b> {children}
                </p>
                {detail}
                {meta && <p className="nums mt-0.5 text-[12px] [overflow-wrap:anywhere] text-fg-muted">{meta}</p>}
                {guide && <GuideLink to={guide} className="mt-1 flex" />}
            </div>
            {actions && (
                <div
                    className={cn(
                        'col-start-2 flex flex-wrap justify-end gap-2 pointer-coarse:gap-y-3',
                        thin && 'ml-auto',
                        wide ? 'xl:ml-auto xl:shrink-0' : 'sm:ml-auto sm:shrink-0',
                    )}
                >
                    {actions}
                </div>
            )}
        </div>
    );
}
