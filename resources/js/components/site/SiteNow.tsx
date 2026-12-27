import type { ReactNode } from 'react';

import { Figure } from '@/components/Figure';
import { StatusMark } from '@/components/StatusLed';
import { Time } from '@/components/Time';
import type { AnswersNow } from '@/lib/answersNow';
import { cn } from '@/lib/cn';
import { formatLatency, formatNumber, plural } from '@/lib/format';
import type { Tone } from '@/lib/status';

/** How the site answers now: the time while it answers, and else its state. What is usual stands below, small. */
export function SiteNow({ now, path }: { now: AnswersNow; path: string }) {
    return (
        <div className="flex flex-col gap-3">
            <Lead now={now} path={path} />
            <Facts now={now} />
        </div>
    );
}

function Lead({ now, path }: { now: AnswersNow; path: string }) {
    if (now.state === 'none') {
        return <State words="No checks yet">Sokmo checks {path} about once a minute.</State>;
    }
    if (now.state === 'stopped') {
        return (
            <State tone="neutral" words="Not checked">
                {now.last ? (
                    <>
                        The last check was <Time at={now.last} mode="near" />.
                    </>
                ) : (
                    'Sokmo has not been able to check it yet.'
                )}
            </State>
        );
    }
    if (now.state === 'down') {
        return (
            <State tone="bad" words={now.words}>
                {now.got && <>{now.got}. </>}
                {now.last && (
                    <>
                        That was the last check, <Time at={now.last} mode="near" />.
                    </>
                )}
            </State>
        );
    }
    const { typical, checks, answers, whole } = now.hour;
    if (typical === null) {
        return (
            <State words="Not known">
                {checks > 0 ? 'No good answer in the last hour.' : 'No check in the last hour.'}
            </State>
        );
    }
    return (
        <Figure
            value={formatLatency(Math.round(typical))}
            name={whole ? 'typical, last hour' : `typical, from ${plural(answers, 'answer')}`}
        />
    );
}

/** The largest words of the card, and below them what Sokmo knows about it. */
function State({ tone, words, children }: { tone?: Tone; words: string; children: ReactNode }) {
    return (
        <div>
            <Figure
                value={
                    <span
                        className={cn('flex items-baseline gap-2', tone === 'bad' && 'text-danger-fg')}
                        suppressHydrationWarning
                    >
                        {tone && <StatusMark tone={tone} />}
                        {words}
                    </span>
                }
            />
            <p className="mt-0.5 text-[12.5px] leading-[18px] text-pretty text-fg-2">{children}</p>
        </div>
    );
}

function Facts({ now: { state, hour, usual } }: { now: AnswersNow }) {
    const { typical, slowest, checks, failed } = hour;
    const answers = state === 'answers';
    return (
        <dl className="flex flex-wrap gap-x-6 gap-y-1.5 text-[12px] leading-[18px] empty:hidden @min-[44rem]:flex-col">
            {answers && slowest !== null && <Fact value={formatLatency(Math.round(slowest))} name="the slowest 5%" />}
            {usual !== null ? (
                <Fact value={formatLatency(Math.round(usual))} name="usual, last 24 hours" />
            ) : (
                !answers &&
                typical !== null && <Fact value={formatLatency(Math.round(typical))} name="typical before that" />
            )}
            {failed > 0 ? (
                <Fact bad value={`${formatNumber(failed)} of ${formatNumber(checks)}`} name="checks failed" />
            ) : (
                answers && checks > 0 && <Fact value={`All ${formatNumber(checks)}`} name="checks passed" />
            )}
        </dl>
    );
}

function Fact({ value, name, bad }: { value: string; name: string; bad?: boolean }) {
    return (
        <div className="flex items-baseline gap-1.5">
            <dt className="order-last text-fg-muted">{name}</dt>
            <dd className={cn('font-medium', bad ? 'text-danger-fg' : 'text-fg')}>{value}</dd>
        </div>
    );
}
