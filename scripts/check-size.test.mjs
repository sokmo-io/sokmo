import { expect, it } from 'vite-plus/test';
import { largeParts, pageParts, problems, rustParts } from './check-size.mjs';

const lines = (count, line) => Array(count).fill(line).join('\n');

it('finds components however they are written', () => {
    const page = `export default function Show() {\n${lines(3, '    work();')}\n}
const Row = memo(function Row() {\n    return null;\n});
export const label = (name) => {\n    return name;\n};
const width = 4;
export default memo(function Last() {
    return null;
});`;
    expect(pageParts(page, 'Show.tsx')).toEqual([
        ['Show', 5],
        ['Row', 3],
        ['label', 3],
        ['default', 3],
    ]);
});

it('finds functions of Rust with their signature, and no signature without a body', () => {
    const code = `impl Site {
    pub(crate) async fn deploy(
        &self,
    ) -> Result<()> {
        if self.ready() {
            work();
        }
    }
    fn short(&self) {}
}
trait Remote {
    fn run(&self);
    fn send(
        &self,
    ) -> Answer;
}
fn last() {
}`;
    expect(rustParts(code)).toEqual([
        ['Site::deploy', 7],
        ['send', 3],
        ['last', 2],
    ]);
});

it('counts code and not the tests between it', () => {
    const code = `fn work() {\n${lines(120, '    step();')}\n}\n`;
    const tests = `#[cfg(test)]\nmod tests {\n${lines(2000, '    // …')}\n}\n`;
    expect(largeParts('src/a.rs', tests + code + tests)).toEqual([['src/a.rs > work', 130]]);
    expect(largeParts('src/a.rs', lines(1001, '// …'))).toEqual([['src/a.rs', 1100]]);
    expect(largeParts('src/a.rs', lines(1000, '// …'))).toEqual([]);
});

it('refuses a new large part and one that grew, and asks for a shorter list', () => {
    const listed = { 'a.rs > old': 200, 'b.tsx > Page': 400 };
    expect(problems(listed, listed)).toEqual({ grown: [], shorter: [] });
    expect(problems({ ...listed, 'c.rs > made': 110 }, listed).grown).toEqual([
        'c.rs > made has 110 lines. Split it by what it is responsible for.',
    ]);
    expect(problems({ ...listed, 'a.rs > old': 210 }, listed).grown).toEqual([
        'a.rs > old grew from 200 to 210 lines. Take something out of it.',
    ]);
    expect(problems({ 'b.tsx > Page': 390 }, listed)).toEqual({ grown: [], shorter: ['a.rs > old', 'b.tsx > Page'] });
});
