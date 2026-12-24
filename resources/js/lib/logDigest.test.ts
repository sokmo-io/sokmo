import { describe, expect, it } from 'vite-plus/test';

import {
    clockOf,
    countedOver,
    deployMarks,
    digestOf,
    isLong,
    linesIn,
    marksIn,
    newError,
    newsOf,
    shownMessage,
    stripOf,
    whenOf,
} from '@/lib/logDigest';
import type { LogLine } from '@/types/models';

const start = new Date(2026, 11, 24, 13, 0, 0).getTime();
const minute = 60_000;
const line = (minutes: number, msg: string, kind: LogLine['kind'] = 'info'): LogLine => ({
    t: new Date(start + minutes * minute).toISOString(),
    msg,
    kind,
});
const numbered = (lines: LogLine[], from = 1) => lines.map((line, i) => ({ ...line, n: from + i }));
const quiet = (count: number, every = 1) => Array.from({ length: count }, (_, i) => line(i * every, `GET /${i} 200`));
const shown = (lines: LogLine[], kind = 0) =>
    shownMessage(digestOf(lines).kinds[kind].messages)
        .map(({ text, differs }) => (differs ? `<${text}>` : text))
        .join('');

describe('digestOf', () => {
    it('counts each message once, errors first and then by how often', () => {
        const digest = digestOf(
            numbered(
                [
                    line(0, 'started'),
                    line(1, 'WARN slow query 812 ms', 'warn'),
                    line(2, 'WARN slow query 90 ms', 'warn'),
                    line(3, 'ERROR order 7 failed', 'err'),
                    line(4, 'WARN slow query 1204 ms', 'warn'),
                    line(5, 'ERROR no route', 'err'),
                    line(6, 'ERROR no route', 'err'),
                ],
                101,
            ),
        );
        expect(digest).toMatchObject({ total: 7, errors: 3, warnings: 3 });
        expect(digest.kinds.map(({ level, messages, lines }) => [level, messages.length, lines])).toEqual([
            ['err', 2, [106, 107]],
            ['err', 1, [104, 104]],
            ['warn', 3, [102, 105]],
        ]);
    });

    it('takes a stack trace as a part of its error', () => {
        const lines = [
            line(0, '[2026-12-24 13:00:00] production.ERROR: No stock {"exception":"[object] (App\\\\NoStock(', 'err'),
            line(0, '[stacktrace]'),
            line(0, '#0 /srv/app/Error.php(12): App\\Error->fail()', 'err'),
            line(0, '#1 {main}'),
            line(0, '"} '),
            line(1, 'GET / 200'),
        ];
        const digest = digestOf(lines);
        expect(digest).toMatchObject({ errors: 1, warnings: 0 });
        const { key } = digest.kinds[0];
        expect(digest.owners).toEqual([key, key, key, key, key, null]);
        expect(digest.levels).toEqual(['err', null, null, null, null, 'other']);
        const { only, counts } = linesIn({ type: 'message', key }, lines, digest);
        expect([...only]).toEqual([1, 2, 3, 4, 5]);
        expect(counts).toEqual({ all: 5, warn: 0, err: 1 });
    });

    it('keeps what a Rust panic says with the line that says where', () => {
        const lines = [
            line(0, "thread 'main' panicked at src/pay.rs:41:9:", 'err'),
            line(0, 'called `Option::unwrap()` on a `None` value'),
            line(0, 'note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace'),
            line(0, 'listening'),
        ];
        const digest = digestOf(lines);
        expect(digest.errors).toBe(1);
        expect(digest.levels).toEqual(['err', null, null, 'other']);
    });

    it('keeps the messages of two workers apart', () => {
        const lines = [
            line(0, "@1 thread 'main' panicked at src/jobs.rs:12:5:", 'err'),
            line(0, '@2 ERROR Payment could not be saved', 'err'),
            line(0, '@1 missing order number'),
            line(0, '@2 #0 /app/Pay.php(12): save()'),
            line(0, '@1 #0 /app/Jobs.php(12): run()'),
        ];
        const digest = digestOf(lines);
        expect(digest.errors).toBe(2);
        const [first, second] = [digest.owners[0]!, digest.owners[1]!];
        expect(digest.owners).toEqual([first, second, first, second, first]);
        expect([...linesIn({ type: 'message', key: first }, lines, digest).only]).toEqual([1, 3, 5]);
    });

    it('starts a new message at a line with its own level, also after a panic', () => {
        const lines = [
            line(0, "thread 'main' panicked at src/jobs.rs:12:5:", 'err'),
            line(0, '2026-12-24T13:00:00Z ERROR shop::pay: Payment could not be saved', 'err'),
        ];
        expect(digestOf(lines).errors).toBe(2);
    });

    it('does not count what the page says about lines it left out', () => {
        expect(digestOf([line(0, '… 12 lines skipped here …', 'warn')])).toMatchObject({ warnings: 0, kinds: [] });
    });

    it('gives a line without a readable time the one of the line before it', () => {
        const lines = [line(0, 'a'), { ...line(1, 'b'), t: 'nonsense' }, line(2, 'c')];
        expect(digestOf(lines).times).toEqual([start, start, start + 2 * minute]);
        expect(digestOf([{ ...line(0, 'a'), t: '' }]).span).toBeNull();
        expect(digestOf([]).span).toBeNull();
    });
});

