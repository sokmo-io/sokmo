import { formatLatency } from '@/lib/format';
import { median } from '@/lib/health';
import type { SiteAnswerTimes } from '@/types/models';
import type { AnswerTimes } from '@/types/pages';

export interface AnswerChange {
    way: 'up' | 'down' | 'same';
    words: string;
    /** Somebody should look at it. */
    look?: boolean;
}

/** A smaller change than both of these is what every site does from minute to minute. */
const LEAST_MS = 5;
const LEAST_SHARE = 0.1;
/** Twice as slow is worth a look. */
const LOOK_FROM = 2;

/** The one place that decides whether a change means anything, and whether somebody should look. */
function moved(now: number, usual: number, words: (much: string) => string, same: string): AnswerChange {
    const by = now - usual;
    if (Math.abs(by) < Math.max(LEAST_MS, usual * LEAST_SHARE)) return { way: 'same', words: same };
    const much = `${formatLatency(Math.abs(Math.round(by)))} ${by > 0 ? 'slower' : 'faster'}`;
    return { way: by > 0 ? 'up' : 'down', words: words(much), look: now >= usual * LOOK_FROM };
}

/** The middle hour of the last day. Nothing while there are fewer than three hours to compare with. */
export function usualOf(day: SiteAnswerTimes): number | null {
    const hours = day.steps.flatMap(({ typical }) => (typical === undefined ? [] : [typical]));
    return hours.length < 3 ? null : median(hours);
}

/** So few answers say more about chance than about the site. */
const LEAST_ANSWERS = 5;

/** The last hour of a site beside what is usual for it. */
export function changeFromUsual(now: number | null, usual: number | null, answers: number): AnswerChange | null {
    if (now === null || usual === null || answers < LEAST_ANSWERS) return null;
    return moved(now, usual, (much) => `${much} than usual`, 'As usual');
}

/** The newest ten minutes of all sites beside their last hour. A point is two minutes, and most need a good answer. */
const NEWEST = 5;
const LEAST_POINTS = 3;
export function changeInHour({ points }: AnswerTimes): AnswerChange | null {
    const known = (some: typeof points) => some.flatMap((point) => (point.typical === null ? [] : [point.typical]));
    const newest = known(points.slice(-NEWEST));
    // Both from the points: the middle of all answers in the hour is another number, even when nothing changed.
    const [now, usual] = [median(newest), median(known(points))];
    if (now === null || usual === null) return null;
    if (newest.length < LEAST_POINTS || known(points).length < 3 * NEWEST) return null;
    return moved(now, usual, (much) => `Now ${much}`, 'As usual');
}
