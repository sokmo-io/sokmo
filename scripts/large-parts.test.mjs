import { expect, it } from 'vite-plus/test';
import { byName, problems } from './large-parts.mjs';

const lines = { unit: 'lines', advice: 'Split it.' };

it('refuses a new large part and one that grew, and asks for a shorter list', () => {
    const listed = { 'a.rs > old': 200, 'b.tsx > Page': 400 };
    expect(problems(listed, listed, lines)).toEqual({ grown: [], shorter: [] });
    expect(problems({ ...listed, 'c.rs > made': 110 }, listed, lines).grown).toEqual([
        'c.rs > made has 110 lines, rounded up. Split it.',
    ]);
    expect(problems({ ...listed, 'a.rs > old': 210 }, listed, lines).grown).toEqual([
        'a.rs > old grew from 200 to 210 lines, rounded up. Split it.',
    ]);
    expect(problems({ 'b.tsx > Page': 390 }, listed, lines)).toEqual({
        grown: [],
        shorter: ['a.rs > old', 'b.tsx > Page'],
    });
});

it('keeps two parts with one name apart', () => {
    const listed = { 'a.rs > show': 40 };
    const now = byName([
        ['a.rs > show', 40],
        ['a.rs > show', 30],
    ]);
    expect(now).toEqual({ 'a.rs > show': 40, 'a.rs > show (2)': 30 });
    expect(problems(now, listed, lines).grown).toHaveLength(1);
});
