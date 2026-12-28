// @vitest-environment happy-dom
import { router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { formatTime } from '@/lib/format';
import type { DeploymentRow, SiteAnswerTimes } from '@/types/models';

import { AnswerTimes, useAnswerRange } from './AnswerTimes';

let root: Root;
let reload: ReturnType<typeof vi.spyOn>;

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(406);
    reload = vi.spyOn(router, 'reload').mockImplementation(() => {});
    vi.spyOn(Date, 'now').mockReturnValue(Date.parse(at));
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

type Given = { day: SiteAnswerTimes; week?: SiteAnswerTimes } & Partial<Parameters<typeof AnswerTimes>[0]>;
function Page(given: Given) {
    const view = useAnswerRange(given.day);
    return (
        <AnswerTimes path="/up" status="up" pulse={pulse} deployments={[] as DeploymentRow[]} {...given} view={view} />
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
    expect(text()).toContain('Each bar is one check of /up');
    expect(document.querySelector('[aria-label="59 of 60 checks answered ok"]')).not.toBeNull();
    // The table says of a failed check what it got, and not a time.
    choose('Table');
    expect(text()).toContain('Every check of /up');
    const failed = [...document.querySelectorAll('tr')].filter((row) => row.textContent.includes('failed'));
    expect(failed.map((row) => row.textContent).join()).toContain('HTTP 503');
    expect(failed).toHaveLength(1);
    choose('Table');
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
    expect(pressed()).toBe('1h');
    choose('24h');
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

const failing = (minutes: number, code = 503) =>
    pulse.map((check, i) => ({ ...check, status_code: i >= 60 - minutes ? code : 200 }));
const change = () => [...document.querySelectorAll('.card-header p')].map((p) => p.textContent).join();

it('says first how fast it is, and whether that is usual', () => {
    show({ day: kept(24) });
    expect(text()).toMatch(/40\sms\s*typical, last hour/);
    expect(change()).toBe('As usual');

    show({ day: kept(24), pulse: pulse.map((check) => ({ ...check, response_ms: 90 })) });
    expect(change()).toMatch(/^49\sms slower than usual$/);
});

it('says that the site is down before anything else, and compares nothing then', () => {
    vi.useFakeTimers({ now: Date.parse(at), toFake: ['Date'] });
    show({ day: kept(24), status: 'down', pulse: failing(4) });
    vi.useRealTimers();
    expect(text()).toMatch(/Down for 4\smin/);
    expect(text()).toContain('It answers with error 503.');
    expect(text()).toMatch(/usual, last 24 hours\s*41\sms/);
    expect(text()).toContain('4 of 60');
    expect(text()).not.toContain('typical, last hour');
    expect(change()).toBe('');
});

it('says it when nobody looks, when nobody looked yet, and when there are only a few checks', () => {
    show({ day: kept(24), status: 'unchecked' });
    expect(text()).toContain('Not checked');
    expect(text()).toContain('The last check was');
    expect(change()).toBe('');

    show({ day: kept(0), status: 'unchecked', pulse: [] });
    expect(text()).toContain('Not checked');
    expect(text()).toContain('Sokmo has not been able to check it yet.');
    expect(text()).not.toContain('No checks yet');

    show({ day: kept(0), pulse: [] });
    expect(text()).toContain('No checks yet');
    expect(text()).toContain('Sokmo checks /up about once a minute.');

    show({ day: kept(1), pulse: pulse.slice(-12) });
    expect(text()).toContain('typical, from 12 answers');
    expect(text()).not.toContain('usual');
    expect(text()).not.toContain('the slowest 5%');
});

it('shows a bar for the first check, and an hour of failures as a table too', () => {
    show({ day: kept(0), pulse: pulse.slice(-1) });
    expect(document.querySelector('[aria-label="1 of 1 checks answered ok"]')).not.toBeNull();
    show({ day: kept(24), status: 'down', pulse: failing(60) });
    choose('Table');
    const rows = [...document.querySelectorAll('tbody tr')].map((row) => row.textContent);
    expect(rows).toHaveLength(60);
    expect(rows[0]).toContain('HTTP 503');
});

it('counts the same checks and names the same deploys in the figures, the bars and the table', () => {
    const deploy = (sha: string, status: string, minutes: number) => {
        const created_at = new Date(Date.parse(at) - minutes * 60_000 - 15_000).toISOString();
        const went_back_at = status === 'rolled_back' ? created_at : undefined;
        return { sha, status, created_at, went_back_at } as DeploymentRow;
    };
    const deployments = [deploy('aaaaaaa1', 'failed', 20), deploy('bbbbbbb2', 'rolled_back', 40)];
    // The oldest failed in the same second as the edge of the hour, a moment before it.
    const day = { ...kept(24), at: at.replace('00Z', '00.900Z') };
    const oldest = { ...pulse[0], checked_at: '2026-12-22T10:30:00.100Z', status_code: 503 };
    show({ day, deployments, pulse: [oldest, ...pulse.slice(1)] });
    expect(document.querySelector('[aria-label="58 of 59 checks answered ok"]')).not.toBeNull();
    expect(text()).toContain('1 of 59');
    expect(text()).toContain('Ticks mark deploys');
    // A build that failed never touched what visitors get.
    show({ day, deployments: deployments.slice(0, 1), pulse });
    expect(text()).not.toContain('Ticks mark deploys');
    choose('Table');
    expect(text()).not.toContain('aaaaaaa');
});

it('keeps the focus on the range that was pressed, also while a longer one loads', () => {
    show({ day: kept(24) });
    const button = (range: string) =>
        [...document.querySelectorAll('button')].find((one) => one.textContent === range)!;
    for (const range of ['24h', '7d', '1h', '7d']) {
        const pressedButton = button(range);
        pressedButton.focus();
        choose(range);
        expect(document.activeElement).toBe(pressedButton);
    }
    const loading = button('7d');
    show({ day: kept(24), week: kept(168, 168) });
    expect(text()).toContain('Typical, with a band');
    expect(document.activeElement).toBe(loading);
});

it('marks the first check after the release reached visitors, even if the build started before the hour', () => {
    const deploy = {
        sha: 'abc1234',
        status: 'succeeded',
        created_at: '2026-12-22T10:25:00Z',
        live_at: '2026-12-22T10:33:00Z',
    } as DeploymentRow;
    show({ day: kept(0), deployments: [deploy] });
    expect.soft(text()).toContain('Ticks mark deploys');
    choose('Table');
    expect(text()).toContain(`Deploy abc1234 · ${formatTime(pulse[3].checked_at)}`);
});

it('dates a rollback from its end, and gives no check a release that came after it', () => {
    const last = pulse[pulse.length - 1].checked_at;
    const deployments = [
        {
            sha: 'def5678',
            status: 'succeeded',
            created_at: pulse[50].checked_at,
            live_at: new Date(Date.parse(last) + 20_000).toISOString(),
        },
        {
            sha: 'abc1234',
            status: 'rolled_back',
            created_at: '2026-12-22T10:25:00Z',
            went_back_at: '2026-12-22T10:34:00Z',
        },
    ] as DeploymentRow[];
    show({ day: kept(0), deployments });
    choose('Table');
    expect(text()).toContain(`abc1234 went back · ${formatTime(pulse[4].checked_at)}`);
    expect(text()).not.toContain('def5678');
});
