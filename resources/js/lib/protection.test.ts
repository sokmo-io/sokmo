import { expect, it } from 'vite-plus/test';

import type { ProtectionHour, ProtectionLine, ProtectionQuestion, SiteProtection } from '@/types/models';

import {
    alertFacts,
    askAbout,
    countsFrom,
    joinLines,
    protectionLook,
    questionDays,
    sayFarMore,
    sayLimit,
    stepFor,
    stepFrom,
    sumSince,
    watchDay,
    watchFound,
} from './protection';

const now = new Date(2026, 11, 25, 10, 30).getTime();
const at = (hours: number) => new Date(now - hours * 3_600_000).toISOString();
const limit = { on: true, per_minute: 5, steps: [3, 5, 10] };
const site: SiteProtection = {
    mode: 'on',
    since: at(240),
    web_server: 'nginx',
    watch: null,
    scanners: { on: true, has: [] },
    limits: {
        on: true,
        needs: null,
        behind: null,
        sign_in: { ...limit, path: '/login', only_watches: false, unseen: null },
        site: limit,
    },
    uploads: { on: true, arrive: { on: true, needs: null }, open: { on: true } },
    hours: [],
    counted_at: null,
    allowed: [],
    alert: null,
};

it('says what a limit means', () => {
    expect(sayLimit(5)).toBe('5 at once, then one every 12 seconds');
    expect(sayLimit(45)).toBe('45 at once, then 3 every 4 seconds');
    expect(sayLimit(60)).toBe('60 at once, then one every second');
    expect(sayLimit(300)).toBe('300 at once, then 5 every second');
    expect(sayLimit(6000)).toBe('6,000 at once, then 100 every second');
});

it('goes from step to step, also from a value between two of them', () => {
    const steps = [3, 5, 10, 15];
    expect(stepFrom(steps, 5, true)).toBe(10);
    expect(stepFrom(steps, 5, false)).toBe(3);
    expect(stepFrom(steps, 7, true)).toBe(10);
    expect(stepFrom(steps, 7, false)).toBe(5);
    expect(stepFrom(steps, 15, true)).toBe(15);
    expect(stepFor(steps, 5, 12)).toBe(15);
    expect(stepFor(steps, 5, 0)).toBe(10);
    expect(stepFor(steps, 5, 99)).toBe(15);
});

it('adds up the hours of today, and of the whole watch', () => {
    const hours: ProtectionHour[] = [
        { at: at(1), through: 100, wordpress: 4 },
        { at: at(3), through: 50, sign_in: 2 },
        { at: at(30), through: 900, wordpress: 40 },
    ];
    expect(sumSince(hours, countsFrom(site, now))).toMatchObject({ through: 150, stopped: 6, wordpress: 4, site: 0 });
    const watch = { started_at: at(48), ends_at: at(-120), over: false };
    expect(sumSince(hours, countsFrom({ ...site, mode: 'watch', watch }, now)).stopped).toBe(46);
    // Turned on two hours ago: what Watch counted before was not refused.
    expect(sumSince(hours, countsFrom({ ...site, since: at(1.5) }, now)).stopped).toBe(4);
    expect(sumSince([{ at: at(1), through: null, wordpress: 1 }], 0)).toMatchObject({ through: null, stopped: 1 });
    expect(sumSince([], 0)).toMatchObject({ through: 0, stopped: 0 });
});

it('joins the two lines of a check, of which one is refused in every mode', () => {
    const line = (more: Partial<ProtectionLine>): ProtectionLine => ({
        check: 'wordpress',
        paths: ['/wp-login.php'],
        count: 100,
        addresses: ['203.0.113.1', '203.0.113.2'],
        address_count: 30,
        last: at(2),
        always: true,
        allow: null,
        ...more,
    });
    const allow = { what: 'pages', check: 'wordpress' } as const;
    const pages = line({
        paths: ['/wp-admin/'],
        count: 21,
        addresses: ['203.0.113.2'],
        last: at(1),
        always: false,
        allow,
    });
    const secret = line({ check: 'secret_files', paths: ['/.env'] });
    expect(joinLines([secret, line({}), pages])).toEqual([
        {
            check: 'wordpress',
            paths: ['/wp-login.php', '/wp-admin/'],
            count: 121,
            addresses: ['203.0.113.1', '203.0.113.2'],
            address_count: 30,
            last: at(1),
            always: false,
            still: ['/wp-login.php'],
            allow,
        },
        secret,
    ]);
});

it('counts the days of a watch, and stays on the last one', () => {
    const watch = (hours: number) => ({ started_at: at(hours), ends_at: at(hours - 168), over: false });
    expect(watchDay(watch(0), now)).toEqual({ day: 1, days: 7 });
    expect(watchDay(watch(60), now)).toEqual({ day: 3, days: 7 });
    expect(watchDay(watch(400), now)).toEqual({ day: 7, days: 7 });
});

