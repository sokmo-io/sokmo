import { useForm } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { Button } from '@/components/Button';
import { FormAlert } from '@/components/FormAlert';
import type { IconSource } from '@/components/Icon';
import { Clock, Shield, ShieldX } from '@/components/icons';
import { Time } from '@/components/Time';
import { calendarDay, formatBytes, formatDuration, plural } from '@/lib/format';
import type { RestoreTests, TestWeek } from '@/types/models';

import type { MarkState } from './NightMark';
import { RestoreHelpLink } from './RestoreHelpLink';
import { StateMark } from './StateMark';
import { IconTile, type IconTone } from '@/components/Tile';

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
        <div className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-1">
            <ol aria-label="Restore tests by week" className="flex shrink-0 gap-1">
                {weeks.map(({ from, state, reason }) => (
                    <li
                        key={from}
                        title={`Week of ${weekDay(from)}: ${weekWords[state].label}${reason ? `. ${reason}` : ''}`}
                    >
                        <StateMark state={weekWords[state].mark} size={14} />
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

function runningWords({ step, bytes, backup_bytes }: NonNullable<RestoreTests['running']>): string {
    if (step === 'index') return 'It builds the indexes.';
    if (step === 'count') return 'It counts the rows.';
    if (bytes === null) return 'It reads the copy.';
    return `${formatBytes(Math.min(bytes, backup_bytes))} of ${formatBytes(backup_bytes)} read.`;
}

interface Verdict {
    look: IconTone;
    title: string;
    lines: ReactNode[];
}

/** What the last test says. Only a copy that does not restore is red: the others say nothing about it. */
function verdictOf(tests: RestoreTests, planned: boolean, blocked: boolean): Verdict {
    const { passed, last, failed, running, overdue, refused } = tests;
    const found = passed && passed.tables !== null && passed.rows !== null && (
        <>
            {plural(passed.tables, 'table')} and {plural(passed.rows, 'row')}
        </>
    );
    const took =
        passed && passed.seconds !== null && `${found ? ' in' : ' It took'} ${formatDuration(passed.seconds * 1000)}`;
    // It names the copy: most are never opened, and the newest can be another one.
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
    const unwell = last && last.status !== 'failed' && (
        <>
            {last.status === 'skipped' ? 'The last test was skipped' : 'The last test could not run'}{' '}
            <Time at={last.at} />. {last.reason}
            <RestoreHelpLink help={last.help} />
        </>
    );

    if (running) {
        return {
            look: 'busy',
            title: running.waiting ? 'A restore test waits for its turn' : 'Testing the newest copy',
            lines: [
                running.note,
                !running.note && (running.waiting ? 'It starts as soon as the server is free.' : runningWords(running)),
            ],
        };
    }
    if (failed) {
        // Then a person restored an older copy, which says nothing about the one that failed.
        const byHand = passed && Date.parse(passed.at) > Date.parse(failed.at);
        return {
            look: 'bad',
            title: 'Restore test failed',
            lines: [
                <span key="failure" className="text-danger-fg">
                    The copy from <Time at={failed.backup_at} mode="near" /> did not restore. {failed.reason}
                </span>,
                unwell,
                !overdue && (byHand ? good : lastGood),
                refused && `The newest copy cannot be tested here. ${refused}`,
            ],
        };
    }
    if (refused) {
        return { look: 'plain', title: 'The newest copy cannot be tested here', lines: [refused, good] };
    }
    if (overdue) {
        return { look: 'warn', title: 'No restore test for more than 3 weeks', lines: [unwell, lastGood] };
    }
    if (last) {
        return {
            look: 'plain',
            title:
                last.status === 'skipped' ? 'The last restore test was skipped' : 'The last restore test could not run',
            lines: [
                <>
                    <Time at={last.at} className="inline-block first-letter:uppercase" />. {last.reason}
                    <RestoreHelpLink help={last.help} />
                </>,
                lastGood,
            ],
        };
    }
    if (good) return { look: 'ok', title: 'Restore test passed', lines: [good] };
    return {
        look: 'plain',
        title: 'No copy was tested yet',
        lines: [
            !blocked &&
                (planned
                    ? 'Once a week, Sokmo restores the newest one beside the site and counts what is in it.'
                    : 'With a schedule, Sokmo tests the newest one every week.'),
        ],
    };
}

const icons: Record<IconTone, IconSource> = {
    ok: Shield,
    bad: ShieldX,
    warn: Clock,
    busy: 'refresh',
    plain: 'database',
};

/** Does a copy restore? Once a week Sokmo tries it, and a person can ask for it at any time. */
export function RestoreTest({
    siteId,
    tests,
    planned,
    canTest,
    blocked,
    lead,
}: {
    siteId: string;
    tests: RestoreTests;
    /** The schedule is on, so tests come by themselves. */
    planned: boolean;
    canTest: boolean;
    /** Why no test can start now. */
    blocked?: string;
    /** A test is what this site needs now. */
    lead: boolean;
}) {
    const form = useForm({});
    const { running } = tests;
    const visit = { preserveScroll: true, preserveState: true };
    const { look, title, lines } = verdictOf(tests, planned, blocked !== undefined);
    // While all of them passed, the sentence above says enough.
    const mixed = tests.weeks.some(({ state }) => state !== 'passed');
    return (
        <section aria-labelledby="restore-test-title" className="flex flex-col gap-2 border-t border-line px-4 py-3.5">
            <div className="flex flex-wrap items-center gap-x-4 gap-y-3">
                <div className="flex min-w-0 flex-[1_1_15rem] items-center gap-3">
                    <IconTile icon={icons[look]} tone={look} className="max-sm:self-start" />
                    <div
                        role="status"
                        className="flex min-w-0 flex-col gap-0.5 text-[12.5px] leading-[18px] text-pretty [overflow-wrap:anywhere] text-fg-muted"
                    >
                        <h3 id="restore-test-title" className="text-[13px] leading-5 font-medium text-fg">
                            {title}
                        </h3>
                        {lines.map((line, index) => line && <p key={index}>{line}</p>)}
                        {planned && tests.next_at && !running && !tests.refused && blocked === undefined && (
                            <p>
                                Next test <Time at={tests.next_at} mode="near" />.
                            </p>
                        )}
                        {mixed && <Weeks weeks={tests.weeks} />}
                    </div>
                </div>
                {canTest && (running || !tests.refused) && (
                    <div className="ml-auto flex shrink-0">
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
                                variant={lead ? 'primary' : 'default'}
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
        </section>
    );
}
