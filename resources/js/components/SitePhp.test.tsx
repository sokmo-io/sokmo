// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { siteDetail } from '@/lib/siteTesting';
import type { SiteDetail, SitePhp } from '@/types/models';

import { ChangePhp, PhpNews, phpWorks } from './SitePhp';

const remove = vi.hoisted(() => vi.fn());
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    router: { delete: remove },
}));
const panelJson = vi.hoisted(() => vi.fn());
vi.mock('@/lib/panelHttp', () => ({ panelJson, responseStatus: () => 502 }));

let root: Root;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    panelJson.mockReset();
    remove.mockReset();
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});

const site = siteDetail({ runtime: 'php' });
const php: SitePhp = {
    version: '8.4',
    state: 'supported',
    choices: [
        { version: '8.6', state: 'new', installed: false, all_until: '2028-12-31', until: '2030-12-31' },
        { version: '8.5', state: 'suggested', installed: true, all_until: '2027-12-31', until: '2029-12-31' },
        { version: '8.4', state: 'supported', installed: true, all_until: '2026-12-31', until: '2028-12-31' },
        { version: '8.3', state: 'security_only', installed: false, all_until: '2025-12-31', until: '2027-12-31' },
    ],
};
async function open() {
    act(() => root.render(<ChangePhp open site={site} php={php} close={() => {}} />));
    await act(() => new Promise((done) => setTimeout(done, 5)));
}
const radio = (version: string) => document.querySelector<HTMLInputElement>(`input[value="${version}"]`)!;
const submit = () => document.querySelector<HTMLButtonElement>('button[type=submit]')!;

it('marks the versions that the app does not accept, and does not choose one of them', async () => {
    panelJson.mockResolvedValue({
        refused: [
            { version: '8.5', blocked_by: 'acme/pdf' },
            { version: '8.3', blocked_by: null },
        ],
    });
    await open();
    expect(panelJson).toHaveBeenCalledWith(expect.objectContaining({ url: '/sites/shop/php-version' }));
    expect(radio('8.5').disabled && radio('8.3').disabled).toBe(true);
    expect(document.body.textContent).toContain('acme/pdf does not accept it');
    expect(document.body.textContent).toContain('composer.json does not accept it');
    expect(radio('8.5').checked).toBe(false);
    expect(submit().disabled).toBe(true);
    act(() => radio('8.6').click());
    expect(submit().disabled).toBe(false);
    expect(submit().textContent).toContain('Change to PHP 8.6');
    // Both ends are told before the press.
    expect(document.body.textContent).toContain('It worksThe site moves to PHP 8.6');
    expect(document.body.textContent).toContain(`It does not workThe site stays on PHP ${php.version}`);
});

it('offers every version when the repository cannot be read', async () => {
    panelJson.mockRejectedValue(new Error('no'));
    await open();
    expect(document.body.textContent).toContain('could not read which versions your app accepts');
    expect(radio('8.3').disabled).toBe(false);
    expect(radio('8.5').checked).toBe(true);
    expect(submit().disabled).toBe(false);
});

type Leftover = NonNullable<NonNullable<SitePhp['change']>['leftover']>;
function news(leftover?: Leftover, { canManage = true, hours = 0 } = {}) {
    const ended = new Date(Date.now() - hours * 3_600_000).toISOString();
    const php: SitePhp = {
        version: '8.4',
        state: 'supported',
        choices: [],
        change: {
            from: '8.4',
            to: '8.5',
            settings: false,
            state: 'failed',
            log: [
                { at: ended, tone: 'step', text: 'Installing PHP 8.5' },
                { at: ended, tone: 'output', text: 'Setting up php8.5-cli (8.5.14-1) ...' },
            ],
            error: 'The site did not answer.',
            started_at: ended,
            finished_at: ended,
            leftover,
        },
    };
    act(() => root.render(<PhpNews php={php} site={site} canManage={canManage} />));
    return { php, text: document.body.textContent ?? '' };
}
const button = () => document.querySelector<HTMLButtonElement>('button');

it('offers to remove what a failed change left, and starts it with one press', () => {
    const { php, text } = news({ state: 'offered', error: null });
    expect(text).toContain('PHP 8.5 is still on web-1, and nothing uses it.');
    expect(phpWorks(php)).toBe(false);
    // The site can be on another server by now.
    expect(news({ state: 'offered', error: null, server: 'web-0' }).text).toContain('PHP 8.5 is still on web-0');
    act(() => button()!.click());
    expect(remove).toHaveBeenCalledTimes(1);
    expect(remove.mock.calls[0]![0]).toBe('/sites/shop/php-leftover');
    // The panel can refuse, and the button stays.
    const options = remove.mock.calls[0]![1];
    act(() => void options.onStart());
    act(() => {
        options.onError({ leftover: 'web-1 is busy with a backup.' });
        options.onFinish();
    });
    expect(document.body.textContent).toContain('web-1 is busy with a backup.');
    expect(button()!.textContent).toContain('Remove PHP 8.5');
});

