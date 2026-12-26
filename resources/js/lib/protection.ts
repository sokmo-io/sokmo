import type {
    AlertCheck,
    ProtectionAlert,
    ProtectionCheck,
    ProtectionFiles,
    ProtectionHour,
    ProtectionLimit,
    ProtectionLine,
    ProtectionQuestion,
    RefusedFile,
    ScannerCheck,
    SiteProtection,
} from '@/types/models';

import { formatNear, formatNumber, formatTime, plural, pluralWord } from './format';
import type { StatusLook } from './status';
import { reasonOf } from './uploads';

const HOUR = 3_600_000;
const DAY = 24 * HOUR;

export const scannerChecks: ScannerCheck[] = ['wordpress', 'secret_files', 'database_tools'];
export const limitChecks: ProtectionLimit[] = ['sign_in', 'site'];
export const checks: ProtectionCheck[] = [...scannerChecks, ...limitChecks, 'uploads'];

export const checkName: Record<ProtectionCheck, string> = {
    wordpress: 'WordPress pages',
    secret_files: 'Secret files',
    database_tools: 'Database tools',
    sign_in: 'Sign-in tries',
    site: 'Too many requests',
    uploads: 'Uploads',
};

/** "sign-in limit", "limit of the whole site". */
export const limitName: Record<ProtectionLimit, string> = {
    sign_in: 'sign-in limit',
    site: 'limit of the whole site',
};

/** "The sign-in limit of shop.example.com refuses far more than usual". On the page of a site without its name. */
export function sayFarMore(check: AlertCheck, domain?: string): string {
    const of = domain ? ` of ${domain}` : '';
    if (check === 'uploads') return `Protection${of} refuses far more files than usual`;
    return `The ${limitName[check]}${of} refuses far more than usual`;
}

/** What a check counts: "tries", "requests", "files". */
export const wordOf = (check: ProtectionCheck, count = 2) =>
    check === 'sign_in'
        ? pluralWord(count, 'try', 'tries')
        : pluralWord(count, check === 'uploads' ? 'file' : 'request');

export const countOf = (check: ProtectionCheck, count: number) => `${formatNumber(count)} ${wordOf(check, count)}`;

/** The first of so many comes at once, the others in this time: "5 at once, then one every 12 seconds". */
export function sayLimit(perMinute: number): string {
    let [many, seconds] = [perMinute, 60];
    while (seconds) [many, seconds] = [seconds, many % seconds];
    const each = perMinute / many;
    const every = 60 / many;
    const pace = `${each === 1 ? 'one' : formatNumber(each)} every ${every === 1 ? 'second' : `${every} seconds`}`;
    return `${formatNumber(perMinute)} at once, then ${pace}`;
}

/** Another step of a limit. A value between two steps goes to the next one. */
export function stepFrom(steps: number[], value: number, up: boolean): number {
    return (up ? steps.find((step) => step > value) : steps.findLast((step) => step < value)) ?? value;
}

export type Sums = Record<ProtectionCheck, number> & {
    /** Null when nobody counts them. */
    through: number | null;
    /** The requests of all checks together. A refused file is no refused request: the app gets the request. */
    stopped: number;
    files: ProtectionFiles;
    /** Something is in none of these numbers, so a zero is not certain. */
    unknown: boolean;
};

/** Adds up the hours from this moment on. A server counts by the hour, so an hour counts from its start. */
export function sumSince(hours: ProtectionHour[], since: number): Sums {
    const sums: Sums = {
        wordpress: 0,
        secret_files: 0,
        database_tools: 0,
        sign_in: 0,
        site: 0,
        uploads: 0,
        files: { reached: 0, scripts: 0, unchecked: 0, at_least: false },
        through: hours.length > 0 && hours.every((hour) => hour.through === null) ? null : 0,
        stopped: 0,
        unknown: false,
    };
    for (const hour of hours) {
        if (new Date(hour.at).getTime() + HOUR <= since) continue;
        sums.unknown ||= hour.unknown === true;
        if (hour.through !== null) sums.through = (sums.through ?? 0) + hour.through;
        for (const check of checks) {
            sums[check] += hour[check] ?? 0;
            if (check !== 'uploads') sums.stopped += hour[check] ?? 0;
        }
        if (hour.files) {
            sums.files.reached += hour.files.reached;
            sums.files.scripts += hour.files.scripts;
            sums.files.unchecked += hour.files.unchecked;
            sums.files.at_least ||= hour.files.at_least;
        }
    }
    return sums;
}

