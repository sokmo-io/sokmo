// @vitest-environment happy-dom
import { http, router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { siteDetail } from '@/lib/siteTesting';
import type { ProtectionLine, ProtectionSeen, SiteProtection } from '@/types/models';

import { ProtectionPanel } from './ProtectionPanel';

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => ({ url: '/sites/one/protection', props: {} }),
}));

const site = siteDetail({ id: 'one', runtime: 'php' });
const now = new Date().toISOString();
const ago = (days: number) => new Date(Date.now() - days * 86_400_000).toISOString();
const steps = [3, 5, 10, 15, 20, 30, 45, 60];
const on: SiteProtection = {
    mode: 'on',
    since: ago(9),
    web_server: 'nginx',
    watch: null,
    scanners: { on: true, has: [] },
    limits: {
        on: true,
        needs: null,
        behind: null,
        sign_in: { on: true, path: '/login', per_minute: 5, steps, only_watches: false, unseen: null },
        site: { on: true, per_minute: 300, steps: [60, 120, 300, 600] },
    },
    uploads: { on: true, arrive: { on: true, needs: null }, open: { on: true } },
    hours: [{ at: now, through: 8420, wordpress: 121, secret_files: 41, sign_in: 19 }],
    counted_at: now,
    allowed: [{ id: 'a1', what: 'address', value: '203.0.113.80', check: 'sign_in', by: 'Alex', at: now }],
    alert: null,
};
const three = ['203.0.113.24', '203.0.113.61', '2001:db8:4f::/64'];
const tries: ProtectionLine = {
    check: 'sign_in',
    paths: ['/login'],
    count: 19,
    addresses: three,
    address_count: 3,
    last: now,
    always: false,
    allow: { what: 'address', check: 'sign_in', addresses: three },
};
const answer: ProtectionSeen = {
    asked_at: now,
    zone: 'UTC',
    since: ago(0.2),
    silence: null,
    cut: false,
    unknown: false,
    lines: [tries],
    bars: null,
    busiest: [],
    question: null,
    files: [],
};
const over = { started_at: ago(7), ends_at: ago(0), over: true };
const question = {
    check: 'sign_in' as const,
    address: '203.0.113.80',
    count: 46,
    days: [{ day: ago(3).slice(0, 10), count: 46 }],
    hours: [9],
    weekend: false,
};
const alert = { check: 'sign_in' as const, since: now, refused: 1265, addresses: 3, before: 46, before_days: 7 };

let root: Root;
let wide = true;
const put = vi.spyOn(router, 'put').mockImplementation(() => {});
const post = vi.spyOn(router, 'post').mockImplementation(() => {});
const remove = vi.spyOn(router, 'delete').mockImplementation(() => {});
const request = vi.spyOn(http.getClient(), 'request');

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
});

async function show(
    more: Partial<SiteProtection> | null = {},
    { seen = {}, canManage = true }: { seen?: Partial<ProtectionSeen> | 'down'; canManage?: boolean } = {},
) {
    if (seen === 'down') request.mockRejectedValue(new Error('down'));
    else request.mockResolvedValue({ status: 200, headers: {}, data: JSON.stringify({ ...answer, ...seen }) });
    await act(async () => {
        root.render(<ProtectionPanel site={site} protection={more && { ...on, ...more }} canManage={canManage} />);
    });
}

const text = () => document.body.textContent ?? '';
const dialog = () => document.querySelector<HTMLDialogElement>('dialog[open]');
const buttons = () => Array.from((dialog() ?? document).querySelectorAll('button'));
const button = (label: string) =>
    buttons().find(
        (one) => one.textContent?.trim().startsWith(label) || one.getAttribute('aria-label')?.startsWith(label),
    );
const press = (label: string) => act(async () => button(label)!.click());
const mode = (name: string) =>
    Array.from(document.querySelectorAll<HTMLButtonElement>('[role="radio"]')).find((one) =>
        one.getAttribute('aria-label')?.startsWith(name),
    )!;
const chosen = (name: string) => mode(name).getAttribute('aria-checked') === 'true';
/** What the last visit of this kind sent, and to where. */
const sent = (spy: typeof put | typeof post) => spy.mock.lastCall!.slice(0, 2);