describe('shownMessage', () => {
    it('marks only the parts that differ', () => {
        expect(shown([line(0, 'try 3 of 15', 'err'), line(1, 'try 14 of 15', 'err')])).toBe('try <3 to 14> of 15');
        expect(shown([line(0, 'try 3 of 15', 'err')])).toBe('try 3 of 15');
    });
    it('says names, addresses and IDs in few words', () => {
        const all = (...msgs: string[]) => shown(msgs.map((msg, i) => line(i, msg, 'err')));
        expect(all('key "vat" missing', 'key "total" missing')).toBe('key <"vat" or "total"> missing');
        expect(all('key "a" missing', 'key "b" missing', 'key "c" missing')).toBe('key <"a" and 2 more> missing');
        expect(all('no answer from 203.0.113.7', 'no answer from 203.0.113.8')).toBe('no answer from <2 addresses>');
        expect(all('commit b7e21d0 gone', 'commit 1a2b3c4 gone')).toBe('commit <2 IDs> gone');
        expect(all('until 2026-12-24', 'until 2026-12-25')).toBe('until <2 dates>');
        // Not an amount, so there is no lowest one.
        expect(all('version 1.2.3', 'version 1.2.4')).toBe('version <1.2.3 or 1.2.4>');
    });
});

describe('stripOf', () => {
    it('counts by level in bars of a round length', () => {
        const strip = stripOf(digestOf([...quiet(60), line(59, 'ERROR no', 'err')]), 60)!;
        expect(strip.step).toBe(minute);
        expect(strip.bars).toHaveLength(60);
        expect(strip.bars[59]).toEqual({ from: start + 59 * minute, err: 1, warn: 0, other: 1 });
        const phone = stripOf(digestOf(quiet(60)), 30)!;
        expect(phone.step).toBe(2 * minute);
        expect(phone.bars.every(({ other }) => other === 2)).toBe(true);
    });
    it('is not there for few lines, for one moment or without times', () => {
        expect(stripOf(digestOf(quiet(3)), 60)).toBeNull();
        expect(stripOf(digestOf(quiet(300, 0)), 60)).toBeNull();
        expect(stripOf(digestOf(quiet(300).map((line) => ({ ...line, t: '?' }))), 60)).toBeNull();
        expect(isLong(digestOf(quiet(3)))).toBe(false);
    });
    it('has room for years', () => {
        const strip = stripOf(digestOf([line(-60 * 24 * 365 * 40, 'old'), ...quiet(60)]), 60)!;
        expect(strip.bars.length).toBeLessThanOrEqual(60);
    });
});

it('says when in equal parts', () => {
    expect(whenOf([0, 1, 50, 100, NaN], [0, 100], 4)).toEqual([2, 0, 1, 1]);
    expect(whenOf([5], [5, 5], 3)).toEqual([1, 0, 0]);
});

it('finds the lines of a part of the time', () => {
    const lines = numbered([...quiet(5), line(3, 'ERROR no', 'err')], 40);
    const part = { type: 'time', from: start + 3 * minute, to: start + 4 * minute } as const;
    const { only, counts } = linesIn(part, lines, digestOf(lines));
    expect([...only]).toEqual([43, 45]);
    expect(counts).toEqual({ all: 2, warn: 0, err: 1 });
});

