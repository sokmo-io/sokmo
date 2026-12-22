// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import type { EventTypeOption } from '@/types/models';

import { reaches, RulesFields, rulesForm, rulesPayload, rulesProblems, rulesSummary } from './ChannelRules';

beforeEach(() => vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true));
afterEach(() => {
    vi.unstubAllGlobals();
    document.body.replaceChildren();
});

const off = {
    min_severity: 'all',
    quiet_from: null,
    quiet_until: null,
    quiet_holds_down: false,
    digest_at: null,
    escalate_after: null,
} as const;

it('keeps an old channel as it is when it is saved again', () => {
    expect(rulesPayload(rulesForm({ ...off, time_zone: 'UTC' }))).toMatchObject(off);
    expect(rulesSummary({ ...off, time_zone: 'UTC' })).toEqual([]);
});

it('sends what is switched on and keeps the saved zone', () => {
    const saved = {
        min_severity: 'danger',
        time_zone: 'Asia/Kuala_Lumpur',
        quiet_from: '22:00',
        quiet_until: '07:30',
        quiet_holds_down: true,
        digest_at: '08:15',
        escalate_after: 45,
    } as const;
    const form = rulesForm(saved);
    expect(rulesPayload(form)).toEqual(saved);
    expect(rulesPayload({ ...form, quiet: false })).toMatchObject({ quiet_from: null, quiet_holds_down: false });
    expect(rulesSummary(saved)).toEqual([
        'Problems only',
        'Quiet 22:00–07:30, also when down',
        'Summary at 08:15 (Asia/Kuala Lumpur)',
        'Steps in after 45 minutes',
    ]);
    expect(rulesProblems({ ...form, quiet_until: '22:00', digest_at: '' })).toEqual({
        quiet_until: 'Pick an end that differs from the start.',
        digest_at: 'Pick a time for the summary.',
    });
});

it('knows which events never arrive at a level', () => {
    const event = (level: EventTypeOption['level']) => ({ level }) as EventTypeOption;
    expect(reaches(event('all'), 'warning')).toBe(false);
    expect(reaches(event('warning'), 'warning')).toBe(true);
    expect(reaches(event('warning'), 'danger')).toBe(false);
});

it('shows the fields of a switch only while it is on', () => {
    const root = createRoot(document.body.appendChild(document.createElement('div')));
    const render = (form = rulesForm()) =>
        act(() => root.render(<RulesFields form={form} errors={{}} onChange={() => {}} />));
    render();
    expect(document.querySelectorAll('input[type=time]')).toHaveLength(0);
    expect(document.body.textContent).not.toContain('Time zone');
    render({ ...rulesForm(), quiet: true, digest: true });
    expect(document.querySelectorAll('input[type=time]')).toHaveLength(3);
    expect(document.body.textContent).toContain('Time zone');
    act(() => root.unmount());
});
