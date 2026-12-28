import { Spinner } from '@/components/Spinner';
import { StatusMark } from '@/components/StatusLed';
import { cn } from '@/lib/cn';
import type { Answer } from '@/lib/redis';

/** Only one of them: of two colours on a word, the order of the style sheet picks one. */
const titleColour: Record<Answer['tone'], string> = {
    ok: 'text-fg',
    neutral: 'text-fg',
    busy: 'text-fg',
    warn: 'text-attention-fg',
    bad: 'text-danger-fg',
};

/** How a part of a site is, in one sentence with its mark, and what that means for the site. */
export function StateLine({ tone, title, text }: Pick<Answer, 'tone' | 'title' | 'text'>) {
    return (
        <p role="status" className="flex min-w-0 flex-[1_1_18rem] items-start gap-2.5 text-[14px] leading-5 text-fg-2">
            <span className="grid h-5 w-4 shrink-0 place-items-center">
                {tone === 'busy' ? <Spinner size={16} /> : <StatusMark tone={tone} size={14} />}
            </span>
            <span className="min-w-0 text-pretty [overflow-wrap:anywhere]">
                <b className={cn('font-semibold', titleColour[tone])}>{title}</b> {text}
            </span>
        </p>
    );
}
