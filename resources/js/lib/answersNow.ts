import { changeFromUsual, usualOf, type AnswerChange } from '@/lib/change';
import { formatDuration } from '@/lib/format';
import { answered, inLastHour, passed, quantile, SILENT_AFTER } from '@/lib/health';
import type { HealthCheck, SiteAnswerTimes, SiteStatus } from '@/types/models';

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
/** As in answers.rs: with fewer answers the slowest 5% is one unlucky check. */
const ANSWERS_FOR_SLOWEST = 20;
/** A deploy or a restart of the panel takes a few checks out of an hour. With fewer it was not an hour. */
const WHOLE_HOUR = 50;
/** The page gets no more checks than this. */
const PULSE_LENGTH = 60;

interface LastHour {
    typical: number | null;
    /** 5% of the answers were slower than this. */
    slowest: number | null;
    checks: number;
    failed: number;
    /** The checks that got a good one. */
    answers: number;
    /** They came in the whole hour, and not only since a moment ago. */
    whole: boolean;
}

interface DownSince {
    at: string;
    /** It was down before that too, but nobody knows since when. */
    over: boolean;
}

/** How a site answers now, the one thing that its card says first. */
export type AnswersNow = { hour: LastHour; usual: number | null } & (
    | { state: 'answers'; change: AnswerChange | null }
    /** `last` is there when nobody looked for a while: then it is only known how it was at that check. */
    | { state: 'down'; words: string; last: string | null; got?: string }
    | { state: 'stopped'; last: string | null }
    | { state: 'none' }
);

function lastHour(pulse: HealthCheck[], at: string): LastHour {
    const checks = inLastHour(pulse, at);
    const times = checks
        .filter(passed)
        .flatMap(({ response_ms: ms }) => (typeof ms === 'number' ? [ms] : []))
        .sort((a, b) => a - b);
    return {
        typical: times.length > 0 ? quantile(times, 0.5) : null,
        slowest: times.length >= ANSWERS_FOR_SLOWEST ? quantile(times, 0.95) : null,
        checks: checks.length,
        failed: checks.filter((check) => !passed(check)).length,
        answers: times.length,
        whole: times.length >= WHOLE_HOUR,
    };
}

/** Too long between two moments to know how the site was in between. */
const silent = (from: string, to: number) => to - Date.parse(from) > SILENT_AFTER * 1000;

/** The first of the failed checks in a row. A gap in the checks ends the row, as in `failing_run` of incidents.rs. */
function downSince(pulse: HealthCheck[]): DownSince | null {
    let first = pulse.length;
    while (first > 0 && !passed(pulse[first - 1])) {
        const next = pulse[first];
        if (next && silent(pulse[first - 1].checked_at, Date.parse(next.checked_at))) break;
        first -= 1;
    }
    if (first === pulse.length) return null;
    return { at: pulse[first].checked_at, over: first === 0 && pulse.length >= PULSE_LENGTH };
}

export function answersNow({
    status,
    pulse,
    day,
    now,
}: {
    status: SiteStatus;
    pulse: HealthCheck[];
    day: SiteAnswerTimes;
    /** The clock that also moves "Down for 4 min", so that it stops when no new check comes. */
    now: number;
}): AnswersNow {
    const newest = pulse.at(-1);
    const last = newest?.checked_at ?? null;
    const known = { hour: lastHour(pulse, day.at), usual: usualOf(day) };
    // A deploy pauses the checks, and a page can lose its panel.
    const old = last !== null && silent(last, now);
    if (status === 'down') {
        const words = downWords(old ? null : downSince(pulse), now);
        return { ...known, state: 'down', words, last: old ? last : null, got: answered(newest?.status_code) };
    }
    if (status === 'unchecked') return { ...known, state: 'stopped', last };
    if (!newest) return { ...known, state: 'none' };
    const { typical, answers } = known.hour;
    // One failed check is not down yet, but it is not "as usual" either.
    const change = passed(newest) && !old ? changeFromUsual(typical, known.usual, answers) : null;
    return { ...known, state: 'answers', change };
}

/** "Down for 4 min" */
export function downWords(since: DownSince | null, now: number): string {
    if (!since) return 'Down';
    // Rounded as "4 min ago" is, because the banner above the card says that of the same moment. "Over" has to be true.
    const round = since.over ? Math.floor : Math.round;
    const minutes = round((now - Date.parse(since.at)) / MINUTE);
    if (minutes < 1) return 'Just went down';
    if (!since.over) return `Down for ${formatDuration(minutes * MINUTE)}`;
    return `Down for over ${formatDuration(minutes < 60 ? minutes * MINUTE : Math.floor(minutes / 60) * HOUR)}`;
}
