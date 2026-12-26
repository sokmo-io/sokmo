import type { ReactNode } from 'react';

import { Card } from '@/components/Card';
import type { IconSource } from '@/components/Icon';
import { Check, Warning } from '@/components/icons';
import { cn } from '@/lib/cn';

import { IconTile, type IconTone } from './Tile';
import { WayPicture, type WayState } from './WayPicture';

export type AnswerTone = IconTone;

const edges: Partial<Record<AnswerTone, string>> = { warn: 'border-attention-line', bad: 'border-danger-line' };
const icons: Record<AnswerTone, IconSource> = {
    ok: Check,
    warn: Warning,
    bad: Warning,
    busy: 'backup',
    plain: 'history',
};

/** The first card of a site's backups: how things are, what to do, and a picture that says the same. */
export function AnswerCard({
    id,
    tone,
    way,
    title,
    children,
    actions,
    below,
}: {
    /** Of the title. */
    id: string;
    tone: AnswerTone;
    way: WayState;
    title: string;
    /** What there is to know about it, in a few lines. */
    children: ReactNode;
    /** The main one last. */
    actions?: ReactNode;
    below?: ReactNode;
}) {
    return (
        <Card as="section" aria-labelledby={id} className={cn('@container/answer flex flex-col', edges[tone])}>
            <div className="flex flex-col gap-4 px-4 py-4 @min-[660px]/answer:flex-row @min-[660px]/answer:items-center @min-[660px]/answer:gap-8 @min-[660px]/answer:py-5">
                <div className="flex min-w-0 flex-1 flex-col gap-4">
                    <div className="flex min-w-0 gap-3">
                        <IconTile large icon={icons[tone]} tone={tone} />
                        <div
                            role="status"
                            className="flex min-w-0 flex-col gap-1 self-center text-[12.5px] leading-relaxed text-pretty [overflow-wrap:anywhere] text-fg-2"
                        >
                            <h2 id={id} className="text-[14px] leading-5 font-medium text-fg">
                                {title}
                            </h2>
                            {children}
                        </div>
                    </div>
                    {actions && (
                        <div className="flex flex-wrap items-center gap-2 empty:hidden max-sm:justify-end @min-[660px]/answer:pl-14">
                            {actions}
                        </div>
                    )}
                </div>
                <WayPicture
                    state={way}
                    className="mx-auto h-24 w-full max-w-[330px] shrink-0 @min-[660px]/answer:mx-0 @min-[660px]/answer:h-[122px] @min-[660px]/answer:w-[42%] @min-[660px]/answer:max-w-[402px] @min-[900px]/answer:mr-6"
                />
            </div>
            {below}
        </Card>
    );
}