it('is off at first, asks the server nothing, and suggests to watch', async () => {
    await show({ mode: 'off', hours: [], allowed: [] });
    expect(request).not.toHaveBeenCalled();
    expect(text()).toContain('Suggested');
    expect(text()).not.toContain('What it checks');
    await act(async () => mode('Watch').click());
    expect(sent(put)).toEqual(['/sites/one/protection', { mode: 'watch' }]);
});

it('does not say that nothing is checked until the server took Off', async () => {
    const off = { mode: 'off' as const, hours: [], allowed: [] };
    await show(off);
    expect(text()).toContain('Nothing is checked');
    await show({ ...off, off_waits: true });
    expect(text()).toContain('Off has not reached the server yet, so Protection can still work there.');
    expect(text()).not.toContain('Nothing is checked');
    expect(chosen('Off')).toBe(true);
});

it('shows the new mode at once, and the old one with the reason when it is refused', async () => {
    await show();
    act(() => mode('Off').click());
    const options = put.mock.lastCall![2]!;
    act(() => options.onStart!({} as never));
    expect(chosen('Off')).toBe(true);
    act(() => mode('Watch').click());
    expect(put).toHaveBeenCalledTimes(1);
    act(() => {
        options.onError!({ mode: 'A deploy runs now. Try again when it is done.' });
        options.onFinish!({} as never);
    });
    expect(chosen('On')).toBe(true);
    expect(text()).toContain('A deploy runs now.');
});

it('counts what was refused today, with who and where from the server', async () => {
    await show();
    expect(request.mock.lastCall![0].url).toMatch(/^\/sites\/one\/protection\/seen\?zone=/);
    expect(text()).toContain('8,420');
    expect(text()).toContain('181');
    expect(text()).toContain('3 addresses');
    expect(text()).toContain('5 at once, then one every 12 seconds.');
});

it('goes on without the server, and says what is missing', async () => {
    await show({}, { seen: 'down' });
    expect(text()).toContain('The server did not answer, so the addresses are missing.');
    expect(text()).toContain('121');
    await show({}, { seen: 'down' });
    request.mockResolvedValue({ status: 200, headers: {}, data: JSON.stringify(answer) });
    await press('Ask again');
    expect(text()).not.toContain('did not answer');
    expect(text()).toContain('3 addresses');
});

it('says so when the list of the server was full', async () => {
    await show({}, { seen: { cut: true } });
    expect(text()).toContain('the real numbers are higher');
});

it('allows only the addresses that stay chosen', async () => {
    await show();
    await press('Allow');
    expect(dialog()!.textContent).toContain('Allow sign-in tries from 3 addresses?');
    act(() => dialog()!.querySelectorAll<HTMLInputElement>('input[type="checkbox"]')[1].click());
    expect(dialog()!.textContent).toContain('from 2 addresses?');
    await press('Allow');
    expect(sent(post)).toEqual([
        '/sites/one/protection/allowed',
        { what: 'address', check: 'sign_in', addresses: [three[0], three[2]] },
    ]);
    act(() => post.mock.lastCall![2]!.onError!({ 'addresses.0': 'This is an address of Cloudflare.' }));
    expect(dialog()!.textContent).toContain('This is an address of Cloudflare.');
    act(() => post.mock.lastCall![2]!.onSuccess!({} as never));
    expect(dialog()).toBeNull();
});

it('allows the page that most of the refused requests asked for', async () => {
    const page = { what: 'path' as const, path: '/hooks/pay' };
    await show({}, { seen: { lines: [{ ...tries, check: 'site', paths: [page.path, '/'], allow: page }] } });
    await press('Allow');
    expect(dialog()!.textContent).toContain('Allow any number of requests to /hooks/pay?');
    expect(dialog()!.textContent).toContain('Only this page. The rest of the site keeps the limit.');
    await press('Allow');
    expect(sent(post)).toEqual(['/sites/one/protection/allowed', page]);
});

it('takes back what was allowed', async () => {
    await show();
    await press('Undo');
    expect(remove.mock.lastCall![0]).toBe('/sites/one/protection/allowed/a1');
    act(() => remove.mock.lastCall![1]!.onError!({ mode: 'A deploy runs now.' }));
    expect(document.querySelector('li [role="alert"]')?.textContent).toBe('A deploy runs now.');
});