it('says the state in a few words', () => {
    const label = (more: Partial<SiteProtection>) => protectionLook({ ...site, ...more }, now).label;
    const watch = { started_at: at(60), ends_at: at(-108), over: false };
    const alert = { check: 'sign_in' as const, since: at(1), refused: 1, addresses: 1, before: 0, before_days: 0 };
    expect(label({ mode: 'off' })).toBe('Off');
    expect(label({ mode: 'off', needs_agent: 'This needs a newer one.' })).toBe('Off');
    expect(label({ mode: 'off', off_waits: true })).toBe('Waits for its server');
    expect(label({ mode: 'off', held: true })).toBe('Needs a look');
    expect(label({ held: true })).toBe('Needs a look');
    expect(label({ mode: 'watch', watch })).toBe('Watch, day 3 of 7');
    expect(label({ mode: 'watch', watch: { ...watch, over: true } })).toBe('Watch is over');
    expect(label({ alert })).toBe('Sign-in needs a look');
    expect(label({ limits: { ...site.limits, needs: 'nginx' } })).toBe('On, one check waits');
    expect(label({})).toBe('On');
    expect(label({ needs_agent: 'This needs a newer one.' })).toBe('Waits for its server');
});

it('says what Watch found', () => {
    const found = (scanned: number, limited: number) =>
        watchFound({ ...sumSince([], 0), wordpress: scanned, sign_in: limited, stopped: scanned + limited });
    expect(found(0, 0)).toBe('Watch is over. It would have refused nobody.');
    expect(found(1, 0)).toBe('Watch is over. It would have refused 1 request, all from scanners.');
    expect(found(0, 46)).toBe('Watch is over. It would have refused 46 requests, all above a limit.');
    expect(found(1158, 46)).toBe(
        'Watch is over. It would have refused 1,204 requests: 1,158 from scanners and 46 to look at.',
    );
});

it('compares an alert only with days that were counted', () => {
    const alert = {
        check: 'sign_in' as const,
        since: at(1.5),
        refused: 1265,
        addresses: 3,
        before: 46,
        before_days: 7,
    };
    expect(alertFacts(alert, now)).toBe('1,265 tries since 09:00, from 3 addresses. In the 7 days before, it was 46.');
    expect(alertFacts({ ...alert, addresses: 1, before: 0, before_days: 0 }, now)).toBe(
        '1,265 tries since 09:00, from 1 address.',
    );
});

it('calls an address an office only when it comes like one', () => {
    const question: ProtectionQuestion = {
        check: 'sign_in',
        address: '203.0.113.80',
        count: 46,
        days: [{ day: '2026-12-18', count: 9 }],
        hours: [9],
        weekend: false,
    };
    expect(askAbout(question).after).toContain('Always around 09:00, never at the weekend.');
    expect(askAbout({ ...question, hours: [9, 14] }).after).toContain('Around 09:00 and 14:00');
    expect(askAbout({ ...question, weekend: true }).after).not.toContain('looks like an office');
    expect(askAbout({ ...question, hours: [1, 2, 3, 4] }).after).not.toContain('looks like an office');
    expect(askAbout({ ...question, check: 'site' }).before).toContain('46 requests above the limit');
    expect(questionDays(question, '2026-12-17', '2026-12-24').map(({ count }) => count)).toEqual([
        0, 9, 0, 0, 0, 0, 0, 0,
    ]);
});

it('counts refused files apart from requests', () => {
    const sums = sumSince([{ at: at(0), through: 1, wordpress: 2, uploads: 3 }], 0);
    expect(sums).toMatchObject({ through: 1, stopped: 2, uploads: 3 });
    const hour = (more: Partial<ProtectionHour>) => watchFound(sumSince([{ at: at(0), through: 9, ...more }], 0));
    expect(hour({ uploads: 1 })).toBe('Watch is over. It would have refused 1 file.');
    expect(hour({ wordpress: 9, sign_in: 3, uploads: 3 })).toBe(
        'Watch is over. It would have refused 12 requests and 3 files. Of the requests, 9 came from scanners and 3 were above a limit.',
    );
    expect(hour({ sign_in: 3, uploads: 3 })).toBe(
        'Watch is over. It would have refused 3 requests and 3 files to look at.',
    );
    expect(hour({ wordpress: 9, uploads: 3 })).toBe(
        'Watch is over. It would have refused 9 requests, all from scanners, and 3 files to look at.',
    );
    expect(hour({ wordpress: 9 })).toBe('Watch is over. It would have refused 9 requests, all from scanners.');
});

it('adds up the files of all hours', () => {
    const files = { reached: 10, scripts: 2, unchecked: 1, at_least: false };
    const hours = [
        { at: at(0), through: 9, uploads: 3, files },
        { at: at(1), through: 9 },
        { at: at(2), through: 9, files: { ...files, at_least: true } },
    ];
    expect(sumSince(hours, 0)).toMatchObject({
        uploads: 3,
        stopped: 0,
        files: { reached: 20, scripts: 4, unchecked: 2, at_least: true },
    });
});

it('does not call an alert about files a limit', () => {
    const alert = { check: 'uploads' as const, since: at(1), refused: 64, addresses: 3, before: 2, before_days: 7 };
    expect(sayFarMore('uploads', 'shop.example.com')).toBe(
        'Protection of shop.example.com refuses far more files than usual',
    );
    expect(sayFarMore('site')).toBe('The limit of the whole site refuses far more than usual');
    expect(protectionLook({ ...site, alert }, now).label).toBe('Uploads need a look');
    expect(alertFacts(alert, now)).toBe('64 files since 09:30, from 3 addresses. In the 7 days before, it was 2.');
});
