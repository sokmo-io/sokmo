// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it, vi } from 'vite-plus/test';

vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    router: {},
    usePage: () => ({ url: '/sites/one', props: {} }),
    useForm: (data: object) => ({ data, errors: {} }),
}));
const { answers } = vi.hoisted(() => ({ answers: [] as object[] }));
vi.mock('@/lib/panelHttp', () => ({ panelJson: () => Promise.resolve(answers) }));

import { guideHref } from '@/lib/guides';
import type { SiteDetail } from '@/types/models';

import { Banner as TroubleBanner } from './Banner';
import { EmptyState } from './EmptyState';
import { Banner } from './FormAlert';
import { Dialog } from './Dialog';
import { GuideLink } from './GuideLink';
import { SiteDomainsCard } from './SiteDomains';

function parse(html: string) {
    const box = document.createElement('div');
    box.innerHTML = html;
    return box;
}
const link = (html: string) => parse(html).querySelector<HTMLAnchorElement>(`a[href="${guideHref('backups')}"]`);

describe('GuideLink', () => {
    const a = link(renderToStaticMarkup(<GuideLink to="backups" />))!;

    it('opens in a new tab, and does not tell the website which panel it came from', () => {
        expect(a.target).toBe('_blank');
        expect(a.rel.split(' ').sort()).toEqual(['noopener', 'noreferrer']);
    });

    it('has the same words everywhere, and says to a screen reader what about and that it leaves', () => {
        expect(a.textContent).toBe('Read the guide about backups (opens in a new tab)');
        expect(a.querySelector('.sr-only')?.textContent).toBe(' about backups (opens in a new tab)');
        expect(a.querySelector('svg')?.getAttribute('aria-hidden')).toBe('true');
    });

    it('stays on one line', () => {
        expect(a.className).toContain('whitespace-nowrap');
    });
});

describe('where it stands', () => {
    const follows = (html: string, text: string) => {
        const box = parse(html);
        const a = box.querySelector(`a[href="${guideHref('backups')}"]`)!;
        const said = [...box.querySelectorAll('p, div, span')].filter((one) => one.textContent === text).at(-1)!;
        return Boolean(said.compareDocumentPosition(a) & Node.DOCUMENT_POSITION_FOLLOWING);
    };

    it('under the text of an empty page', () => {
        const html = renderToStaticMarkup(
            <EmptyState art="storage" title="Nothing" guide="backups" action={<button>Add</button>}>
                Say why.
            </EmptyState>,
        );
        expect(follows(html, 'Say why.')).toBe(true);
        expect(html.indexOf('Read the guide')).toBeLessThan(html.indexOf('Add</button>'));
    });

    it('under the text of a callout', () => {
        expect(
            follows(
                renderToStaticMarkup(
                    <Banner title="No" guide="backups">
                        Say why.
                    </Banner>,
                ),
                'Say why.',
            ),
        ).toBe(true);
    });

    it('under everything that a banner says', () => {
        expect(
            follows(
                renderToStaticMarkup(<TroubleBanner tone="bad" title="Down" meta="since 03:10" guide="backups" />),
                'since 03:10',
            ),
        ).toBe(true);
    });

    it('is not there without a guide, or for somebody who cannot act', () => {
        const html = renderToStaticMarkup(
            <EmptyState art="storage" title="Nothing" guide={false}>
                Ask an owner.
            </EmptyState>,
        );
        expect(html).not.toContain('Read the guide');
    });
});

/** Renders in the page, for what needs an effect. */
async function shown(node: React.ReactNode, then: () => void) {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    const root = createRoot(document.body.appendChild(document.createElement('div')));
    await act(async () => root.render(node));
    try {
        then();
    } finally {
        act(() => root.unmount());
        document.body.replaceChildren();
        vi.unstubAllGlobals();
    }
}

it('is no part of what a dialog says about itself, and does not take the focus from the safe button', () =>
    shown(
        <Dialog open onClose={() => {}} title="Delete shop?" description="Step 1 of 2" guide="delete-site">
            <button data-autofocus="">Cancel</button>
        </Dialog>,
        () => {
            const dialog = document.querySelector('dialog')!;
            const about = document.getElementById(dialog.getAttribute('aria-describedby')!)!;
            expect(about.textContent).toBe('Step 1 of 2');
            expect(dialog.querySelectorAll(`a[href="${guideHref('delete-site')}"]`)).toHaveLength(1);
            expect(document.activeElement?.textContent).toBe('Cancel');
        },
    ));

describe('the domains of a site', () => {
    const site = { id: 'one', name: 'shop', domain: 'shop.example.com', runtime: 'php' } as SiteDetail;
    const others = ['old.example.com', 'shop.example.net'].map((name) => ({ name, role: 'redirect' as const }));
    const check = (name: string, state: string) => ({
        name,
        state,
        records: [],
        wrong: [],
        addresses: [],
        behind: null,
    });
    const links = async (states: string[]) => {
        answers.splice(
            0,
            answers.length,
            ...[site.domain, ...others.map(({ name }) => name)].map((name, i) => check(name, states[i])),
        );
        const found: string[] = [];
        await shown(
            <SiteDomainsCard site={site} domains={{ others, app_url: 'main', needs_agent: false }} canManage />,
            () => {
                for (const a of document.querySelectorAll(`a[href="${guideHref('domain-not-live')}"]`))
                    found.push(a.closest('li')?.querySelector('a')?.textContent ?? '');
            },
        );
        return found;
    };

    it('has the link once, at the first one that is stuck', async () => {
        expect(await links(['live', 'waiting', 'elsewhere'])).toEqual(['old.example.com']);
        expect(await links(['refused', 'waiting', 'live'])).toEqual(['shop.example.com']);
    });

    it('has none while all is well, or while a certificate comes by itself', async () => {
        expect(await links(['live', 'live', 'proxied'])).toEqual([]);
        expect(await links(['live', 'certificate', 'live'])).toEqual([]);
    });
});