it('saves a limit only when somebody asks, and all changes together', async () => {
    await show();
    await press('Higher: Sign-in');
    await press('Higher: Sign-in');
    await press('Lower: Requests');
    expect(put).not.toHaveBeenCalled();
    expect(text()).toContain('15 at once');
    await press('Save the limits');
    expect(sent(put)).toEqual(['/sites/one/protection', { sign_in: { per_minute: 15 }, site: { per_minute: 120 } }]);
    await press('Undo');
    expect(text()).toContain('5 at once, then one every 12 seconds.');
});

it('keeps a limit that nobody saved yet when the other one is saved elsewhere', async () => {
    const { limits } = on;
    await show();
    await press('Lower: Requests');
    await press('Higher: Sign-in');
    await show({ limits: { ...limits, sign_in: { ...limits.sign_in, per_minute: 20 } } });
    expect(text()).toContain('20 at once');
    await press('Save the limit');
    expect(sent(put)).toEqual(['/sites/one/protection', { site: { per_minute: 120 } }]);
    await show({ limits: { ...limits, site: { ...limits.site, per_minute: 600 } } });
    expect(button('Save the limit')).toBeUndefined();
});

it('asks after Watch whether an address belongs to the owner, and lets them decide later', async () => {
    const watching = { mode: 'watch' as const, watch: over, hours: [{ at: ago(2), through: 90, sign_in: 46 }] };
    await show(watching, { seen: { question, since: over.started_at, lines: [] } });
    expect(text()).toContain('Are these your people?');
    expect(text()).toContain('203.0.113.80');
    expect(document.querySelector('[role="radio"]')).toBeNull();
    await press('No, keep');
    expect(sent(put)).toEqual(['/sites/one/protection', { keep: 'sign_in' }]);
    act(() => put.mock.lastCall![2]!.onError!({ keep: 'A deploy runs now.' }));
    expect(text()).toContain('A deploy runs now.');
    await press('Turn on');
    expect(sent(put)).toEqual(['/sites/one/protection', { mode: 'on' }]);
    await press('Watch longer');
    expect(sent(put)).toEqual(['/sites/one/protection', { mode: 'watch' }]);
    await press('Yes, allow');
    expect(dialog()!.textContent).toContain('Allow sign-in tries from 203.0.113.80?');
});

const waits = { limits: { ...on.limits, sign_in: { ...on.limits.sign_in, only_watches: true } } };

// The server forgets who it was after 14 days, and sometimes it does not answer.
it.each([{ question: null }, 'down'] as const)('can start a limit that waits for an answer: %j', async (seen) => {
    await show(waits, { seen });
    expect(text()).toContain('The sign-in limit still only counts');
    await press('Start the limit');
    expect(sent(put)).toEqual(['/sites/one/protection', { keep: 'sign_in' }]);
    await show(waits, { seen, canManage: false });
    expect(button('Start the limit')).toBeUndefined();
    await show({}, { seen });
    expect(button('Start the limit')).toBeUndefined();
});

const cannotStart = [
    ['both limits are off', { on: false }],
    ['this limit is off', { sign_in: { ...waits.limits.sign_in, on: false } }],
    ['the real address is missing', { needs: 'real_address' as const }],
] as const;
it.each(cannotStart.flatMap(([why, limits]) => [null, question].map((asked) => [why, asked, limits] as const)))(
    'has nothing to start while %s, with the question %j',
    async (_, asked, limits) => {
        await show({ limits: { ...waits.limits, ...limits } }, { seen: { question: asked } });
        expect(request).toHaveBeenCalledOnce();
        expect(button('Start the limit')).toBeUndefined();
        expect(button('No, keep')).toBeUndefined();
        expect(text()).not.toContain('One question is still open');
    },
);

it('asks about the address while the server knows it', async () => {
    await show(waits, { seen: { question } });
    expect(text()).toContain('Are these your people?');
    expect(button('Start the limit')).toBeUndefined();
});

it('hides a question that is answered, and asks the server again', async () => {
    await show({ mode: 'watch', watch: over }, { seen: { question } });
    await press('No, keep');
    const asks = request.mock.calls.length;
    request.mockResolvedValue({ status: 200, headers: {}, data: JSON.stringify({ ...answer, asked_at: 'later' }) });
    await act(async () => put.mock.lastCall![2]!.onSuccess!({} as never));
    expect(text()).not.toContain('Are these your people?');
    expect(request.mock.calls.length).toBe(asks + 1);
});

