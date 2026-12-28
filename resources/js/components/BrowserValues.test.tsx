// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vite-plus/test';

import { buildFileLines } from '@/components/BrowserValues';
import { defaultType, maybePrivate } from '@/lib/envSecrets';
import type { LeftOut } from '@/types/models';
import { EnvironmentPanel } from '@/pages/Sites/Environment';
import goFile from '../../../ops/github-actions/deploy-go.yml?raw';
import phpFile from '../../../ops/github-actions/deploy-php.yml?raw';
import rustFile from '../../../ops/github-actions/deploy-rust.yml?raw';
import names from '../../../tests/fixtures/browser-names.json?raw';

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    usePage: () => ({ url: '/sites/shop/environment', props: {} }),
}));

let root: Root;
const base = {
    id: 'shop',
    name: 'shop',
    slug: 'shop',
    base_dir: '/home/app/shop',
    domain: 'shop.test',
    status: 'up',
    release_sha: 'abc1234',
    repository: 'acme/shop',
    branch: 'feature/new shop',
} as const;

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    history.replaceState(null, '', '/sites/shop/environment');
    root = createRoot(document.body.appendChild(document.createElement('div')));
});

afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

type Names = Array<string | { key: string; type: 'config' | 'secret' }>;
function show(site: object, names: Names, changed: Names = [], leftOut?: Record<string, LeftOut>) {
    // The type that the editor gives a new key.
    const typed = (list: Names) =>
        list.map((entry) => (typeof entry === 'string' ? { key: entry, type: defaultType(entry, '') } : entry));
    const keys = typed(names);
    act(() =>
        root.render(
            <EnvironmentPanel
                site={{ ...base, runtime: 'php', ...site }}
                keys={keys}
                nextBuild={typed(changed)}
                leftOut={leftOut}
                can_manage
            />,
        ),
    );
    return document.body.textContent ?? '';
}
const lines = () => {
    const write = vi.fn(() => Promise.resolve());
    vi.stubGlobal('navigator', Object.create(navigator, { clipboard: { value: { writeText: write } } }));
    const button = [...document.querySelectorAll('button')].find((one) => one.textContent?.includes('Copy the lines'));
    act(() => button?.click());
    return button ? String(write.mock.calls.at(0)?.at(0)) : null;
};
const link = () => document.querySelector<HTMLAnchorElement>('a[href^="https://github.com/"]')?.getAttribute('href');

describe('the mark of a key for the browser', () => {
    it('stands at names that begin with VITE_ and nowhere else', () => {
        expect(show({}, ['APP_NAME', 'INVITE_URL', 'STRIPE_SECRET'])).not.toMatch(/at the build|can read it/);
        expect(show({}, ['VITE_API_URL'])).toContain('Used at the build');
    });

    it('says who can read a key, and warns only about what is private', () => {
        expect(show({}, ['VITE_MAPS_KEY'])).toContain('Used at the build, meant to be public');
        expect(document.querySelector('.text-attention-fg')).toBeNull();
        expect(show({}, ['VITE_STRIPE_SECRET'])).toContain('Everybody can read it if it is in a build');
        expect(document.querySelector('.text-attention-fg')).toBeTruthy();
    });
});

