import { describe, expect, it } from 'vite-plus/test';

import { looksLikeEnv, readEnv } from './env';

const values = (text: string) => Object.fromEntries(readEnv(text).entries.map(({ key, value }) => [key, value]));

describe('readEnv', () => {
    it('reads keys, comments, blank lines and export', () => {
        expect(
            values(
                '\uFEFF# App\r\nAPP_NAME=Shop\r\n\r\n  export APP_ENV = production  # live\nCOLOR=a#b\nTAG= #none\n',
            ),
        ).toEqual({ APP_NAME: 'Shop', APP_ENV: 'production', COLOR: 'a#b' });
    });

    it('reads quotes and what they protect', () => {
        expect(
            values(
                [
                    'A="two words # kept" # comment',
                    `B='it is \\n "raw"'`,
                    'C="a \\"quote\\" and \\\\ slash"',
                    'D=`back tick`',
                    'E=C:\\temp',
                ].join('\n'),
            ),
        ).toEqual({
            A: 'two words # kept',
            B: 'it is \\n "raw"',
            C: 'a "quote" and \\ slash',
            D: 'back tick',
            E: 'C:\\temp',
        });
    });

    it('reads values of several lines, written out or as \\n', () => {
        const key = '-----BEGIN KEY-----\nabc=\n-----END KEY-----';
        const file = readEnv(`A="${key}\n"\nB="${key.replaceAll('\n', '\\n')}"\nC=after`);
        expect(file.entries.map(({ value, line }) => [value, line])).toEqual([
            [key, 1],
            [key, 5],
            ['after', 6],
        ]);
        expect(file.problems).toEqual([]);
    });

    it('takes the first of a repeated key for an app that reads that one', () => {
        const file = readEnv('NAME=shop\nTOKEN=\nNAME=archive\nNAME=old\nTOKEN=x\nREGION=west\n', true);
        expect(file.entries.map(({ key, value, line }) => [key, value, line])).toEqual([
            ['NAME', 'shop', 1],
            ['REGION', 'west', 6],
        ]);
        expect(file.empty).toEqual(['TOKEN']);
        expect(file.repeated).toEqual([
            { key: 'NAME', line: 1 },
            { key: 'TOKEN', line: 2 },
        ]);
    });

    it('leaves a key out when the line that the app reads cannot be used', () => {
        const file = readEnv(`REGION=${'a'.repeat(4097)}\nREGION=west\nHOST=\${REGION}.example.com\n`, true);
        expect(file.entries).toEqual([]);
        expect(file.problems.map(({ key, line }) => [key, line])).toEqual([
            ['REGION', 1],
            ['HOST', 3],
        ]);
    });

    it('takes the last of a repeated key and says so', () => {
        const file = readEnv('A=1\nB=2\nA=3\nC=\nC=4');
        expect(values('A=1\nB=2\nA=3\nC=\nC=4')).toEqual({ B: '2', A: '3', C: '4' });
        expect(file.repeated).toEqual([
            { key: 'A', line: 3 },
            { key: 'C', line: 5 },
        ]);
        expect(file.empty).toEqual([]);
        expect(readEnv('A=1\nA=').entries).toEqual([]);
    });

    it('knows a reference from a dollar sign', () => {
        const file = readEnv(
            'A="${APP_NAME} mail"\nB=pa$$word\nC=\'${RAW}\'\nD="\\${RAW}"\nE="${A} \\${B}"\nF=${A:-x}',
        );
        expect(file.entries.map(({ key, value, expand }) => [key, value, expand])).toEqual([
            ['A', '${APP_NAME} mail', true],
            ['B', 'pa$$word', false],
            ['C', '${RAW}', false],
            ['D', '${RAW}', false],
        ]);
        expect(file.problems.map(({ key }) => key)).toEqual(['E', 'F']);
    });

    it('goes on after a line it can’t read, and never repeats what was in it', () => {
        const secret = 'hunter2-secret';
        const file = readEnv(
            [secret, `app.key=${secret}`, `A="${secret}`, `B="x" ${secret}`, `C=${secret}\u2028`, 'D=ok', 'E='].join(
                '\n',
            ),
        );
        // The quote of A closes at B's first one, and what follows is not a comment.
        expect(file.problems.map(({ line, key }) => [line, key])).toEqual([
            [1, undefined],
            [2, undefined],
            [3, 'A'],
            [4, 'B'],
        ]);
        expect(file.entries.map(({ key }) => key)).toEqual(['C', 'D']);
        expect(file.empty).toEqual(['E']);
        expect(JSON.stringify([file.problems, file.empty, file.repeated])).not.toContain(secret);
    });

    it('keeps the server’s limits', () => {
        const file = readEnv(`A=${'x'.repeat(4097)}\n${'K'.repeat(129)}=1\nB=a\u0000b`);
        expect(file.entries).toEqual([]);
        expect(file.problems).toHaveLength(3);
    });
});

it('tells several lines of a .env from one long value', () => {
    expect(looksLikeEnv('A=1\nB=2')).toBe(true);
    expect(looksLikeEnv('A=1')).toBe(false);
    expect(looksLikeEnv('-----BEGIN KEY-----\nabc=\n-----END KEY-----')).toBe(false);
});