it('keeps a limit on when it refuses far more, and leaves the choice to the owner', async () => {
    const busiest = [
        { address: three[0], most: 28 },
        { address: three[1], most: 17 },
    ];
    const bars = { check: 'sign_in' as const, minutes: 5, from: ago(0.1), counts: [0, 4, 9] };
    await show({ alert }, { seen: { busiest, bars } });
    expect(text()).toContain('The sign-in limit refuses far more than usual.');
    expect(text()).toContain('The limit stays on.');
    expect(button('Allow the 3 addresses')).toBeDefined();
    await press('Raise the limit');
    // The first step that lets the busiest of them through.
    expect(dialog()!.textContent).toContain('All 2 addresses stay under it.');
    await press('Lower');
    expect(dialog()!.textContent).toContain('1 of 2 addresses stays under it.');
    await press('Raise to 20');
    expect(sent(put)).toEqual(['/sites/one/protection', { sign_in: { per_minute: 20 } }]);
    act(() => put.mock.lastCall![2]!.onSuccess!({} as never));
    await press('Turn the limit off');
    expect(sent(put)).toEqual(['/sites/one/protection', { sign_in: { on: false } }]);
});

it('says why limits wait, and what to do about it', async () => {
    const limits = { ...on.limits, needs: 'real_address' as const, behind: 'cloudflare' as const };
    await show({ limits });
    expect(text()).toContain('Sokmo cannot tell your visitors apart yet.');
    expect(document.querySelector('a[href="/sites/one/settings"]')?.textContent).toBe('Set up Cloudflare');
    expect(
        document.querySelectorAll<HTMLInputElement>('input[role="switch"], input[type="checkbox"]')[1].disabled,
    ).toBe(true);
    await show({ web_server: 'caddy', limits: { ...on.limits, needs: 'nginx' } });
    expect(text()).toContain('This limit needs Nginx, and this server has Caddy.');
    expect(text()).not.toContain('tell your visitors apart');
});

it('names the pages that the app has itself', async () => {
    await show({ scanners: { on: true, has: ['wordpress'] } });
    expect(text()).toContain('Your app has WordPress pages itself, so those stay open.');
});

it('shows both lines of a check as one, and says what stays refused', async () => {
    const wordpress = {
        ...tries,
        check: 'wordpress' as const,
        count: 100,
        address_count: 3,
        always: true,
        allow: null,
    };
    const lines: ProtectionLine[] = [
        { ...wordpress, paths: ['/wp-login.php'] },
        { ...wordpress, paths: ['/wp-admin/'], count: 21, always: false, allow: { what: 'pages', check: 'wordpress' } },
    ];
    await show({}, { seen: { lines } });
    expect(text()).toContain('/wp-login.php, /wp-admin/');
    expect(text()).toContain('121');
    await press('3 addresses');
    expect(dialog()!.textContent).toContain('always refuses some of them, such as /wp-login.php.');
    await press('Allow');
    expect(dialog()!.textContent).toContain('So do files such as /wp-login.php, as on every site.');
});

it('does not say what an app has before its code was read', async () => {
    await show({ scanners: { on: true, has: [], unread: true } });
    expect(text()).toContain('Until then it refuses only secret files');
    expect(text()).not.toContain('has none of them');
});

it('leaves everything to look at for people who may not change it', async () => {
    await show({ alert }, { canManage: false });
    expect(request).not.toHaveBeenCalled();
    expect(text()).toContain('Only an owner or admin can change this.');
    expect(text()).toContain('121');
    const active = buttons().filter((one) => !one.disabled && one.getAttribute('aria-checked') !== 'true');
    expect(active.map((one) => one.textContent)).toEqual([]);
    expect(document.querySelector('input')).toBeNull();
});

it('says when the agent of the server is too old', async () => {
    await show(null);
    expect(text()).toContain('This needs sokmo-agent 0.16.0 or newer.');
    expect(document.querySelector('button')).toBeNull();
});

