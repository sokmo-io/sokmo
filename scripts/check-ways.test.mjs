import { expect, it } from 'vite-plus/test';
import { pageWays, rustWays } from './check-ways.mjs';

it('reads the functions of the pages, with and without a name', () => {
    const found = (filename, line, message) => ({ filename, message, labels: [{ span: { line } }] });
    const report = JSON.stringify({
        diagnostics: [
            found('a.tsx', 4, 'function `Page` has a complexity of 21. Maximum allowed is 20.'),
            found('b.tsx', 90, 'async function has a complexity of 25. Maximum allowed is 20.'),
            found('b.tsx', 7, 'function has a complexity of 39. Maximum allowed is 20.'),
        ],
    });
    expect(pageWays(report)).toEqual({
        'a.tsx > Page': 25,
        'b.tsx > (without a name)': 40,
        'b.tsx > (without a name) (2)': 25,
    });
    expect(pageWays('{"diagnostics":[]}')).toEqual({});
});

it('reads the functions of Rust among everything else that Cargo says', () => {
    const complex = (line, text) => ({
        reason: 'compiler-message',
        message: {
            code: { code: 'clippy::cognitive_complexity' },
            message: 'the function has a cognitive complexity of (34/25)',
            spans: [{ file_name: 'src/a.rs', line_start: line, text: text.map((one) => ({ text: one })) }],
        },
    });
    const report = [
        { reason: 'compiler-artifact', target: { name: 'sokmo' } },
        {
            reason: 'compiler-message',
            message: { code: null, message: 'about clippy::cognitive_complexity', spans: [] },
        },
        complex(80, ['    pub(super) async fn go_on(self) {']),
        complex(12, ['pub async fn run<R>(', '    runner: &R,']),
        { reason: 'build-finished', success: true },
    ];
    expect(rustWays(report.map((line) => JSON.stringify(line)).join('\n'))).toEqual({
        'src/a.rs > go_on': 35,
        'src/a.rs > run': 35,
    });
});
