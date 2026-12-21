import { describe, expect, it } from 'vitest';

import { stripAnsi, tokenize, tokensFor } from './logTokens';

const tones = (line: string) =>
    tokenize(line)
        .filter((t) => t.tone)
        .map((t) => [t.text, t.tone]);

describe('log colours', () => {
    it('colours levels, methods, statuses, durations, urls and keys', () => {
        const found = tones('2026-12-21T10:47:16Z ERROR GET /up 500 in 120ms url=https://shop.test/x user="ann"');
        expect(found).toContainEqual(['2026-12-21T10:47:16Z', 'text-code-muted']);
        expect(found).toContainEqual(['ERROR', 'text-danger-fg font-medium']);
        expect(found).toContainEqual(['GET', 'text-accent-fg font-medium']);
        expect(found).toContainEqual(['500', 'text-danger-fg']);
        expect(found).toContainEqual(['120ms', 'text-done-fg']);
        expect(found).toContainEqual(['url', 'text-code-muted']);
        expect(found).toContainEqual(['https://shop.test/x', 'text-info-fg']);
        expect(found).toContainEqual(['"ann"', 'text-success-fg']);
    });

    it('leaves plain numbers alone without an HTTP context', () => {
        expect(tones('Processed 404 records')).toEqual([]);
    });

    it('keeps the text intact', () => {
        const line = 'WARN cache miss key=user:1 took 3.5s "quoted \\" text"';
        expect(
            tokenize(line)
                .map((t) => t.text)
                .join(''),
        ).toBe(line);
    });

    it('reads the app own ANSI colours and drops the codes', () => {
        const line = '\x1b[31mfailed\x1b[0m done';
        expect(
            tokenize(line)
                .map((t) => t.text)
                .join(''),
        ).toBe('failed done');
        expect(tones(line)).toContainEqual(['failed', 'text-danger-fg']);
        expect(stripAnsi(line)).toBe('failed done');
    });

    it('caches by line and skips very long lines', () => {
        expect(tokensFor('INFO hi')).toBe(tokensFor('INFO hi'));
        expect(tokensFor(`ERROR ${'x'.repeat(5000)}`)).toHaveLength(1);
    });
});
