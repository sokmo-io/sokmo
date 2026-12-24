import { expect, test } from 'vite-plus/test';
import { lineKind, logKind } from './logKind';

test.each([
    // Laravel for PHP
    ['err', '[2026-12-24 10:00:00] production.CRITICAL: Disk is full'],
    ['err', '[2026-12-24 10:00:00] production.EMERGENCY: Unable to create configured logger'],
    ['err', '[2026-12-24T10:00:00.123456+08:00] local.ALERT: No stock'],
    ['err', '@1766541600 [2026-12-24 10:00:00] production.ERROR: Undefined array key "weight"'],
    ['warn', '[2026-12-24 10:00:00] production.WARNING: Retry after an error'],
    ['info', '[2026-12-24 10:00:00] production.INFO: Sent the error report'],
    ['info', '[2026-12-24 10:00:00] production.NOTICE: Someone saw the error page'],
    ['info', '[2026-12-24 10:00:00] production.DEBUG: no error'],
    // Rust and Go
    ['err', '2026-12-24T10:00:00.123Z ERROR shop::cart: no such row'],
    ['info', '2026-12-24T10:00:00.123Z  INFO shop::cart: no error'],
    ['info', '2026-12-24 10:00:00 INFO no error'],
    ['warn', 'time=2026-12-24T10:00:00Z level=WARN msg="an error, tried again"'],
    ['err', '{"level":"error","message":"no such row"}'],
    ['err', "thread 'main' panicked at src/cart.rs:12:5:"],
    // The server's programs
    ['err', '2026/12/24 10:00:00 [crit] 12#12: *4 connect() failed'],
    ['info', '2026/12/24 10:00:00 [notice] 12#12: signal process started'],
    ['err', '2026-12-24 10:00:00.123 UTC [812] shop@shop FATAL:  password authentication failed'],
    // Requests
    ['info', 'GET /help/error 200 in 5 ms'],
    ['info', 'GET /error 404 in 2 ms'],
    ['err', 'POST /orders 502 in 30 ms'],
    // Without a level
    ['err', 'Error: connect ECONNREFUSED'],
    ['info', 'alerts are on'],
    ['info', 'Alert sent to Ana'],
    ['info', 'Critical stock was counted'],
    ['info', '[Notice] error page'],
    ['warn', 'warning: unused import'],
    ['info', 'debug the error page'],
    ['info', ''],
])('%s: %s', (kind, line) => {
    expect(logKind(line)).toBe(kind);
});

test('the journal makes a line worse, never better', () => {
    expect(lineKind({ msg: 'started', level: 'warn' })).toBe('warn');
    expect(lineKind({ msg: 'started', level: 'err' })).toBe('err');
    expect(lineKind({ msg: 'ERROR no such row', level: 'warn' })).toBe('err');
});
