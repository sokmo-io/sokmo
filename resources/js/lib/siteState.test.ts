import { expect, it } from 'vite-plus/test';

import { cellLabel, siteCellState } from './siteState';

it('does not call a site healthy when its checks stopped', () => {
    const site = { status: 'unchecked', response_ms: null } as const;
    expect(cellLabel[siteCellState(site)]).toBe('Not checked');
    // This is known without a check.
    expect(siteCellState({ ...site, deploy_failed: true })).toBe('failed');
    expect(cellLabel[siteCellState({ status: 'up', response_ms: 42 })]).toBe('Healthy');
});