it('says nothing about a version that was there before, or to someone who cannot remove it', () => {
    expect(news().text).not.toContain('still on web-1');
    news({ state: 'offered', error: null }, { canManage: false });
    expect(button()).toBeNull();
});

it('shows the removal and how it ended', () => {
    const { php, text } = news({ state: 'removing', error: null }, { hours: 30 });
    expect(phpWorks(php)).toBe(true);
    expect(text).toContain('Removing PHP 8.5 from web-1.');
    expect(document.querySelector('details')!.open).toBe(true);
    // The step goes on while the server prints lines under it.
    expect(text).toContain('Installing PHP 8.5…');
    expect(text).not.toContain('...…');
    expect(news({ state: 'kept', error: 'A site or a service uses it.' }).text).toContain(
        'PHP 8.5 is still on web-1.A site or a service uses it.',
    );
    expect(button()!.textContent).toContain('Remove PHP 8.5');
    expect(news({ state: 'removed', error: null }).text).toContain('PHP 8.5 is removed from web-1.');
    expect(button()).toBeNull();
});

it('does not start a version that lacks an extension of the site', async () => {
    panelJson.mockResolvedValue({ refused: [] });
    const lacking = {
        ...php,
        choices: php.choices.map((choice) => (choice.version === '8.6' ? { ...choice, lacks: ['imagick'] } : choice)),
    };
    act(() =>
        root.render(<ChangePhp open site={site} php={lacking} extensions={['gmp', 'imagick']} close={() => {}} />),
    );
    await act(() => new Promise((done) => setTimeout(done, 5)));
    expect(radio('8.6').disabled).toBe(true);
    expect(document.body.textContent).toContain('web-1 has no imagick for it');
    expect(document.body.textContent).toContain('Its extensions come along: gmp and imagick.');
});

it('says which extension comes, and which one did not', () => {
    const change = {
        from: '8.4',
        to: '8.4',
        settings: false,
        extensions: { added: ['imagick'], removed: [] },
        log: [],
        error: null,
        started_at: new Date().toISOString(),
        finished_at: null,
    };
    act(() => root.render(<PhpNews php={{ ...php, change: { ...change, state: 'running' } }} site={site} canManage />));
    expect(document.body.textContent).toContain('Adding imagick to shop');
    act(() => root.render(<PhpNews php={{ ...php, change: { ...change, state: 'failed' } }} site={site} canManage />));
    expect(document.body.textContent).toContain('imagick was not added');
});

it('says what a retry and more time do, and what is still wrong afterwards', () => {
    const says = (state: 'running' | 'failed', extensions: object, status: SiteDetail['status'] = 'up') => {
        const change = {
            from: '8.4',
            to: '8.4',
            settings: false,
            extensions: { added: [], removed: [], ...extensions },
            state,
            log: [],
            error: null,
            started_at: new Date().toISOString(),
            finished_at: null,
        };
        act(() => root.render(<PhpNews php={{ ...php, change }} site={{ ...site, status }} canManage />));
        return document.body.textContent;
    };
    expect(says('running', { again: ['imagick'] })).toContain('Bringing imagick back on shop');
    expect(says('failed', { again: ['imagick', 'gmp'] })).toContain('imagick and gmp are not back');
    expect(says('running', { longer: ['xdebug'] })).toContain('Keeping xdebug on shop for longer');
    expect(says('failed', { longer: ['xdebug'] })).toContain('The time of xdebug did not change');
    // A site that is down does not keep answering.
    expect(says('running', { again: ['imagick'] })).toContain('The site keeps answering.');
    expect(says('running', { again: ['imagick'] }, 'down')).not.toContain('keeps answering');
    act(() => root.render(<PhpNews php={{ ...php, note: '/up still answers 500.' }} site={site} canManage />));
    expect(document.body.textContent).toBe('/up still answers 500.');
});

it('says how to build for the new version, in the place that builds the site', () => {
    const shown = (builds_on: SiteDetail['builds_on']) => {
        const here = { ...site, builds_on };
        act(() => root.render(<PhpNews site={here} php={{ ...php, built_for: '8.3' }} canManage />));
        return document.body.textContent;
    };
    expect(shown('github')).toContain("PHP_VERSION: '8.4'");
    expect(shown('server')).toContain('The next build on the server uses PHP 8.4.');
    expect(shown('server')).not.toContain('workflow');
});
