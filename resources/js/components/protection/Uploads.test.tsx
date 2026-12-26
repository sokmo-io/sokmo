// @vitest-environment happy-dom
import { http, router } from '@inertiajs/react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import type { ProtectionLine, ProtectionSeen, RefusedFile, SiteDetail, SiteProtection } from '@/types/models';

import { ProtectionPanel } from './ProtectionPanel';

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Link: 'a',
    usePage: () => ({ url: '/sites/one/protection', props: {} }),
}));

const site = { id: 'one', name: 'shop', status: 'up', runtime: 'php', setup_status: 'ok' } as SiteDetail;
const now = new Date().toISOString();
const ago = (days: number) => new Date(Date.now() - days * 86_400_000).toISOString();
const uploads: SiteProtection['uploads'] = { on: true, arrive: { on: true, needs: null }, open: { on: true } };
const files = { reached: 214, scripts: 4, unchecked: 0, at_least: false };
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
        sign_in: { on: true, path: '/login', per_minute: 5, steps: [3, 5], only_watches: false, unseen: null },
        site: { on: true, per_minute: 300, steps: [60, 300] },
    },
    uploads,
    hours: [{ at: now, through: 8420, uploads: 3, files }],
    counted_at: now,
    allowed: [],
    alert: null,
};
const watch = { mode: 'watch' as const, watch: { started_at: ago(2), ends_at: ago(-5), over: false } };
const allow = (path: string) => ({ what: 'path' as const, check: 'uploads' as const, path });
const file: RefusedFile = {
    at: now,
    why: 'no_picture',
    says: 'jpg',
    size: 2150,
    path: '/profile/photo',
    address: '203.0.113.24',
    same_visitor: 3,
    refused: true,
    never: false,
    allow: allow('/profile/photo'),
};
const line: ProtectionLine = {
    check: 'uploads',
    paths: ['/profile/photo'],
    count: 3,
    addresses: ['203.0.113.24'],
    address_count: 1,
    last: now,
    always: false,
    allow: allow('/profile/photo'),
};
const answer = (named: RefusedFile[]): ProtectionSeen => ({
    asked_at: now,
    zone: 'UTC',
    since: ago(0.2),
    silence: null,
    cut: false,
    unknown: false,
    lines: named.length > 0 ? [line] : [],
    files: named,
    bars: null,
    busiest: [],
    question: null,
});

let root: Root;
let wide = true;
const put = vi.spyOn(router, 'put').mockImplementation(() => {});
const post = vi.spyOn(router, 'post').mockImplementation(() => {});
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

async function show(more: Partial<SiteProtection> = {}, named: RefusedFile[] = [], canManage = true) {
    request.mockResolvedValue({ status: 200, headers: {}, data: JSON.stringify(answer(named)) });
    await act(async () => {
        root.render(<ProtectionPanel site={site} protection={{ ...on, ...more }} canManage={canManage} />);
    });
}
const dialog = () => document.querySelector<HTMLDialogElement>('dialog[open]');
const card = () => document.querySelector('[aria-labelledby="protection-uploads"]')?.textContent;
const button = (label: string) =>
    Array.from((dialog() ?? document).querySelectorAll('button')).find((one) =>
        (one.getAttribute('aria-label') ?? one.textContent)?.trim().startsWith(label),
    );
const press = (label: string) => act(async () => button(label)!.click());
const switches = () => Array.from(dialog()!.querySelectorAll<HTMLInputElement>('input[role="switch"]'));

it('shows where the files went, and their sum', async () => {
    await show();
    for (const words of ['221', 'files sent', '214reached the app', '4open without scripts', '3refused'])
        expect(card()).toContain(words);
    expect(card()).not.toContain('not checked');
});

it('refuses nothing while it watches, and does not say that files open without scripts', async () => {
    await show(watch);
    expect(card()).toContain('218normal');
    expect(card()).toContain('3would be refused');
    expect(card()).not.toContain('open without scripts');
});

