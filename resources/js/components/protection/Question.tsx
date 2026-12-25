import { Button } from '@/components/Button';
import { Card } from '@/components/Card';
import { FormAlert } from '@/components/FormAlert';
import { Skeleton } from '@/components/Skeleton';
import type { ProtectionSave } from '@/hooks/useProtection';
import { cn } from '@/lib/cn';
import { calendarDayIn, calendarWeekday, formatNumber, plural } from '@/lib/format';
import { askAbout, limitName, questionDays } from '@/lib/protection';
import type { ProtectionQuestion, ProtectionSeen } from '@/types/models';

/** Seven days of Watch touch eight days of the calendar. A longer time shows its end. */
const DAYS = 8;

/** "Fri 18" at both ends, the day alone between them. */
const dayName = (day: string, whole: boolean) =>
    whole ? `${calendarWeekday(day)} ${Number(day.slice(8))}` : calendarWeekday(day);

/** One address made most of the hits of a limit: only the owner knows whether these are visitors. */
export function Question({
    question,
    seen,
    save,
    onKept,
    onAllow,
}: {
    question: ProtectionQuestion;
    seen: ProtectionSeen;
    save: ProtectionSave;
    onKept: () => void;
    onAllow: () => void;
}) {
    const known = [
        ...question.days.map(({ day }) => day),
        calendarDayIn(seen.zone, seen.since),
        calendarDayIn(seen.zone, seen.asked_at),
    ].sort();
    const days = questionDays(question, known[0], known.at(-1)!).slice(-DAYS);
    const most = Math.max(1, ...days.map(({ count }) => count));
    const { before, after } = askAbout(question);
    return (
        <Card as="section" aria-labelledby="protection-question" className="border-attention-line!">
            <div className="grid gap-5 p-4 sm:grid-cols-[minmax(0,1fr)_minmax(0,270px)] sm:items-end sm:gap-7">
                <ol
                    aria-label={`${plural(question.count, 'hit')} on these days`}
                    className="grid auto-cols-fr grid-flow-col gap-1 text-center sm:order-last"
                >
                    {days.map(({ day, count }, at) => (
                        <li key={day} className="flex min-w-0 flex-col gap-1.5">
                            <span className="flex h-[58px] flex-col items-center justify-end gap-1 border-b border-line-strong">
                                {count > 0 && (
                                    <>
                                        <span className="num text-[12px] leading-[14px] font-medium">
                                            {formatNumber(count)}
                                        </span>
                                        <i
                                            aria-hidden="true"
                                            className="w-5 max-w-full rounded-t-[4px] bg-cell-warn"
                                            style={{ height: Math.max(3, Math.round((count / most) * 34)) }}
                                        />
                                    </>
                                )}
                            </span>
                            <span className="text-[11px] leading-4 whitespace-nowrap text-fg-muted">
                                {dayName(day, at === 0 || at === days.length - 1)}
                                {count === 0 && <span className="sr-only"> none</span>}
                            </span>
                        </li>
                    ))}
                </ol>
                <div className="min-w-0">
                    <h2 id="protection-question" className="text-[14px] leading-5 font-medium">
                        Are these your people?
                    </h2>
                    <p className="mt-1.5 text-[12.5px] leading-[19px] text-pretty text-fg-2">
                        {before}
                        <span className="font-mono text-[12px] [overflow-wrap:anywhere]">{question.address}</span>.
                        {after}
                    </p>
                    <p className="mt-1.5 text-[12.5px] leading-[19px] text-pretty text-fg-muted">
                        Until you answer, the {limitName[question.check]} only counts.
                    </p>
                    <FormAlert className="mt-3" messages={save.refusedAt('question')} />
                    <div className="mt-3.5 flex flex-wrap gap-2 max-sm:grid max-sm:grid-cols-2">
                        <Button
                            variant="default"
                            className="max-sm:h-11 max-sm:px-1.5"
                            disabled={save.busy && save.pending?.place !== 'question'}
                            loading={save.pending?.place === 'question'}
                            loadingText="Saving"
                            onClick={() => save.put('question', { keep: question.check }, onKept)}
                        >
                            No, keep the limit
                        </Button>
                        <Button
                            variant="default"
                            aria-haspopup="dialog"
                            className="max-sm:h-11 max-sm:px-1.5"
                            disabled={save.busy}
                            onClick={onAllow}
                        >
                            Yes, allow them
                        </Button>
                    </div>
                </div>
            </div>
        </Card>
    );
}

/** The limit still waits, and nobody can say any more who it was: the server keeps that for 14 days. */
export function StillCounts({ save }: { save: ProtectionSave }) {
    return (
        <Card as="section" aria-labelledby="protection-waits" className="border-attention-line! p-4">
            <h2 id="protection-waits" className="text-[14px] leading-5 font-medium">
                The sign-in limit still only counts
            </h2>
            <p className="mt-1.5 text-[12.5px] leading-[19px] text-pretty text-fg-2">
                It waits because many tries came from one address, and they could be your people. The server cannot show
                that address now. When you start the limit, it refuses whoever tries too often.
            </p>
            <FormAlert className="mt-3" messages={save.refusedAt('question')} />
            <Button
                variant="default"
                className="mt-3.5 max-sm:h-11 max-sm:w-full"
                disabled={save.busy && save.pending?.place !== 'question'}
                loading={save.pending?.place === 'question'}
                loadingText="Saving"
                onClick={() => save.put('question', { keep: 'sign_in' })}
            >
                Start the limit
            </Button>
        </Card>
    );
}

/** Its place, while the server is asked whether there is a question. */
export function QuestionLoading({ className }: { className?: string }) {
    return (
        <Card className={cn('flex min-h-[172px] flex-col justify-center gap-4 p-4', className)}>
            <span role="status" className="sr-only">
                Asking the server who it was
            </span>
            <Skeleton className="w-1/3" />
            <Skeleton className="w-3/5" />
            <Skeleton className="w-1/2" />
        </Card>
    );
}
