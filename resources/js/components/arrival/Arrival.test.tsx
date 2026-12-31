// @vitest-environment happy-dom
import { http, router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { SiteDomainsCard } from '@/components/SiteDomains';
import { siteDetail } from '@/lib/siteTesting';
import type { DomainCheck, InFront, SiteArrival, SiteDetail } from '@/types/models';

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => ({ url: '/sites/one', props: {} }),
}));

const site = siteDetail({ id: 'one', runtime: 'php', server_id: 'srv', server_name: 'fra-app-1' });
const names = ['shop.example.com', 'www.shop.example.com', 'shop.example.net'];
/** The page of a site whose domains have this in front. */
function arrival(behind: (InFront | null)[], more: Partial<SiteArrival> = {}): SiteArrival {
    const first = behind.find(Boolean);
    return {
        how: 'direct',
        proxies: [],
        domains: behind.map((seen, at) => ({ name: names[at], main: at === 0, behind: seen })),
        suggested: first ? (first === 'cloudflare' ? 'cloudflare' : 'proxies') : null,
        mixed: behind.includes('cloudflare') && behind.includes('other'),
        blocked: null,
        ...more,
    };
}

let root: Root;
let wide = true;
/** What the check of the domains answers. By default the same as the page. */
let seen: (InFront | null)[] | undefined;
/** Its state for the first domain, when that is another one. */
let state: DomainCheck['state'] | undefined;
const reload = vi.spyOn(router, 'reload').mockImplementation(() => {});
const put = vi.spyOn(router, 'put').mockImplementation(() => {});

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.stubGlobal('matchMedia', () => ({ matches: wide, addEventListener() {}, removeEventListener() {} }));
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
    vi.clearAllMocks();
    wide = true;
    seen = undefined;
    state = undefined;
});

async function show(given: SiteArrival | undefined, canManage = true, more: Partial<SiteDetail> = {}) {
    const domains = given?.domains ?? [];
    vi.spyOn(http.getClient(), 'request').mockResolvedValue({
        status: 200,
        headers: {},
        data: JSON.stringify(
            domains.map(({ name, behind }, at) => {
                const now = seen ? seen[at] : behind;
                const usual = now ? 'proxied' : 'live';
                return {
                    name,
                    behind: now,
                    state: (at === 0 && state) || usual,
                    addresses: [],
                    records: [{ record_type: 'AAAA', value: '2001:db8::7', optional: false, found: false }],
                    wrong: [],
                };
            }),
        ),
    });
    await act(async () => {
        root.render(
            <SiteDomainsCard
                site={{ ...site, ...more }}
                arrival={given}
                domains={{
                    others: domains.slice(1).map(({ name }) => ({ name, role: 'serve' })),
                    app_url: 'main',
                    needs_agent: false,
                }}
                canManage={canManage}
            />,
        );
    });
}

const text = () => document.body.textContent ?? '';
const dialog = () => document.querySelector<HTMLDialogElement>('dialog[open]');
const button = (label: string) =>
    Array.from(document.querySelectorAll('button')).find((item) => item.textContent?.trim().startsWith(label));
const press = (label: string) => act(() => button(label)!.click());
const choose = (way: string) => act(() => dialog()!.querySelector<HTMLInputElement>(`input[value="${way}"]`)!.click());
const chosen = () => dialog()!.querySelector<HTMLInputElement>('input[type="radio"]:checked')!.value;
const fields = () => Array.from(dialog()!.querySelectorAll<HTMLInputElement>('[data-entry]'));
function type(at: number, value: string) {
    act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(fields()[at], value);
        fields()[at].dispatchEvent(new Event('input', { bubbles: true }));
    });
}
const refuse = (errors: Record<string, string>) => act(async () => put.mock.lastCall![2]!.onError!(errors));