describe('a value that waits for the next build', () => {
    it('says nothing when nothing changed', () => {
        expect(show({}, ['VITE_API_URL'])).not.toContain('after the live build');
    });

    it('names the place at GitHub for a PHP app and for a Rust app', () => {
        const php = show({}, ['VITE_API_URL'], ['VITE_API_URL']);
        expect(php).toContain('VITE_API_URL changed after the live build');
        expect(php).toContain('The build at GitHub does not see this page.');
        expect(link()).toBe('https://github.com/acme/shop/tree/feature/new%20shop/.github/workflows');
        const rust = show({ runtime: 'rust' }, ['VITE_API_URL'], ['VITE_API_URL']);
        expect(rust).toContain('The build at GitHub does not see this page.');
    });

    it('asks for a new build when the server makes the JavaScript', () => {
        const here = { builds_on: 'server', builds_frontend: true };
        const text = show(here, ['VITE_API_URL', 'VITE_API_TOKEN'], ['VITE_API_URL']);
        expect(text).toContain('A new build brings the change to the browser.');
        expect(text).toContain('Every visitor can read a value that begins with VITE_.');
        expect(text).toContain('In the build, every visitor can read it');
        expect(text).toContain('Secret, so it is not in the build');
        expect(text).not.toContain('builds no JavaScript');
        const deploy = vi.fn();
        window.addEventListener('sokmo:preview-deploy', deploy, { once: true });
        act(() => [...document.querySelectorAll('button')].find((one) => one.textContent === 'Deploy')!.click());
        expect(deploy).toHaveBeenCalledOnce();
    });

    it('says why the server leaves a value out, and never that visitors can read it', () => {
        const here = { builds_on: 'server', builds_frontend: true };
        const long = `VITE_${'L'.repeat(100)}`;
        const left = { VITE_ENDLESS: 'size', [long]: 'name' } as const;
        const text = show(here, ['VITE_ENDLESS', long], ['VITE_ENDLESS'], left);
        expect(text).toContain('Not in the build: it takes 100 values with 32 KB in all');
        expect(text).toContain('Not in the build: use at most 100 letters, digits and _ in its name');
        expect(text).not.toContain('In the build, every visitor can read it');
        // No build brings it to the browser.
        expect(text).not.toContain('after the live build');
    });

    it('sends nobody to GitHub when the server builds', () => {
        const text = show({ builds_on: 'server' }, ['VITE_API_URL'], ['VITE_API_URL']);
        expect(text).toContain('builds no JavaScript');
        expect(text).not.toContain('GitHub');
        expect(link()).toBeUndefined();
    });

    it('names at most eight and counts the rest', () => {
        const names = Array.from({ length: 30 }, (_, at) => `VITE_VALUE_${at + 1}`);
        const text = show({}, names, names);
        expect(text).toContain('30 values for the browser changed after the live build');
        expect(text).toContain('VITE_VALUE_8 and 22 more');
    });

    it('never asks to put a secret into the build file', () => {
        for (const secret of ['VITE_STRIPE_SECRET', 'VITE_DB_PASS', 'VITE_CREDENTIALS', 'VITE_BILLING_TOKEN']) {
            const names = ['VITE_API_URL', secret];
            expect(show({}, names, names)).toContain('VITE_API_URL changed after the live build');
            expect(lines()).toBe(buildFileLines(['VITE_API_URL']));
            expect(document.body.textContent).toContain('Everybody can read it if it is in a build');
            expect(show({}, names, [secret])).not.toContain('after the live build');
        }
        // Somebody marked it, and its name says nothing.
        const marked = [{ key: 'VITE_CODE', type: 'secret' as const }];
        expect(show({}, marked, ['VITE_CODE'])).not.toContain('Copy the lines');
        expect(document.querySelector('.text-attention-fg')).toBeTruthy();
    });

    it('never makes an exception for a key that somebody marked Secret', () => {
        for (const key of ['VITE_ELASTICSEARCH_API_KEY', 'VITE_GOOGLE_MAPS_API_KEY', 'VITE_PUSHER_APP_KEY']) {
            const marked = [{ key, type: 'secret' as const }];
            const text = show({}, marked, marked);
            expect(text).toContain('Everybody can read it if it is in a build');
            expect(text).not.toContain('Copy the lines');
        }
    });

    it('has the lines for a key that a service made for the browser', () => {
        const names = ['VITE_GOOGLE_MAPS_API_KEY', 'VITE_PUSHER_APP_KEY'];
        expect(show({}, names, names)).toContain('2 values for the browser changed');
        expect(lines()).toBe(buildFileLines(names));
        expect(document.querySelector('.text-attention-fg')).toBeNull();
    });

    it('asks to take a removed key out', () => {
        const text = show({}, [], ['VITE_OLD']);
        expect(text).toContain('Take it out of the build file.');
        expect(text).not.toContain('Copy the lines');
    });

    it('says what goes in and what comes out when both changed', () => {
        const text = show({}, ['VITE_API_URL'], ['VITE_API_URL', 'VITE_OLD']);
        expect(text).toContain('Put VITE_API_URL into the build file');
        expect(text).toContain('Take VITE_OLD out of the build file.');
        expect(lines()).toBe(buildFileLines(['VITE_API_URL']));
    });

    it('keeps warning about a removed secret until the next release', () => {
        const text = show({}, ['VITE_API_URL'], ['VITE_API_URL', 'VITE_STRIPE_SECRET']);
        expect(text).toContain('VITE_API_URL changed after the live build');
        expect(text).toContain('VITE_STRIPE_SECRET can still be in the live JavaScript');
        expect(text).toContain('make a new one');
        expect(lines()).toBe(buildFileLines(['VITE_API_URL']));
        expect(show({}, [], ['VITE_DB_PASS', 'VITE_TOKEN'])).toContain('make new ones where you got them');
        expect(show({}, ['VITE_API_URL'], [])).not.toContain('can still be');
    });

    it('warns about a removed key that was marked Secret, whatever its name', () => {
        const text = show({}, [], [{ key: 'VITE_CODE', type: 'secret' }]);
        expect(text).toContain('VITE_CODE can still be in the live JavaScript');
        expect(text).toContain('make a new one');
        expect(show({}, [], [{ key: 'VITE_CODE', type: 'config' }])).toContain('Take it out of the build file.');
    });

    it('says that a value which became Secret is still in the live JavaScript, and what to do', () => {
        const as = (type: 'config' | 'secret') => [{ key: 'VITE_APP_NAME', type }];
        const here = { builds_on: 'server', builds_frontend: true };
        // The type from the live build stands in the list of the changes.
        const text = show(here, as('secret'), as('config'), { VITE_APP_NAME: 'secret' });
        expect(text).toContain('VITE_APP_NAME can still be in the live JavaScript');
        expect(text).toContain('Deploy again. Visitors may have read it');
        expect(text).not.toContain('after the live build');
        expect([...document.querySelectorAll('button')].some((one) => one.textContent === 'Deploy')).toBe(true);
        // GitHub takes the values from the build file.
        const github = show({}, as('secret'), as('config'));
        expect(github).toContain('VITE_APP_NAME can still be in the live JavaScript');
        expect(github).toContain('Take it out of the build file and deploy again.');
        expect(lines()).toBeNull();

        const back = show(here, as('config'), as('secret'));
        expect(back).toContain('VITE_APP_NAME changed after the live build');
        expect(back).toContain('A new build brings the change to the browser.');
        expect(back).not.toContain('can still be');
        // It was Secret all the time, so no build of the server had it.
        const secret = show(here, as('secret'), as('secret'), { VITE_APP_NAME: 'secret' });
        expect(secret).not.toMatch(/can still be|after the live build/);
    });

    it('promises no step and no build that it does not know', () => {
        const text = show({}, ['VITE_API_URL'], ['VITE_API_URL']);
        expect(text).not.toMatch(/Build frontend|starts the build/);
        expect(text).toContain('The next build brings it to the browser.');
        expect(show({}, [], ['VITE_OLD'])).toContain('The next build takes it out of the browser.');
    });
});

