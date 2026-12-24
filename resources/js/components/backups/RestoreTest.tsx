import { useForm } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { Button } from '@/components/Button';
import { FormAlert } from '@/components/FormAlert';
import { Time } from '@/components/Time';
import { cn } from '@/lib/cn';
import { calendarDay, formatBytes, formatDuration, plural } from '@/lib/format';
import type { RestoreTests, TestWeek } from '@/types/models';

import { NightMark, type MarkState } from './NightMark';

const weekWords: Record<TestWeek['state'], { label: string; mark: MarkState }> = {
    failed: { label: 'did not restore', mark: 'failed' },
    skipped: { label: 'skipped', mark: 'skipped' },
    not_run: { label: 'could not run', mark: 'unknown' },
    passed: { label: 'passed', mark: 'tested' },
    none: { label: 'no test', mark: 'idle' },
};
const order: Array<TestWeek['state']> = ['passed', 'failed', 'skipped', 'not_run', 'none'];

/** The day alone, also for a week of last year. */
const weekDay = (from: string) => calendarDay(from, new Date(`${from}T12:00:00Z`));

/** One mark for each week, from the first test on, and how many there are of each. */
function Weeks({ weeks }: { weeks: TestWeek[] }) {
    // One week is what the sentence says already.
    if (weeks.length < 2) return null;
    const counts = order
        .map((state) => ({ state, count: weeks.filter((week) => week.state === state).length }))
        .filter(({ count }) => count > 0);
    const words =
        counts.length === 1
            ? `all ${weekWords[counts[0].state].label}`
            : counts.map(({ state, count }) => `${count} ${weekWords[state].label}`).join(', ');
    return (
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[12px] leading-5 text-fg-muted">
            <ol aria-label="Restore tests by week" className="flex shrink-0 gap-1">
                {weeks.map(({ from, state, reason }) => (
                    <li
                        key={from}
                        title={`Week of ${weekDay(from)}: ${weekWords[state].label}${reason ? `. ${reason}` : ''}`}
                    >
                        <NightMark state={weekWords[state].mark} size={12} />
                        <span className="sr-only">
                            Week of {weekDay(from)}: {weekWords[state].label}
                        </span>
                    </li>
                ))}
            </ol>
            <p>
                Last {weeks.length} weeks: {words}
            </p>
        </div>
    );
}

function runningWords({ waiting, step, bytes, backup_bytes }: NonNullable<RestoreTests['running']>): string {
    if (waiting) return 'A test waits for its turn on the server.';
    if (step === 'index') return 'Testing the newest copy: building its indexes.';
    if (step === 'count') return 'Testing the newest copy: counting its rows.';
    const read =
        bytes === null ? '' : `: ${formatBytes(Math.min(bytes, backup_bytes))} of ${formatBytes(backup_bytes)} read`;
    return `Testing the newest copy${read}.`;
}

