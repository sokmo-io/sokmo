import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it } from 'vite-plus/test';

import { ChecksStopped } from './ChecksStopped';

const text = (since: string | null) => renderToStaticMarkup(<ChecksStopped since={since} />).replace(/<[^>]+>/g, '');

it('says since when no site is checked, and what to look at', () => {
    expect(text('2026-12-19T10:00:00Z')).toMatch(/^Sokmo has not checked any site since .+\. Look at the scheduler/);
    expect(text('2026-12-19T10:00:00Z')).toContain('journalctl -t sokmo-scheduler');
    expect(text(null)).toMatch(/^Sokmo checks no site yet\./);
});
