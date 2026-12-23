// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vite-plus/test';

import Create from '@/pages/Sites/Create';
import type { WebServer } from '@/types/models';

import { picker } from './pickerTesting';

vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    usePoll: () => ({ start: vi.fn(), stop: vi.fn() }),
    usePage: () => ({ url: '/sites/create', props: {} }),
    useForm: (data: object) => ({ data: { ...data, repository: 'acme/shop', branch: 'main' }, errors: {} }),
}));
vi.mock('./SiteSource', async (importOriginal) => ({
    ...(await importOriginal<typeof import('./SiteSource')>()),
    useLookup: () => ({ data: undefined }),
}));

/** What the list of servers for a new site says, on a team whose servers have these web servers. */
function listed(...webServers: WebServer[]) {
    const servers = webServers.map((web_server, i) => ({
        id: `s${i}`,
        name: `web-${i}`,
        ip_address: `203.0.113.${i + 1}`,
        status: 'ready' as const,
        sites: i + 2,
        web_server,
    }));
    const root = createRoot(document.body.appendChild(document.createElement('div')));
    act(() =>
        root.render(
            <Create
                servers={servers}
                site_names={[]}
                reserved_slugs={[]}
                reserved_names={[]}
                php={{ suggested: '8.5', choices: [] }}
                github_connected
            />,
        ),
    );
    act(() => picker('Server').click());
    const text = Array.from(document.querySelectorAll('[role="option"]'), (row) => row.textContent).join(' ');
    act(() => root.unmount());
    document.body.replaceChildren();
    return text;
}

it('names the web servers for a new site only when the team has different ones', () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    expect(listed('nginx', 'nginx')).toMatch(/2 sites.*3 sites/);
    expect(listed('nginx', 'nginx')).not.toContain('Nginx');
    expect(listed('caddy', 'nginx')).toMatch(/2 sites · Caddy.*3 sites · Nginx/);
    vi.unstubAllGlobals();
});
