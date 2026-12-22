// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import type { DeploymentRow, SiteAnswerTimes } from '@/types/models';

import { AnswerTimes, useAnswerRange } from './AnswerTimes';

let root: Root;
let reload: ReturnType<typeof vi.spyOn>;

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(406);
    reload = vi.spyOn(router, 'reload').mockImplementation(() => {});
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    localStorage.clear();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

const at = '2026-12-22T11:30:00Z';
/** The last `hours` have checks, the ones before were not kept. */
function kept(hours: number, count = 24): SiteAnswerTimes {
    const from = Date.parse('2026-12-22T12:00:00Z') - count * 3_600_000;
    return {
        from: new Date(from).toISOString(),
        at,
        every: 3600,
        since: hours ? new Date(from + (count - hours) * 3_600_000).toISOString() : null,
        steps: Array.from({ length: count }, (_, i) =>
            i < count - hours ? { checks: 0, failed: 0 } : { checks: 60, failed: 0, typical: 41, slowest: 96 },
        ),
        deploys: [],
    };
}
const pulse = Array.from({ length: 60 }, (_, i) => ({
    checked_at: new Date(Date.parse(at) - (60 - i) * 60_000).toISOString(),
    status_code: i === 30 ? 503 : 200,
    response_ms: 40,
}));

function Page({ day, week }: { day: SiteAnswerTimes; week?: SiteAnswerTimes }) {
    const view = useAnswerRange(day);
    return (
        <AnswerTimes path="/up" pulse={pulse} deployments={[] as DeploymentRow[]} day={day} week={week} view={view} />
    );
}
const show = (props: Parameters<typeof Page>[0]) => act(() => root.render(<Page {...props} />));
const text = () => document.body.textContent;
const pressed = () => document.querySelector('[aria-label="Answer time"] [aria-pressed=true]')?.textContent;
const choose = (range: string) =>
    act(() => [...document.querySelectorAll('button')].find((button) => button.textContent === range)!.click());

it('starts with the last hour while only a few hours are kept, and does not switch by itself', () => {
    show({ day: kept(2) });
    expect(pressed()).toBe('1h');
    expect(text()).toContain('Every check of /up');
    // A failed check is a gap that says so, not a line through it.
    expect(document.querySelectorAll('[data-hole=fault]')).toHaveLength(1);
    show({ day: kept(3) });
    expect(pressed()).toBe('1h');

    choose('24h');
    expect(pressed()).toBe('24h');
    expect(text()).toContain('Kept since');
});

it('says the number and since when it is kept instead of drawing two points', () => {
    show({ day: kept(2) });
    choose('24h');
    expect(document.querySelector('[role=slider]')).toBeNull();
    expect(text()).toMatch(/Typically 41\sms, from 120 checks\. The chart needs answers from three hours\. Kept since/);
});

it('leaves the time before the first kept hour empty and does not call it a hole', () => {
    show({ day: kept(6) });
    expect(pressed()).toBe('24h');
    expect(document.querySelectorAll('[data-hole]')).toHaveLength(0);
    expect(document.querySelectorAll('[data-band]')).toHaveLength(1);
    // Neither the arrow keys nor the table stop at hours that nobody kept.
    expect(document.querySelector('[role=slider]')!.getAttribute('aria-valuemax')).toBe('6');
});

it('asks for a longer range once, and offers another try when it does not come', () => {
    show({ day: kept(24) });
    expect(reload).not.toHaveBeenCalled();
    choose('7d');
    expect(reload).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ only: ['answers_week'] }));
    expect(text()).toContain('Loading…');

    const [options] = reload.mock.calls[0] as unknown as [{ onNetworkError: () => void }];
    act(() => options.onNetworkError());
    expect(text()).toContain('Couldn’t load the last 7 days.');
    choose('Try again');
    expect(reload).toHaveBeenCalledTimes(2);

    show({ day: kept(24), week: kept(168, 168) });
    expect(text()).toContain('Typical, with a band up to the slowest 5%.');
    expect(document.querySelector('[role=slider]')).not.toBeNull();
    expect(localStorage.getItem('sokmo:answer-range')).toBe('7d');
});