describe('the banner', () => {
    const often = (from: number, count: number) =>
        Array.from({ length: count }, (_, i) => line(from + i, `ERROR order ${i} failed`, 'err'));
    const news = (lines: LogLine[]) => newError(digestOf(lines));

    it('is there for an error that is new and came often', () => {
        const digest = digestOf([...quiet(54), ...often(54, 6)]);
        const kind = newError(digest)!;
        const text = newsOf(digest, kind, [
            { at: start + 53 * minute, sha: 'b7e21d0' },
            { at: start + 58 * minute, sha: 'aaaaaaa' },
        ]);
        expect(text.title).toBe(`One error came 6 times since ${clockOf(digest.span)(start + 54 * minute)}.`);
        expect(text.text).toBe(
            `It is not in the 54 minutes before that. A deploy went live about 1 minute earlier. Counted in ${countedOver(digest)}.`,
        );
        expect(countedOver(digest)).toBe(`the last 60 lines, from ${clockOf(digest.span)(start)}`);
        expect(newsOf(digest, kind, [{ at: start, sha: 'b7e21d0' }]).text).not.toContain('deploy');
    });
    it('says until when for an error that has stopped', () => {
        const digest = digestOf([...quiet(54), ...often(54, 6), line(120, 'GET / 200')]);
        expect(newsOf(digest, newError(digest)!, []).title).toMatch(/^One error came 6 times between .+ and .+\.$/);
    });
    it('is not there when it would not help', () => {
        expect(news([...quiet(54), ...often(54, 4)])).toBeNull();
        expect(news([...often(0, 1), ...quiet(54), ...often(54, 6)])).toBeNull();
        expect(news(often(0, 60))).toBeNull();
        expect(news([...quiet(54), ...often(54, 6).map((line) => ({ ...line, kind: 'warn' as const }))])).toBeNull();
        expect(news([...quiet(54), ...often(54, 6)].map((line) => ({ ...line, t: '' })))).toBeNull();
    });
});

describe('deploys', () => {
    const deploy = (status: 'succeeded' | 'failed', minutes: number, sha: string) => ({
        status,
        sha,
        // Asked for 12 minutes before.
        created_at: new Date(start + (minutes - 12) * minute).toISOString(),
        duration_ms: minute,
        live_at: status === 'succeeded' ? new Date(start + minutes * minute).toISOString() : undefined,
    });
    it('marks the moment they went live, and only then', () => {
        const marks = deployMarks([deploy('succeeded', 11, 'b7e21d0'), deploy('failed', 20, 'aaaaaaa')]);
        expect(marks).toEqual([{ at: start + 11 * minute, sha: 'b7e21d0' }]);
    });
    it('names a deploy that went live before the error, and not one that still waited', () => {
        const lines = [...quiet(54), ...Array.from({ length: 6 }, (_, i) => line(54 + i, 'ERROR no table', 'err'))];
        const digest = digestOf(lines);
        const said = (minutes: number) =>
            newsOf(digest, newError(digest)!, deployMarks([deploy('succeeded', minutes, 'b7e21d0')])).text;
        expect(said(54 - 2 / 60)).toContain('A deploy went live');
        expect(said(56)).not.toContain('deploy');
    });
    it('keeps the newest of two that would lie on each other', () => {
        const strip = stripOf(digestOf(quiet(60)), 60)!;
        const at = (minutes: number) => ({ at: start + minutes * minute, sha: String(minutes) });
        expect(marksIn([at(-5), at(10), at(11), at(40), at(70)], strip, 0.05).map(({ sha }) => sha)).toEqual([
            '40',
            '11',
        ]);
    });
});

it('writes the day only when the log has more than one', () => {
    const at = start + 5 * minute;
    expect(clockOf([start, at])(at)).toMatch(/^\d\d:\d\d( [AP]M)?$/);
    expect(clockOf([start - 1440 * minute, at])(at).length).toBeGreaterThan(8);
});

it('counts 2,000 lines again in a few milliseconds', () => {
    const lines = Array.from({ length: 2000 }, (_, i) =>
        line(i / 20, `2026-12-24T13:00:00Z ERROR shop::pay: order ${i} of 203.0.113.${i % 250} failed`, 'err'),
    );
    digestOf(lines);
    const start = performance.now();
    for (let i = 0; i < 20; i++) digestOf(lines.slice());
    expect((performance.now() - start) / 20).toBeLessThan(10);
});
