import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it } from 'vite-plus/test';

import type { SiteDetail } from '@/types/models';

import { UptimeCard } from './UptimeCard';

it('counts the days that are green, and says what makes a day green', () => {
    const days = [100, 99.93, 99.9, 99.89, 99, null].map((percent, i) => ({ date: `2026-12-0${i + 1}`, percent }));
    const html = renderToStaticMarkup(
        <UptimeCard
            site={{ id: 'shop' } as SiteDetail}
            uptime_days={days}
            status_page={null}
            incident_page={null}
            outage={null}
            canManage={false}
        />,
    );
    expect(html.replace(/<[^>]+>/g, '')).toContain('3 of 5 dayswith 99.9% or more');
    // One failed check is not always an outage, and an outage can be shorter than that.
    expect(html).not.toMatch(/outage/i);
});