it('has no card while it is off, or while the check is off', async () => {
    await show({ mode: 'off' });
    expect(card()).toBeUndefined();
    await show({ uploads: { ...uploads, on: false } });
    expect(card()).toBeUndefined();
    expect(document.body.textContent).toContain('Files are not checked.');
});

it('names files that were not checked only when there are some', async () => {
    await show({ hours: [{ at: now, through: 9, files: { reached: 1, scripts: 0, unchecked: 2, at_least: true } }] });
    expect(card()).toContain('2were not checked');
    expect(card()).toContain('The server could not count all of them');
    expect(card()).not.toContain('refused');
    expect(document.body.textContent).not.toContain('Nothing needs you');
});

it('says that nobody sent a file, or that nothing is counted yet', async () => {
    await show({ hours: [{ at: now, through: 9 }] });
    expect(card()).toContain('No files were sent today.');
    await show({ hours: [], counted_at: null });
    expect(card()).toContain('No files are counted yet.');
});

it('has no numbers for Rust and Go, and only the second part can be chosen', async () => {
    await show({ hours: [{ at: now, through: null }], uploads: { ...uploads, arrive: { on: true, needs: 'php' } } });
    expect(card()).toBe('Uploaded filesOpen without scriptsSVG and HTML files show, but run nothing.');
    await press('Choose what it does');
    expect(dialog()!.textContent).toContain('This check needs a PHP site.');
    expect(switches().map(({ checked, disabled }) => [checked, disabled])).toEqual([
        [false, true],
        [true, false],
    ]);
});

it('says why an app with its own file is not checked', async () => {
    await show({ hours: [], uploads: { ...uploads, arrive: { on: true, needs: 'own_prepend' } } });
    expect(card()).toContain('auto_prepend_file in public/.user.ini');
    await press('Choose what it does');
    expect(switches()[0]).toMatchObject({ checked: false, disabled: true });
});

it('says that the server cannot check files now, and leaves the choice free', async () => {
    await show({ hours: [], uploads: { ...uploads, arrive: { on: true, needs: 'file' } } });
    expect(card()).toContain('The server cannot write the file that checks them');
    expect(document.body.textContent).toContain('It is on. Uploaded files are not checked now.');
    expect(document.body.textContent).not.toContain('Nothing needs you');
    await press('Choose what it does');
    expect(switches()[0]).toMatchObject({ checked: true, disabled: false });
    await act(async () => switches()[0].click());
    await press('Save');
    expect(put.mock.lastCall!.slice(0, 2)).toEqual(['/sites/one/protection', { uploads: { arrive: false } }]);
});

it('says nothing about that file when nobody asked for the check', async () => {
    await show({ hours: [], uploads: { ...uploads, arrive: { on: false, needs: 'file' } } });
    expect(card()).toContain('Files are not checked when they arrive.');
    expect(card()).not.toContain('The server cannot write');
});

it('saves only the part that somebody changed', async () => {
    await show();
    await press('Choose what it does');
    expect(button('Save')!.disabled).toBe(true);
    await act(async () => switches()[1].click());
    await press('Save');
    expect(put.mock.lastCall!.slice(0, 2)).toEqual(['/sites/one/protection', { uploads: { open: false } }]);
});

it.each([
    ['no_picture', 'jpg', 'This file is not a photo', 'Photo, JPG', 'Not a photo'],
    ['code_in_picture', 'png', 'This photo has code in it', 'Photo, PNG', 'Photo with PHP code'],
    ['script', 'jpg', 'This file is a script', 'Photo, JPG', 'PHP script'],
    ['script', 'php', 'This file is a script', null, 'PHP script'],
    ['server_file', 'htaccess', 'This file changes how a server works', null, 'Settings file'],
] as const)('opens a refused file: %s, %s', async (why, says, title, said, is) => {
    await show({}, [{ ...file, why, says }]);
    await press('Look');
    expect(dialog()!.querySelector('h2')!.textContent).toBe(title);
    expect(dialog()!.textContent).toContain(`It is${is}`);
    if (said) expect(dialog()!.textContent).toContain(`It says${said}`);
    else expect(dialog()!.textContent).not.toContain('It says');
    expect(dialog()!.textContent).toContain('3 such files');
});

