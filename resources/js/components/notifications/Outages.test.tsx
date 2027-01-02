import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vite-plus/test';

import { DownNow } from '@/components/notifications/Outages';
import type { Outage } from '@/types/models';

vi.mock('@inertiajs/react', () => ({ Link: 'a', router: {} }));
const roomy = vi.hoisted(() => ({ is: true }));
vi.mock('@/hooks/useWide', () => ({ useRoomy: () => roomy.is, useWide: () => roomy.is }));

const t = '2026-12-26T12:00:00Z';
const down: Outage = {
    id: 1,
    kind: 'site',
    name: 'shop',
    url: '/sites/shop',
    since: t,
    reacted_at: null,
    reacted_by: null,
};
const long = {
    name: 'vintage-motors-booking',
    reacted_at: t,
    reacted_by: 'Bartholomew Fitzgerald-Wisniewska-Kowalczyk',
};
const shown = (outage: Partial<Outage>) =>
    renderToStaticMarkup(<DownNow outages={[{ ...down, ...outage }]} canReact={false} />);

it.each([true, false])('says "answers again" only while the checks go on (wide: %s)', (wide) => {
    roomy.is = wide;
    expect(shown({})).toContain('Down now');
    expect(shown({ answers_since: t })).toMatch(/answers again/i);

    const stale = shown({ answers_since: t, unchecked: true });
    expect(stale).not.toMatch(/answers again/i);
    expect(stale).not.toContain('success');
    expect(stale).toMatch(/not checked/i);
});

it.each([true, false])('cuts neither the name nor who is on it (wide: %s)', (wide) => {
    roomy.is = wide;
    for (const outage of [long, { name: long.name }]) {
        const html = shown(outage);
        expect(html).toContain(long.name);
        expect(html).toContain('reacted_by' in outage ? long.reacted_by : 'Nobody is on it yet.');
        expect(html).not.toMatch(/truncate|line-clamp/);
    }
});