/** What the last test says. Only a copy that does not restore is red: the others say nothing about it. */
function Verdict({ tests, planned }: { tests: RestoreTests; planned: boolean }) {
    const { passed, last, failed, running, overdue } = tests;
    const found = passed && passed.tables !== null && passed.rows !== null && (
        <>
            {plural(passed.tables, 'table')} and {plural(passed.rows, 'row')}
        </>
    );
    const took =
        passed && passed.seconds !== null && `${found ? ' in' : ' It took'} ${formatDuration(passed.seconds * 1000)}`;
    const good = passed && (
        <>
            The copy from <Time at={passed.backup_at} mode="near" /> was restored and checked <Time at={passed.at} />
            {found ? ': ' : took ? '.' : ''}
            {found}
            {took}.
        </>
    );
    const lastGood = passed ? (
        <>
            The last test that passed was <Time at={passed.at} />.
        </>
    ) : (
        'No test has passed yet.'
    );

    const lines: Array<{ key: string; tone: string; text: ReactNode }> = [];
    if (running) {
        lines.push({ key: 'running', tone: 'text-fg', text: runningWords(running) });
        if (running.note) lines.push({ key: 'note', tone: 'text-fg-muted', text: running.note });
    }
    if (overdue) {
        lines.push({
            key: 'overdue',
            tone: 'text-attention-fg',
            text: 'No copy was tested for more than 3 weeks.',
        });
    }
    if (failed) {
        lines.push({
            key: 'failed',
            tone: 'text-danger-fg',
            text: (
                <>
                    The copy from <Time at={failed.backup_at} mode="near" /> did not restore. {failed.reason}
                </>
            ),
        });
    }
    if (last && last.status !== 'failed') {
        lines.push({
            key: 'last',
            tone: 'text-fg-2',
            text: (
                <>
                    {last.status === 'skipped' ? 'The last test was skipped' : 'The last test could not run'}{' '}
                    <Time at={last.at} />. {last.reason}
                </>
            ),
        });
    }
    if (failed || last) {
        // Then a person restored an older copy, which says nothing about the one that failed.
        const byHand = failed && passed && Date.parse(passed.at) > Date.parse(failed.at);
        if (!overdue) lines.push({ key: 'before', tone: 'text-fg-muted', text: byHand ? good : lastGood });
    } else if (good) {
        lines.push({ key: 'good', tone: 'text-fg-2', text: good });
    } else if (!running && !tests.refused) {
        lines.push({
            key: 'never',
            tone: 'text-fg-2',
            text: planned
                ? 'No copy was tested yet.'
                : 'No copy was tested yet. With a schedule, Sokmo tests the newest one every week.',
        });
    }
    if (tests.refused) {
        lines.push({
            key: 'refused',
            tone: 'text-fg-2',
            text: `The newest copy cannot be tested here. ${tests.refused}`,
        });
    }
    return (
        <div role="status" className="flex flex-col gap-0.5 text-[12.5px] leading-relaxed">
            {lines.map(({ key, tone, text }) => (
                <p key={key} className={cn('[overflow-wrap:anywhere] text-pretty', tone)}>
                    {text}
                </p>
            ))}
        </div>
    );
}

/** Does a copy restore? Once a week Sokmo tries it, and a person can ask for it at any time. */
export function RestoreTest({
    siteId,
    tests,
    planned,
    canTest,
    blocked,
}: {
    siteId: string;
    tests: RestoreTests;
    /** The schedule is on, so tests come by themselves. */
    planned: boolean;
    canTest: boolean;
    /** Why no test can start now. */
    blocked?: string;
}) {
    const form = useForm({});
    const { running } = tests;
    const visit = { preserveScroll: true, preserveState: true };
    return (
        <section
            aria-labelledby="restore-test-title"
            className="flex flex-col gap-2 border-t border-line px-4 pt-3 pb-4 sm:px-5"
        >
            <div className="flex items-center justify-between gap-3">
                <h3 id="restore-test-title" className="min-w-0 text-[12px] text-fg-muted">
                    {planned ? 'Weekly restore test' : 'Restore test'}
                    {planned && tests.next_at && !running && (
                        <>
                            , next <Time at={tests.next_at} mode="near" />
                        </>
                    )}
                </h3>
                {canTest && (running || !tests.refused) && (
                    <div className="flex shrink-0">
                        {running ? (
                            <Button
                                size="sm"
                                variant="default"
                                loading={form.processing}
                                loadingText="Stopping"
                                aria-label="Stop the restore test"
                                onClick={() => form.delete(`/restores/${running.id}/run`, visit)}
                            >
                                Stop
                            </Button>
                        ) : (
                            <Button
                                size="sm"
                                variant="default"
                                loading={form.processing}
                                loadingText="Starting"
                                disabled={blocked !== undefined}
                                title={blocked}
                                onClick={() => form.post(`/sites/${siteId}/restore-tests`, visit)}
                            >
                                Test now
                            </Button>
                        )}
                    </div>
                )}
            </div>
            <FormAlert messages={Object.values(form.errors as Record<string, string>)} />
            <Verdict tests={tests} planned={planned} />
            <Weeks weeks={tests.weeks} />
        </section>
    );
}