it('never allows a file that changes the server', async () => {
    await show({}, [{ ...file, why: 'server_file', says: 'htaccess', allow: null }]);
    await press('Look');
    expect(button('Allow here')).toBeUndefined();
    expect(dialog()!.textContent).toContain('This can never be allowed, on any page.');
});

it('asks before it allows a page, and says that Livewire has one page for all forms', async () => {
    const path = '/livewire/upload-file';
    await show({}, [{ ...file, path, allow: allow(path) }]);
    await press('Look');
    await press('Allow here');
    const words = dialog()!.textContent;
    expect(words).toContain(`Allow scripts at ${path}?`);
    expect(words).toContain('All forms made with Livewire');
    expect(words.indexOf('can send scripts to your app')).toBeLessThan(words.indexOf('All forms made'));
    await press('Allow');
    expect(post.mock.lastCall!.slice(0, 2)).toEqual(['/sites/one/protection/allowed', allow(path)]);
});

it('goes from file to file, and says when Watch only counted one', async () => {
    // The server took On after the panel had it, so only the server knows.
    await show({ since: ago(9) }, [file, { ...file, why: 'script', refused: false }, { ...file, refused: null }]);
    await press('Look');
    expect(dialog()!.textContent).toContain('before shop got it');
    expect(button('Newer file')!.disabled).toBe(true);
    await press('Older file');
    expect(dialog()!.textContent).toContain('This file is a script');
    expect(dialog()!.textContent).toContain('shop got it, because Protection only watched.');
    expect(dialog()!.textContent).toContain('Your app got the file as usual.');
    await press('Older file');
    expect(dialog()!.textContent).toContain('The server did not note whether your app got it.');
    expect(dialog()!.textContent).not.toMatch(/Refused|before shop got it|only watched|failed upload/);
});

it('shows no address and no files to people who may only look', async () => {
    await show({}, [file], false);
    expect(request).not.toHaveBeenCalled();
    expect(card()).toContain('3refused');
    expect(button('Look')).toBeUndefined();
    expect(button('Choose what it does')).toBeUndefined();
});

it('draws requests in the picture, and files only in their own card', async () => {
    const picture = () => document.querySelector('[aria-labelledby="protection-title"]')!.textContent;
    await show({ hours: [{ at: now, through: 1, uploads: 3, files }] }, [file]);
    expect(picture()).toContain('1 request let through, 0 requests refused');
    expect(picture()).toContain('A normal day.');
    expect(card()).toContain('3refused');
    await show({ hours: [{ at: now, through: 1, wordpress: 2, uploads: 3, files }] }, [file]);
    expect(picture()).toContain('1 request let through, 2 requests refused');
});

it('counts files alone as something that Watch found', async () => {
    await show({
        mode: 'watch',
        watch: { started_at: ago(7), ends_at: ago(0), over: true },
        hours: [{ at: ago(1), through: 9, uploads: 3 }],
    });
    expect(document.querySelector('#protection-title')!.textContent).toBe(
        'Watch is over. It would have refused 3 files.',
    );
});

it('asks about files when far more than usual are refused', async () => {
    const alert = { check: 'uploads' as const, since: now, refused: 64, addresses: 3, before: 2, before_days: 7 };
    await show({ alert }, [file]);
    const words = document.querySelector('[aria-labelledby="protection-alert"]')!.textContent;
    expect(words).toContain('Protection refuses far more files than usual.');
    expect(words).toContain('64 files since');
    expect(words).not.toContain('limit');
    expect(words).toContain('SVG and HTML files still open without scripts.');
    expect(button('Raise the limit')).toBeUndefined();
    await press('Look at the files');
    expect(dialog()!.textContent).toContain('This file is not a photo');
    await press('Close');
    // Only the part that the alert is about. Files go on opening without scripts.
    await press('Turn the check off');
    expect(put.mock.lastCall![1]).toEqual({ uploads: { arrive: false } });
});
