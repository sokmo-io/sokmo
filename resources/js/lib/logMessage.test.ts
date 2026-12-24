import { describe, expect, it } from 'vite-plus/test';

import { goesOn, isSkipped, messageOf, sameKey, skippedText } from '@/lib/logMessage';
import type { LogLine } from '@/types/models';

const err = (msg: string): Pick<LogLine, 'kind' | 'msg'> => ({ kind: 'err', msg });
const textOf = (msg: string) =>
    messageOf(err(msg))
        .pieces.map(({ text }) => text)
        .join('');
const key = (msg: string) => messageOf(err(msg)).key;

describe('sameKey', () => {
    it('is the same for lines that differ by numbers alone', () => {
        expect(sameKey(err('try 3 of 15'))).toBe(sameKey(err('try 14 of 15')));
        expect(sameKey(err('try 3 of 15'))).not.toBe(sameKey({ kind: 'warn', msg: 'try 3 of 15' }));
        // The number in front is the worker that said it.
        expect(sameKey(err('@1 done'))).not.toBe(sameKey(err('@2 done')));
    });
});

describe('what a line says', () => {
    it.each([
        // Laravel for PHP
        [
            '[2026-12-24 14:02:11] production.ERROR: Payment for order 4410 failed {"exception":"[object] (App\\\\Exceptions\\\\PaymentFailed(code: 0): Payment for order 4410 failed at /srv/app/Pay.php:41)',
            'Payment for order 4410 failed',
            'PaymentFailed',
        ],
        ['[2026-12-24T14:02:11.123456+00:00] local.WARNING: Slow query {"ms":812}', 'Slow query', null],
        // Rust
        [
            '2026-12-24T14:02:11.482913Z ERROR shop::payments: card declined order=4410',
            'card declined order=4410',
            'shop::payments',
        ],
        [
            '2026-12-24T14:02:11Z  WARN request{method=GET path=/a}:query{id=7}: sqlx::query: slow statement',
            'slow statement',
            'sqlx::query',
        ],
        ["thread 'main' panicked at src/main.rs:4:5:", "thread 'main' panicked at src/main.rs:4:5:", null],
        // Go
        ['2026/12/24 14:02:11 ERROR dial tcp: i/o timeout', 'dial tcp: i/o timeout', null],
        ['time=2026-12-24T14:02:11Z level=ERROR msg="job failed" err="no route"', 'job failed: no route', null],
        // JSON
        ['{"level":"error","message":"no stock","sku":"A-1"}', 'no stock', null],
        [
            '{"timestamp":"2026-12-24T14:02:11Z","level":"ERROR","fields":{"message":"no stock"},"target":"shop::stock"}',
            'no stock',
            'shop::stock',
        ],
        ['{"level":50,"msg":"failed","err":{"message":"no route"}}', 'failed', null],
        ['{"level":"error","message":"cut in the mid', 'cut in the mid', null],
        // Servers
        [
            '2026/12/24 14:02:11 [error] 812#812: *99 connect() failed (111: refused)',
            'connect() failed (111: refused)',
            null,
        ],
        ['2026-12-24 14:02:11.482 UTC [812] app@shop ERROR:  deadlock detected', 'deadlock detected', null],
        ['no answer  http.log.error  {"status":502}', 'no answer', 'http.log.error'],
        // Colours and the number of a worker
        ['@2 \u001b[31mERROR\u001b[0m disk is full', 'disk is full', null],
        // Nothing to take away
        ['error', 'error', null],
        ['ERROR: ', 'ERROR:', null],
        ['<b>Fatal</b> & "quoted"', '<b>Fatal</b> & "quoted"', null],
    ])('%s', (msg, text, from) => {
        expect(textOf(msg)).toBe(text);
        expect(messageOf(err(msg)).from).toBe(from);
    });
});

