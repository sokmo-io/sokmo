// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { DeployDialog, previewDeploy } from './DeployDialog';

const post = vi.hoisted(() => vi.fn());
const panelJson = vi.hoisted(() => vi.fn());
vi.mock('@/lib/panelHttp', () => ({ panelJson, responseStatus: () => 502 }));
vi.mock('@inertiajs/react', () => ({ Link: 'a', router: { post, on: () => () => {} } }));

const NAME = 'shop.customer-support.acme-logistics.example.com';
const plan = {
    name: 'shop',
    site: NAME,
    server: 'app-1',
    branch: 'main',
    sha: 'e19c3f4'.padEnd(40, '0'),
    message: 'Take payments',
    live_sha: null,
};
const record = { record_type: 'A', value: '203.0.113.20', optional: false, found: false };
const ipv6 = { record_type: 'AAAA', value: '2001:db8::20', optional: true, found: false };
const missing = { name: NAME, status: 'missing', addresses: [], records: [record, ipv6], wrong: [], advice: null };
const elsewhere = {
    ...missing,
    status: 'elsewhere',
    addresses: ['198.51.100.7'],
    wrong: [{ record_type: 'A', address: '198.51.100.7' }],
    advice: 'The A record points to 198.51.100.7. Change it to 203.0.113.20.',
};
const partly = {
    ...elsewhere,
    addresses: ['198.51.100.7', '203.0.113.20'],
    records: [{ ...record, found: true }],
    advice: 'One A record points to 198.51.100.7. Remove it.',
};
const here = { ...missing, status: 'matches', addresses: ['203.0.113.20'] };

/** What the panel says about the domain, one answer after the other. The last one stays. */
let answers: unknown[] = [];
let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    panelJson.mockImplementation(({ url }: { url: string }) =>
        url.endsWith('/deploy/domain')
            ? Promise.resolve(answers.length > 1 ? answers.shift() : answers[0])
            : Promise.resolve(plan),
    );
    root = createRoot(document.body.appendChild(document.createElement('div')));
    act(() => root.render(<DeployDialog />));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.clearAllMocks();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

const settle = () => act(async () => await new Promise<void>((done) => setTimeout(done, 5)));
const text = () => document.querySelector('dialog')?.textContent ?? '';
const button = (name: string) =>
    [...document.querySelectorAll('button')].find((item) => item.textContent?.trim().startsWith(name));

async function open(...said: unknown[]) {
    answers = said;
    act(() => previewDeploy('shop'));
    await settle();
}

it.each([
    ['has no DNS record yet', missing],
    ['does not lead to this server yet', elsewhere],
])('says before a deploy that the domain %s, with the record, and still deploys', async (words, answer) => {
    await open(answer);
    expect(text()).toContain(`${NAME} ${words}, so the check at the end of the deploy can’t reach your app.`);
    expect(text()).toContain('203.0.113.20');
    if (answer.advice) expect(text()).toContain(answer.advice);
    expect(text()).not.toContain('Optional');

    act(() => button('Deploy now')!.click());
    expect(post).toHaveBeenCalledOnce();
});

it('copies just the chosen DNS field, including the full name', async () => {
    await open(missing);
    const write = vi.spyOn(navigator.clipboard, 'writeText').mockResolvedValue();
    for (const copy of document.querySelectorAll<HTMLButtonElement>('dialog button[aria-label^="Copy"]')) {
        await act(async () => copy.click());
    }
    expect(write.mock.calls).toEqual([[NAME], [record.value]]);
});

it('says which record to remove when only some of them lead away', async () => {
    await open(partly);
    expect(text()).toContain(`Some visitors of ${NAME} reach another server`);
    expect(text()).toContain('One A record points to 198.51.100.7. Remove it.');
    expect(text()).not.toContain('can’t reach your app');
    expect(text()).not.toContain('does not lead to this server');
});

it('says nothing about the old name when another domain became the main one', async () => {
    await open(missing, { ...here, name: 'new.example.com' });
    act(() => button('Check again')!.click());
    await settle();
    expect(text()).not.toContain('leads to this server now');
    expect(text()).not.toContain('can’t');
    expect(button('Deploy now')!.disabled).toBe(false);
});

it('sees that the domain became right while the dialog is open', async () => {
    await open(missing, elsewhere, here);
    act(() => button('Check again')!.click());
    await settle();
    expect(text()).toContain('does not lead to this server yet');

    act(() => void window.dispatchEvent(new Event('focus')));
    await settle();
    expect(text()).toContain(`${NAME} leads to this server now.`);
    expect(text()).not.toContain('can’t reach your app');
    expect(button('Check again')).toBeUndefined();
});

it('does not say that a domain is right when nobody can see it any more', async () => {
    await open(missing, null);
    act(() => button('Check again')!.click());
    await settle();
    expect(text()).toContain(`Sokmo can’t see where ${NAME} leads now.`);
    expect(button('Check again')).toBeDefined();
});

it('asks again when the dialog opens again', async () => {
    const lookups = () => panelJson.mock.calls.filter(([{ url }]) => url.endsWith('/deploy/domain')).length;
    await open(missing);
    expect(lookups()).toBe(1);
    act(() => button('Cancel')!.click());
    await open(elsewhere);
    expect(lookups()).toBe(2);
    expect(text()).toContain(elsewhere.advice);
    expect(text()).not.toContain('has no DNS record yet');

    act(() => button('Cancel')!.click());
    await open(here);
    expect(lookups()).toBe(3);
    expect(document.querySelector('dialog [role=status]')?.textContent).toBe('');
});

it.each([
    ['nobody can say where the domain leads', Promise.resolve(null)],
    ['the DNS does not answer', new Promise(() => {})],
])('is quiet and ready when %s', async (_, answer) => {
    await open(answer);
    expect(text()).toContain('Take payments');
    expect(document.querySelector('dialog [role=status]')?.textContent).toBe('');
    expect(button('Deploy now')!.disabled).toBe(false);
});
