import { renderToStaticMarkup as render } from 'react-dom/server';
import { expect, it } from 'vite-plus/test';

import { roomiest } from '@/lib/serverRoom';
import type { ServerOption } from '@/types/models';

import { ServerRoom } from './ServerRoom';
import { SitePlan } from './SitePlan';

const GB = 1e9;
const server = (name: string, memory?: number, disk = 40): ServerOption => ({
    id: name,
    name,
    ip_address: '203.0.113.8',
    status: 'ready',
    sites: 3,
    unreachable: false,
    read_at: memory === undefined ? null : new Date().toISOString(),
    room:
        memory === undefined
            ? null
            : {
                  memory: { free_bytes: memory * GB, used_percent: 50 },
                  disk: { free_bytes: 90 * GB, used_percent: disk },
              },
});

it('suggests the server with the most free memory, and only when there is a choice', () => {
    expect(roomiest([server('a', 2), server('b', 5), server('c')])?.name).toBe('b');
    // A nearly full disk takes a server out.
    expect(roomiest([server('a', 2), server('b', 5, 95), server('c', 3)])?.name).toBe('c');
    expect(roomiest([server('a', 2), server('b', 5, 95)])).toBeUndefined();
    expect(roomiest([server('a', 2), server('c')])).toBeUndefined();
    // Nor when both rows show the same.
    expect(roomiest([server('a', 5), server('b', 5.001)])).toBeUndefined();
    expect(roomiest([])).toBeUndefined();
});

it('shows what is free, or why it is not known', () => {
    const html = render(<ServerRoom server={server('a', 4)} />);
    expect(html).toMatch(/3\.7.GB memory free.*90.GB disk free/s);
    expect(render(<ServerRoom server={server('a')} />)).toContain('No reading yet');
    const old = { ...server('a'), read_at: new Date(Date.now() - 3 * 3600_000).toISOString() };
    expect(render(<ServerRoom server={old} />)).toContain('Last reading');
    expect(render(<ServerRoom server={{ ...old, unreachable: true }} />)).toContain('Sokmo cannot reach it now');
});

it('fills in the plan as a person chooses', () => {
    const plan = {
        repository: 'acme/shop',
        branch: 'main',
        known: true,
        build: false,
        domain: '',
        database: {},
        workers: 2,
    };
    const empty = render(<SitePlan {...plan} />);
    expect(empty).toMatch(/shop.*main.*Build, waits for a workflow.*Server.*Database.*2 workers.*Web address/s);
    const chosen = render(
        <SitePlan {...plan} build server="web-1" domain="shop.example.com" database={{ on: 'db-1' }} workers={1} />,
    );
    expect(chosen).toMatch(/GitHub Actions.*web-1.*Database on db-1.*1 worker.*shop\.example\.com/s);
    expect(render(<SitePlan {...plan} database={null} />)).not.toContain('Database');
    // Nobody knows yet what the app is, so it promises nothing.
    const unknown = render(<SitePlan {...plan} known={false} server="web-1" build />);
    expect(unknown).toMatch(/Build.*web-1/s);
    expect(unknown).not.toMatch(/GitHub Actions|Database|worker|Schedule/);
});