/**
 * One line for each check. The server sends two when some pages of a check are refused in every mode, as
 * /wp-login.php is on a PHP site, and others are not.
 */
export function joinLines(lines: ProtectionLine[]): ProtectionLine[] {
    return checks.flatMap((check) => {
        const parts = lines.filter((line) => line.check === check);
        if (parts.length < 2) return parts;
        const addresses = [...new Set(parts.flatMap((part) => part.addresses))];
        return [
            {
                check,
                paths: [...new Set(parts.flatMap((part) => part.paths))],
                count: parts.reduce((sum, part) => sum + part.count, 0),
                addresses,
                // The same address can be in both, so they are not added up.
                address_count: Math.max(addresses.length, ...parts.map((part) => part.address_count)),
                last: parts.map((part) => part.last).reduce((a, b) => (new Date(a) > new Date(b) ? a : b)),
                always: parts.every((part) => part.always),
                still: parts.filter((part) => part.always).flatMap((part) => part.paths),
                allow: parts.find((part) => part.allow)?.allow ?? null,
            },
        ];
    });
}

const startOfToday = (now: number) => new Date(now).setHours(0, 0, 0, 0);

/** What the page counts: today while it refuses, and from its start while it watches. */
export function countsFrom({ mode, since, watch }: SiteProtection, now: number): number {
    if (watch) return new Date(watch.started_at).getTime();
    return mode === 'on' ? Math.max(startOfToday(now), new Date(since).getTime()) : startOfToday(now);
}

/** Its hits are only counted, because nobody has said yet whose they are. */
export const onlyWatches = ({ mode, limits }: SiteProtection) => mode === 'on' && limits.sign_in.only_watches;

/** Whether the server would refuse with the sign-in limit, once nothing is open any more. */
export const signInWorks = ({ limits }: SiteProtection) => limits.on && limits.sign_in.on && !limits.needs;

/** Beside numbers that can be from before the server refused anybody. */
export const MAYBE_COUNTED = 'Some of these may only have been counted.';
export const maybeCounted = (hours: ProtectionHour[], since: number) =>
    hours.some((hour) => hour.only_counted && new Date(hour.at).getTime() + HOUR > since);

/** Instead of "nobody", and below numbers that lack it. */
export const UNKNOWN_COUNTED = 'The server counted something that Sokmo did not know.';

/** Which day of Watch it is, and of how many. */
export function watchDay({ started_at, ends_at }: NonNullable<SiteProtection['watch']>, now: number) {
    const start = new Date(started_at).getTime();
    const days = Math.max(1, Math.round((new Date(ends_at).getTime() - start) / DAY));
    return { day: Math.min(days, Math.max(1, Math.floor((now - start) / DAY) + 1)), days };
}

/** While it watches: what it calls what passes, and what it would not let pass. */
export const NORMAL = 'normal';
export const WOULD_BE_REFUSED = 'would be refused';

export const WAITS = 'Waits for its server';
export const HELD = 'The server can have newer settings than these.';
export const OFF_WAITS = 'Off has not reached the server yet, so Protection can still work there.';

const needsALook: Record<AlertCheck, string> = {
    sign_in: 'Sign-in needs a look',
    site: 'A limit needs a look',
    uploads: 'Uploads need a look',
};

/** The state of Protection in a few words, for the head of its page on a phone. */
export function protectionLook(protection: SiteProtection, now: number): Pick<StatusLook, 'tone' | 'label'> {
    const { mode, watch, alert, limits, needs_agent, off_waits, held } = protection;
    if (held && !needs_agent) return { tone: 'warn', label: 'Needs a look' };
    if (mode === 'off' && !off_waits) return { tone: 'neutral', label: 'Off' };
    if (needs_agent || off_waits) return { tone: 'warn', label: WAITS };
    if (watch?.over) return { tone: 'neutral', label: 'Watch is over' };
    if (watch) {
        const { day, days } = watchDay(watch, now);
        return { tone: 'neutral', label: `Watch, day ${day} of ${days}` };
    }
    if (alert) return { tone: 'warn', label: needsALook[alert.check] };
    if (limits.on && limits.needs) return { tone: 'ok', label: 'On, one check waits' };
    return { tone: 'ok', label: 'On' };
}