it('has lines that fit into the step of every build file', () => {
    expect(buildFileLines(['VITE_API_URL', 'VITE_NAME'])).toBe(
        "              env:\n                  VITE_API_URL: ''\n                  VITE_NAME: ''\n",
    );
    for (const file of [phpFile, rustFile, goFile])
        expect(file).toMatch(/\n {12}- name: Build frontend\n {14}run: \|\n/);
});

describe('the names that are kept out of a browser', () => {
    it('are those of the editor, without what services make public', () => {
        const { public: open, private: kept } = JSON.parse(names) as Record<'public' | 'private', string[]>;
        for (const [list, secret] of [
            [open, false],
            [kept, true],
        ] as const)
            for (const name of list) {
                const key = `VITE_${name}`;
                expect([name, defaultType(key, 'abc')]).toEqual([name, secret ? 'secret' : 'config']);
                expect([name, maybePrivate(key)]).toEqual([name, secret]);
                expect([name, maybePrivate(key, 'secret')]).toEqual([name, true]);
            }
        // Only a browser makes them public, and never what the service itself calls secret.
        expect(defaultType('STRIPE_KEY', 'abc')).toBe('secret');
        expect(defaultType('VITE_STRIPE_KEY', 'sk_live_1')).toBe('secret');
        expect(defaultType('VITE_MAPBOX_TOKEN', 'sk.1')).toBe('secret');
    });

    it('listen to a person who marked a key as config, but not for a password', () => {
        expect(maybePrivate('VITE_AUTHOR_NAME', 'config')).toBe(false);
        expect(maybePrivate('VITE_DB_PASS', 'config')).toBe(true);
        expect(maybePrivate('VITE_CODE', 'secret')).toBe(true);
        expect(maybePrivate('VITE_PUSHER_APP_KEY', 'secret')).toBe(true);
    });
});
