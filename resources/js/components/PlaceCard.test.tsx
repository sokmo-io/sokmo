import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, beforeEach, expect, test, vi } from 'vite-plus/test';

import { siteStatus } from '@/lib/status';
import type { ServerReading } from '@/types/models';

import { HowFull, OnServer, PlaceCard } from './PlaceCard';

beforeEach(() => {
    vi.useFakeTimers({ now: new Date('2026-12-23T10:00:00Z') });
});
afterEach(() => {
    vi.useRealTimers();
});

const up = siteStatus.up;
const card = (name: string) => renderToStaticMarkup(<PlaceCard name={name} look={up} mark="M" />);

test('the name stands beside the mark, and a long one below it', () => {
    const [short, long] = [card('shop'), card('acme-logistics-eu-central-production-app-server-01')];
    expect(short.indexOf('>shop<')).toBeLessThan(short.indexOf('>Up<'));
    expect(long.indexOf('server-01<')).toBeGreaterThan(long.indexOf('>Up<'));
});

test('a site leads to its server, whose name keeps its last letters', () => {
    const html = renderToStaticMarkup(<OnServer id="s1" name="acme-logistics-app-server-01" provider="digitalocean" />);
    expect(html).toContain('href="/servers/s1"');
    expect(html).toContain('acme-l…rver-01');
    expect(html).toContain('title="acme-logistics-app-server-01"');
    expect(renderToStaticMarkup(<OnServer id="s1" name="sg-prod-1" provider="custom" />)).toContain('>sg-prod-1<');
});

test('a server shows how full it is, unless the reading is old', () => {
    const bars = (at: string) => {
        const reading: ServerReading = { at, cpu_percent: 12.4, mem_used_percent: 91, disk_used_percent: null };
        return renderToStaticMarkup(<HowFull reading={reading} />);
    };
    const now = bars('2026-12-23T09:58:00Z');
    expect(now).toContain('title="CPU 12%"');
    expect(now).toContain('title="Memory 91%"');
    expect(now).toContain('title="Disk not measured"');
    expect(bars('2026-12-23T06:00:00Z').match(/not measured"/g)?.length).toBeGreaterThanOrEqual(3);
    expect(renderToStaticMarkup(<HowFull reading={null} />)).toContain('title="CPU not measured"');
});