describe('which messages are the same', () => {
    it.each([
        ['numbers', 'timeout after 30 s, try 1', 'timeout after 5.5 s, try 12'],
        ['UUIDs', 'job 0b6f6c1e-8a52-4a0e-9d3b-5d0c0a4b7a11 failed', 'job 9f6f6c1e-8a52-4a0e-9d3b-5d0c0a4b7aff failed'],
        ['short hashes', 'commit b7e21d0 not found', 'commit 1a2b3c4 not found'],
        ['ULIDs', 'order 01HZX3K9T0V7Q2M8N4B6C5D1EF gone', 'order 01J0X3K9T0V7Q2M8N4B6C5D1EG gone'],
        ['IPv4 with a port', 'refused by 203.0.113.7:5432', 'refused by 198.51.100.24:6379'],
        ['IPv4 and IPv6', 'refused by 203.0.113.7', 'refused by 2001:db8::7'],
        ['mail addresses', 'no mailbox ana@example.com', 'no mailbox b.c+d@mail.example.org'],
        ['dates', 'expired at 2026-12-24T10:00:00Z', 'expired at 2025-01-02 03:04:05.123'],
        ['quoted names', 'Undefined array key "total"', 'Undefined array key "vat"'],
        ['times in front', '2026/12/24 14:02:11 broken pipe', '2026/12/24 15:09:59 broken pipe'],
        ['workers', '@1 broken pipe', '@4 broken pipe'],
        ['formats', '[2026-12-24 14:02:11] production.ERROR: no stock', '{"level":"error","message":"no stock"}'],
    ])('%s do not tell them apart', (_, a, b) => expect(key(a)).toBe(key(b)));

    it.each([
        ['words', 'connection refused', 'connection reset'],
        ['an apostrophe is no quote', "can't read the user's file", "can't read the owner's file"],
        ['a word of hex letters', 'decade failed', 'facade failed'],
    ])('%s do', (_, a, b) => expect(key(a)).not.toBe(key(b)));

    it('never tells lines apart that the viewer folds', () => {
        for (const [a, b] of [
            ['ERROR try 3 of 15', 'ERROR try 4 of 15'],
            ['id a1b2c3d failed 7', 'id a9b2c3d failed 81'],
            ['from 10.0.0.1 in 3ms', 'from 10.0.0.25 in 41ms'],
            ['at 2026-12-24 10:00:00 "job 7"', 'at 2026-12-25 11:30:09 "job 12"'],
        ]) {
            expect(sameKey(err(a))).toBe(sameKey(err(b)));
            expect(key(a)).toBe(key(b));
        }
    });

    it('reads a long line in no time', () => {
        const start = performance.now();
        for (const part of ['a', '1.', 'a:', '"', "' ", 'x@', '{', 'a{b=', '\\', 'a::', '1a', '  ', '#']) {
            messageOf(err(part.repeat(20_000)));
            goesOn(part.repeat(20_000));
        }
        expect(performance.now() - start).toBeLessThan(250);
    });
});

describe('goesOn', () => {
    it.each([
        '#0 /srv/app/Http/Kernel.php(141): App\\Http\\Kernel->handle()',
        '#12 {main}',
        '[stacktrace]',
        '"} ',
        '   4: core::panicking::panic_fmt',
        '             at /rustc/90b3/library/core/src/panicking.rs:75:14',
        '    at Object.<anonymous> (/srv/app/index.js:10:15)',
        '\tat com.example.Shop.pay(Shop.java:41)',
        'Caused by:',
        'stack backtrace:',
        'note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace',
        'goroutine 18 [running]:',
        'main.(*Shop).pay(0xc000012345, 0x1)',
        '\t/srv/app/main.go:41 +0x1d',
        '    indented under it',
    ])('is one with the message before it: %s', (msg) => expect(goesOn(msg)).toBe(true));

    it.each([
        'ERROR at the start',
        'Processed App\\Jobs\\Send (12ms)',
        'GET /orders 500',
        '',
        '12: too many',
        'at last it works',
        '#general was removed',
    ])('is a message of its own: %s', (msg) => expect(goesOn(msg)).toBe(false));
});

it('knows its own words about lines that were left out', () => {
    expect(isSkipped(skippedText('1,204 lines'))).toBe(true);
    expect(isSkipped(skippedText('1 line'))).toBe(true);
    expect(isSkipped('3 lines skipped')).toBe(false);
});
