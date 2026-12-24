import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { VersionList } from '@/components/VersionList';

beforeEach(() => vi.useFakeTimers({ now: Date.parse('2027-01-01T00:00:00Z') }));
afterEach(() => vi.useRealTimers());

const list = (options: Parameters<typeof VersionList>[0]['options']) =>
    renderToStaticMarkup(
        <VersionList legend="Version" name="version" value="2" options={options} onChange={() => undefined} />,
    );

it('draws every version on one scale, up to the last day of the newest', () => {
    const html = list([
        { value: '3', label: '3', until: '2031-01-01', badge: 'new' },
        { value: '2', label: '2', until: '2029-01-01', badge: 'suggested' },
        // Its fixes ended, so nothing is left of the bar.
        { value: '1', label: '1', until: '2026-01-01' },
    ]);
    const widths = [...html.matchAll(/width:([\d.]+)%;animation/g)].map(([, width]) => Math.round(Number(width)));
    expect(widths).toEqual([100, 50, 0]);
    expect(html).toMatch(/Today.*>2028<.*>2029<.*>2030</s);
    expect(html).toContain('Fixes until Jan 2031.');
    expect(html).not.toContain('Security fixes only');
});

it('names every second year when there are many, so none stand on each other', () => {
    const html = list([
        { value: '2', label: '2', until: '2034-04-30' },
        { value: '1', label: '1', until: '2032-04-30' },
    ]);
    expect([...html.matchAll(/>(20\d\d)</g)].map(([, year]) => year)).toEqual(['2029', '2031', '2033']);
});

it('parts the bar where only security fixes are left, and gives a reason in place of a bar', () => {
    const html = list([
        { value: '3', label: '3', until: '2031-01-01', refused: 'Your app does not accept it' },
        { value: '2', label: '2', until: '2029-01-01', allUntil: '2028-01-01' },
        { value: '1', label: '1', until: '2028-01-01', allUntil: '2026-01-01' },
    ]);
    expect(html).toContain('All fixes until Jan 2028. Security fixes until Jan 2029.');
    // Its days with all fixes are over, so only the other date is read out.
    expect(html).toContain('>Security fixes until Jan 2028.<');
    expect(html.match(/disabled=""/g)).toHaveLength(1);
    expect(html).toMatch(/disabled="".*Your app does not accept it/s);
    expect(html.match(/animation-delay/g)).toHaveLength(2);
    expect(html).toContain('Security fixes only');
});