/** What Watch found, once it is over. */
export function watchFound(sums: Sums): string {
    const limited = sums.sign_in + sums.site;
    const { uploads, stopped } = sums;
    const scanned = stopped - limited;
    const start = 'Watch is over. It would have refused';
    const [requests, files] = [plural(stopped, 'request'), plural(uploads, 'file')];
    if (stopped + uploads === 0) return sums.unknown ? `Watch is over. ${UNKNOWN_COUNTED}` : `${start} nobody.`;
    if (stopped === 0) return `${start} ${files}.`;
    if (uploads === 0) {
        if (scanned === 0) return `${start} ${requests}, all above a limit.`;
        if (limited === 0) return `${start} ${requests}, all from scanners.`;
        return `${start} ${requests}: ${formatNumber(scanned)} from scanners and ${formatNumber(limited)} to look at.`;
    }
    if (scanned === 0) return `${start} ${requests} and ${files} to look at.`;
    if (limited === 0) return `${start} ${requests}, all from scanners, and ${files} to look at.`;
    return `${start} ${requests} and ${files}. Of the requests, ${formatNumber(scanned)} came from scanners and ${formatNumber(limited)} ${limited === 1 ? 'was' : 'were'} above a limit.`;
}

const today = (at: string, now: number) => new Date(at).getTime() >= startOfToday(now);

/** "1,265 tries since 09:00, from 3 addresses. In 7 days of Watch it was 46." */
export function alertFacts({ check, since, refused, addresses, before, before_days }: ProtectionAlert, now: number) {
    const from = today(since, now) ? formatTime(since) : formatNear(since, new Date(now));
    const usual =
        before_days > 0 ? ` In the ${plural(before_days, 'day')} before, it was ${formatNumber(before)}.` : '';
    return `${countOf(check, refused)} since ${from}, from ${plural(addresses, 'address', 'addresses')}.${usual}`;
}

const REASONS: Record<ScannerCheck, string> = {
    wordpress: 'Your site does not use WordPress.',
    secret_files: 'Nobody may read these.',
    database_tools: 'Your site has no such page.',
};

/** Why a check stops them. Addresses and files come from the server, so they can be missing. */
export function reasonFor(
    check: ProtectionCheck,
    protection: SiteProtection,
    line?: ProtectionLine,
    files: RefusedFile[] = [],
): string {
    const { limits } = protection;
    if (check === 'uploads') return reasonOf(files, line?.count ?? 0);
    if (check !== 'sign_in' && check !== 'site') return REASONS[check];
    const from =
        line && line.address_count > 0
            ? ` from ${line.address_count === 1 ? line.addresses[0] : plural(line.address_count, 'address', 'addresses')}`
            : ' from one visitor';
    const counted = check === 'sign_in' && onlyWatches(protection) ? ' Only counted, not refused.' : '';
    return `More than ${formatNumber(limits[check].per_minute)} in a minute${from}.${counted}`;
}

const clock = (hour: number) => `${String(hour).padStart(2, '0')}:00`;

/** Whether it comes at the same hours of working days, as people of an office do. */
const likeAnOffice = ({ hours, weekend }: ProtectionQuestion) => !weekend && hours.length > 0 && hours.length <= 2;

/** What the server saw of the one address that a limit would refuse most. The address stands between the two. */
export function askAbout(question: ProtectionQuestion): { before: string; after: string } {
    const { check, count, hours } = question;
    const what = check === 'sign_in' ? `sign-in ${wordOf(check, count)}` : `${wordOf(check, count)} above the limit`;
    return {
        before: `${formatNumber(count)} ${what} came from one address, `,
        after: likeAnOffice(question)
            ? ` ${hours.length === 1 ? 'Always around' : 'Around'} ${hours.map(clock).join(' and ')}, never at the weekend. That looks like an office where many people share one address.`
            : ' An office or a mobile network can share one address, so it may be many people.',
    };
}

/** Every day between two, such as 2026-12-18, also those on which the address did not come. */
export function questionDays({ days }: ProtectionQuestion, first: string, last: string) {
    const start = new Date(`${first}T12:00:00Z`).getTime();
    const length = Math.round((new Date(`${last}T12:00:00Z`).getTime() - start) / DAY) + 1;
    return Array.from({ length }, (_, at) => {
        const day = new Date(start + at * DAY).toISOString().slice(0, 10);
        return { day, count: days.find((one) => one.day === day)?.count ?? 0 };
    });
}

/** The smallest step that lets the busiest of them through, or the next one. */
export function stepFor(steps: number[], now: number, most: number): number {
    return steps.find((step) => step > now && step >= most) ?? steps.at(-1) ?? now;
}
