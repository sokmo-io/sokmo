import { expect, it } from 'vite-plus/test';

import { cellLabel, siteCellState, siteSegments } from './siteState';

it('does not call a site healthy when its checks stopped', () => {
    const site = { status: 'unchecked', response_ms: null } as const;
    expect(cellLabel[siteCellState(site)]).toBe('Not checked');
    // This is known without a check.
    expect(siteCellState({ ...site, deploy_failed: true })).toBe('failed');
    expect(cellLabel[siteCellState({ status: 'up', response_ms: 42 })]).toBe('Healthy');
});

it('does not call a site healthy when only a newer panel knows its status', () => {
    const state = siteCellState({ status: 'unknown', response_ms: 42 });
    expect(cellLabel[state]).toBe('Unknown');
    expect(siteSegments([state]).find((part) => part.label === 'Unknown')).toMatchObject({ value: 1, tone: 'off' });
});

it('counts every site in the bar, also one that nobody checks', () => {
    const parts = siteSegments(['ok', 'ok', 'unchecked', 'off', 'bad']);
    expect(parts.reduce((sum, part) => sum + part.value, 0)).toBe(5);
    expect(parts.find((part) => part.label === 'Not checked')).toMatchObject({ value: 1, tone: 'off' });
});
