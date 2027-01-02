// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it } from 'vite-plus/test';

import { siteDetail } from '@/lib/siteTesting';
import type { SitePush } from '@/types/models';

import { Pushes } from './Pushes';

const push = (over: Partial<SitePush> = {}): SitePush => ({
    ref_name: 'main',
    sha: 'a1b2c3d',
    received_at: '2027-01-02T10:00:00Z',
    decision: 'other_branch',
    state: 'nothing',
    text: 'This push went to next. The site deploys main.',
    ...over,
});
const words = (html: string) => html.replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ');

it('says in one word whether a push began a deploy, and why not', () => {
    const pushes = [
        push({ state: 'started', text: 'Sokmo began a deploy of this commit.' }),
        push({ state: 'waiting', text: 'The setup is running.' }),
        push({ sha: null, text: 'The branch next was deleted on GitHub.' }),
    ];
    const text = words(renderToStaticMarkup(<Pushes site={siteDetail()} pushes={pushes} />));
    expect(text).toMatch(/Started .*began a deploy.* Waiting .*setup is running.* No deploy .*was deleted/);
});

it('tells a person with no pushes what to do', () => {
    const site = siteDetail({ branch: 'main', repository: 'acme/shop' });
    const text = words(renderToStaticMarkup(<Pushes site={site} pushes={[]} />));
    expect(text).toContain('Push to main and it shows here');
    expect(text).toContain('can use acme/shop');
});

it('shows five pushes until somebody asks for all of them', () => {
    const place = document.body.appendChild(document.createElement('div'));
    const root = createRoot(place);
    const pushes = Array.from({ length: 7 }, (_, i) => push({ text: `Push number ${i}.` }));
    const count = () => place.textContent?.match(/Push number/g)?.length;
    act(() => root.render(<Pushes site={siteDetail()} pushes={pushes} />));
    expect(count()).toBe(5);
    const button = place.querySelector('button');
    expect(button?.textContent).toBe('Show all 7 pushes');
    act(() => button?.click());
    expect(count()).toBe(7);
    expect(place.querySelector('button')).toBeNull();
    act(() => root.unmount());
});