it('opens a row and a limit in a sheet on a phone', async () => {
    wide = false;
    await show();
    await press('Sign-in tries');
    expect(dialog()!.textContent).toContain(three[2]);
    await press('Allow');
    expect(dialog()!.textContent).toContain('Allow sign-in tries from 3 addresses?');
    await press('Cancel');
    const limit = Array.from(document.querySelectorAll('button')).find((one) =>
        one.textContent?.startsWith('Sign-intries'),
    )!;
    await act(async () => limit.click());
    expect(dialog()!.textContent).toContain('Sign-in limit');
    await press('Higher');
    await press('Save');
    expect(sent(put)).toEqual(['/sites/one/protection', { sign_in: { per_minute: 10 } }]);
});

const older = 'This needs sokmo-agent 0.16.0 or newer. The server installs it by itself within a day.';

it('says what the server lacks, and leaves only the way to Off', async () => {
    await show({ mode: 'watch', watch: { ...over, over: false }, needs_agent: older });
    expect(text()).toContain(older);
    expect(request).not.toHaveBeenCalled();
    expect(text()).not.toContain('What it checks');
    expect(mode('On').disabled).toBe(true);
    await act(async () => mode('Off').click());
    expect(sent(put)).toEqual(['/sites/one/protection', { mode: 'off' }]);
    await show({ mode: 'watch', watch: { ...over, over: false }, needs_agent: older }, { canManage: false });
    expect(mode('Off').disabled).toBe(true);
});

it('says when some of the numbers may be from before it was on', async () => {
    const words = 'Some of these may only have been counted.';
    const early = { at: ago(0.5), through: 1, wordpress: 7, only_counted: true };
    vi.useFakeTimers({ toFake: ['Date'], now: new Date(now) });
    await show({ since: ago(0), hours: [{ ...early, at: now }] });
    expect(text()).toContain(words);
    // Those hours are not in what the page shows.
    await show({ since: ago(9), hours: [{ ...early, at: ago(2) }, ...on.hours] });
    expect(text()).not.toContain(words);
    vi.useRealTimers();
});

it('never says "nobody" when the server counted something unknown', async () => {
    const words = 'The server counted something that Sokmo did not know.';
    const unknown = { at: now, through: 9, unknown: true };
    for (const canManage of [true, false]) {
        await show({ hours: [unknown] }, { seen: { lines: [], unknown: true }, canManage });
        expect(text()).toContain(words);
        expect(text()).not.toMatch(/nobody (was|so far)|\b0 requests|real numbers are higher/i);
        await show({ hours: [{ ...unknown, wordpress: 4 }] }, { seen: { lines: [], unknown: true }, canManage });
        expect(text()).toContain('4 requests refused');
        expect(text()).toContain(words);
    }
    // The page can be older than what the server says now.
    await show({ hours: [{ at: now, through: 9 }] }, { seen: { lines: [], unknown: true } });
    expect(text()).toContain(words);
    expect(text()).not.toMatch(/nobody (was|so far)|refused nobody/i);
    await show({ mode: 'watch', watch: over, hours: [unknown] }, { seen: { lines: [] } });
    expect(text()).toContain(`Watch is over. ${words}`);
    expect(text()).not.toMatch(/nobody (was|so far)|refused nobody/i);
});

it('says how often the numbers come', async () => {
    await show({ hours: [], counted_at: null }, { seen: { lines: [] } });
    expect(text()).toContain('The numbers come every 5 minutes.');
});

it('says that a visitor is allowed when the server keeps the address back', async () => {
    await show({ allowed: [{ ...on.allowed[0], value: null }] }, { canManage: false });
    expect(text()).toContain("A visitor's address");
    expect(text()).toContain('No sign-in limit. By Alex');
});

it('sends nothing old by itself after a restore, and everything with one button', async () => {
    const held = 'The server can have newer settings than these.';
    for (const mode of ['on', 'off'] as const) {
        await show({ mode, held: true });
        expect(text()).toContain(held);
        expect(text()).not.toContain('Nothing is checked');
        expect(text()).not.toContain('Nothing needs you');
        await press('Send these settings');
        expect(sent(put)).toEqual(['/sites/one/protection', {}]);
        const options = put.mock.lastCall![2]!;
        act(() => {
            options.onError!({ mode: 'A deploy runs now. Try again when it is done.' });
            options.onFinish!({} as never);
        });
        expect(text()).toContain('A deploy runs now.');
    }
    await show();
    expect(text()).not.toContain(held);
});