it.each(['phone', 'desktop'])('copies each DNS field in Domains on a %s', async (screen) => {
    wide = screen === 'desktop';
    state = 'waiting';
    await show(arrival([null]));
    if (!wide) press(names[0]);
    const card = wide ? document : dialog()!;
    for (const [field, value] of Object.entries({ name: names[0], value: '2001:db8::7' })) {
        const label = `Copy the ${field} of the AAAA record for ${names[0]}`;
        const copy = card.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`);
        await act(async () => copy!.click());
        expect(await navigator.clipboard.readText()).toBe(value);
    }
});

it('keeps a site without a proxy to one line, and says nothing for a panel that does not know it', async () => {
    await show(arrival([null]));
    expect(text()).toContain('How visitors arrive: straight to the server');
    expect(text()).not.toContain('apart');
    await show(arrival([null]), false);
    expect(text()).not.toContain('How visitors arrive');
    await show(undefined);
    expect(text()).not.toContain('How visitors arrive');
});

it('tells what a proxy in front does, and suggests what fits it', async () => {
    await show(arrival(['cloudflare']));
    expect(text()).toContain('Your app cannot tell your visitors apart.');
    expect(text()).toContain('Live, behind Cloudflare');
    press('Set up Cloudflare');
    expect(chosen()).toBe('cloudflare');
    const suggested = () => dialog()!.querySelector('label:has(:checked)')!.textContent;
    expect(suggested()).toContain('Suggested');
    choose('direct');
    expect(suggested()).not.toContain('Suggested');
    expect(dialog()!.textContent).toContain('Sokmo sees Cloudflare in front of this site.');

    act(() => root.render(null));
    await show(arrival(['other']));
    expect(text()).toContain('Live, behind a proxy');
    press('Set up the proxy');
    expect(chosen()).toBe('proxies');
});

it('says once which mode Cloudflare needs, and only for a domain that goes through it', async () => {
    // Without a certificate on the server, this mode gives visitors error 525.
    const line = 'Once the server has a certificate, set the encryption mode at Cloudflare to “Full (strict)”.';
    const said = () => text().split(line).length - 1;
    for (const width of [true, false]) {
        wide = width;
        for (const given of [
            arrival(['cloudflare']),
            arrival([null, 'cloudflare', 'cloudflare']),
            arrival(['cloudflare'], { how: 'cloudflare' }),
        ]) {
            await show(given);
            expect(said()).toBe(1);
            act(() => root.render(null));
        }
        for (const given of [arrival([null]), arrival(['other']), undefined]) {
            await show(given);
            expect(said()).toBe(0);
            act(() => root.render(null));
        }
    }
    // The domain that goes in circles says it already.
    wide = true;
    state = 'circles';
    await show(arrival(['cloudflare', 'cloudflare']));
    expect(text()).toContain('Set the encryption mode there to “Full (strict)”.');
    expect(said()).toBe(0);
    // On a phone it says so only after a tap, so the line stays.
    act(() => root.render(null));
    wide = false;
    await show(arrival(['cloudflare', 'cloudflare']));
    expect(text()).toContain('Goes in circles');
    expect(said()).toBe(1);
    wide = true;
    // Whoever cannot change the site does not get tasks.
    state = undefined;
    act(() => root.render(null));
    await show(arrival(['cloudflare']), false);
    expect(said()).toBe(0);
});

it('saves the choice, stays open with the reason of a busy site, and closes when it is saved', async () => {
    await show(arrival(['cloudflare']));
    press('Set up Cloudflare');
    press('Use Cloudflare');
    expect(put.mock.lastCall![0]).toBe('/sites/one/arrival');
    expect(put.mock.lastCall![1]).toEqual({ how: 'cloudflare', proxies: [] });

    const busy = 'Wait for the deploy, setup or environment update of this site to finish.';
    await refuse({ how: busy });
    expect(dialog()!.querySelector('[role="alert"]')!.textContent).toContain(busy);

    // While it is saved, nothing changes and Escape does not close it.
    act(() => put.mock.lastCall![2]!.onStart!({} as never));
    expect(dialog()!.querySelector<HTMLInputElement>('input[value="direct"]')!.disabled).toBe(true);
    expect(button('Cancel')!.disabled).toBe(true);
    act(() => void dialog()!.dispatchEvent(new Event('cancel', { cancelable: true })));
    expect(dialog()).not.toBeNull();
    act(() => {
        put.mock.lastCall![2]!.onSuccess!({ props: {} } as never);
        put.mock.lastCall![2]!.onFinish!({} as never);
    });
    expect(dialog()).toBeNull();
});

it('takes no whole internet, and puts each refusal under its own address', async () => {
    await show(arrival(['other']));
    press('Set up the proxy');
    press('Use this proxy');
    expect(dialog()!.textContent).toContain('Add the address of your proxy.');
    expect(put).not.toHaveBeenCalled();

    type(0, '0.0.0.0/0');
    expect(dialog()!.textContent).toContain('This is the whole internet. Anybody could make up an address.');
    expect(button('Use this proxy')!.disabled).toBe(true);
    type(0, '10.20.0.0/16');
    expect(dialog()!.textContent).toContain('private network');
    press('Add address');
    press('Add address');
    type(2, 'abc');
    press('Use this proxy');
    // The empty one is not sent, so the second that is sent is the third on the screen.
    expect(put.mock.lastCall![1]).toEqual({ how: 'proxies', proxies: ['10.20.0.0/16', 'abc'] });
    await refuse({ 'proxies.1': '"abc" is not an address or a network.' });
    expect(fields().map((field) => field.getAttribute('aria-invalid'))).toEqual(['false', 'true']);
    expect(dialog()!.querySelector('[role="alert"]')).toBeNull();
    type(1, '203.0.113.10');
    expect(dialog()!.textContent).not.toContain('is not an address');
    expect(button('Use this proxy')!.disabled).toBe(false);
});

it('folds a long list, and shows a wrong one in the folded part', async () => {
    const proxies = Array.from({ length: 50 }, (_, at) => ({ network: `203.0.113.${at + 1}`, private: false }));
    await show(arrival(['other'], { how: 'proxies', proxies }));
    press('Change how visitors arrive');
    expect(fields()).toHaveLength(5);
    expect(button('Add address')!.disabled).toBe(true);
    act(() => dialog()!.querySelector<HTMLButtonElement>('[aria-label="Remove 203.0.113.1"]')!.click());
    press('Use this proxy');
    await refuse({ 'proxies.40': 'No.' });
    expect(fields().map(({ value }) => value)).toContain('203.0.113.42');
    press('Show all 49');
    expect(fields()).toHaveLength(49);
});

it('says which domains one setting does not help', async () => {
    await show(arrival(['cloudflare', null, 'other']));
    expect(text()).toContain('Your app cannot tell some of your visitors apart.');
    expect(text()).toContain('Visitors of shop.example.com come with the address of Cloudflare.');
    expect(text()).toContain('Another proxy stands in front of shop.example.net.');
    await show(arrival(['cloudflare', null, 'other'], { how: 'cloudflare' }));
    expect(text()).toContain('Visitors of shop.example.net come through another proxy and still share one address.');
    await show(arrival(['cloudflare', null], { how: 'cloudflare' }));
    expect(text()).toContain('Your app sees the address of each visitor.');
    // After a failed setup the server still has the file from before.
    for (const late of [{ setup_waiting: true }, { setup_status: 'failed' }] as Partial<SiteDetail>[]) {
        await show(arrival(['cloudflare'], { how: 'cloudflare' }), true, late);
        expect(text()).toContain('once the server has this.');
    }
});

it('tries the same choice again only after a setup that failed', async () => {
    const save = () => dialog()!.querySelector<HTMLButtonElement>('button[type="submit"]')!;
    const given = arrival(['cloudflare'], { how: 'cloudflare' });
    for (const [more, off] of [
        [{}, true],
        [{ setup_status: 'failed', setup_waiting: true }, true],
        [{ setup_status: 'failed' }, false],
    ] as [Partial<SiteDetail>, boolean][]) {
        await show(given, true, more);
        if (!dialog()) press('Change');
        expect(save().disabled).toBe(off);
    }
    act(() => save().click());
    expect(put.mock.lastCall![0]).toBe('/sites/one/arrival');
});

it('offers nothing that the server cannot do, but always the way back', async () => {
    const blocked = 'This needs sokmo-agent 0.16.0 or newer. The server installs it by itself within a day.';
    await show(arrival(['cloudflare'], { blocked }));
    expect(text()).toContain(blocked);
    expect(button('Set up Cloudflare')).toBeUndefined();
    await show(arrival(['cloudflare'], { blocked, how: 'cloudflare' }));
    press('Change how visitors arrive');
    expect(dialog()!.textContent).toContain(blocked);
    const off = Array.from(dialog()!.querySelectorAll<HTMLInputElement>('input[type="radio"]'), (one) => one.disabled);
    expect(off).toEqual([false, true, true]);
    choose('direct');
    press('Save');
    expect(put.mock.lastCall![1]).toEqual({ how: 'direct', proxies: [] });
});

it('shows a member the setting and no button, also on a phone', async () => {
    for (const roomy of [true, false]) {
        wide = roomy;
        await show(arrival(['cloudflare']), false);
        expect(text()).toContain('Ask an owner or admin to set it up.');
        expect(button('Set up')).toBeUndefined();
        await show(arrival(['cloudflare'], { how: 'cloudflare' }), false);
        expect(text()).toContain('Through Cloudflare');
        expect(document.querySelectorAll('button')).toHaveLength(0);
    }
});

it('asks for the setting again only when the check saw something new', async () => {
    await show(arrival(['cloudflare']));
    expect(reload).not.toHaveBeenCalled();
    act(() => root.render(null));
    seen = ['cloudflare'];
    await show(arrival([null]));
    expect(reload).toHaveBeenCalledTimes(1);
    expect(reload).toHaveBeenCalledWith({ only: ['arrival'] });
});
