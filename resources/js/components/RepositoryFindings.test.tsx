// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import type { Detection, FolderApps, PhpFindings } from '@/lib/findings';
import { pick, picker } from '@/components/pickerTesting';
import Create from '@/pages/Sites/Create';

const mock = vi.hoisted(() => ({ post: vi.fn(), branch: undefined as unknown, detection: {} as unknown }));
vi.mock('@inertiajs/react', async () => {
    const { useState } = await import('react');
    return {
        Link: 'a',
        usePoll: () => ({ start: vi.fn(), stop: vi.fn() }),
        usePage: () => ({ url: '/sites/create', props: {} }),
        useForm: (first: object) => {
            const [data, setData] = useState<object>({ ...first, repository: 'acme/shop', branch: 'main' });
            const [errors, setErrors] = useState<Record<string, string>>({});
            return {
                data,
                errors,
                setData: (key: string | ((now: object) => object), value?: unknown) =>
                    setData((now) => (typeof key === 'function' ? key(now) : { ...now, [key]: value })),
                setError: (key: string | object, message?: string) =>
                    setErrors((now) => ({ ...now, ...(typeof key === 'string' ? { [key]: message } : key) })),
                clearErrors: (...keys: string[]) =>
                    setErrors((now) =>
                        keys.length
                            ? Object.fromEntries(Object.entries(now).filter(([key]) => !keys.includes(key)))
                            : {},
                    ),
                transform: vi.fn(),
                post: mock.post,
            };
        },
    };
});
vi.mock('./SiteSource', async (importOriginal) => ({
    ...(await importOriginal<typeof import('./SiteSource')>()),
    DnsHelp: ({ temporary, fill }: { temporary: string | null; fill: (domain: string) => void }) =>
        temporary && <button onClick={() => fill(temporary)}>Temporary</button>,
    useLookup: (path: string | null) =>
        path?.startsWith('branches')
            ? { data: { branches: ['main', 'next'] }, loading: false }
            : answer(path ? new URLSearchParams(path.split('?')[1]) : null),
}));

/** The same answer for each question, or one that depends on its branch and folder. */
function answer(asked: URLSearchParams | null) {
    const { detection } = mock;
    const data =
        typeof detection === 'function' ? asked && detection(asked.get('folder') ?? asked.get('branch')) : detection;
    return { data, loading: !data, retry: vi.fn() };
}

const found = <T,>(value: T, file: string) => ({ value, certainty: 'found' as const, file });
const missing = { value: null, certainty: 'not_found' as const, file: null };
const rust: Detection = {
    runtime: 'rust',
    binary: 'shop',
    go_command: null,
    workflow: true,
    workflow_file: 'sokmo.yml',
    program: { value: 'shop', certainty: 'guessed', file: 'Cargo.toml' },
    project: {
        kind: found('laravel_rust', 'Cargo.toml'),
        lacking: [],
        looks_like: null,
        laravel: found('0.4.0', 'Cargo.lock'),
        language: missing,
        php: null,
        frontend: missing,
        package_manager: found('npm', 'package-lock.json'),
        node: missing,
        database: found('postgresql', 'Cargo.toml'),
        running: [],
        environment: { file: '.env.example', names: 4, asked: ['MAPS_KEY'], more: 0 },
        unread: [],
    },
};

let root: Root;
let box: HTMLDivElement;
const draw = (...names: string[]) =>
    act(() =>
        root.render(
            <Create
                github_connected
                servers={['web', ...names].map((name) => ({
                    id: name,
                    name,
                    ip_address: '203.0.113.8',
                    status: 'ready',
                }))}
                site_names={[]}
                reserved_slugs={[]}
                reserved_names={[]}
                php={{
                    suggested: '8.5',
                    choices: [{ version: '8.5', state: 'suggested', all_until: '2027-12-31', until: '2029-12-31' }],
                }}
            />,
        ),
    );
const button = (name: string) =>
    [...box.querySelectorAll('button')].find(
        (one) => (one.getAttribute('aria-label') ?? one.textContent)?.trim() === name,
    );
const press = (name: string) => act(() => button(name)!.click());
const send = () =>
    act(() => {
        box.querySelector('form')!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
    });

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    window.scrollTo = vi.fn();
    mock.detection = rust;
    box = document.body.appendChild(document.createElement('div'));
    root = createRoot(box);
});
afterEach(() => {
    act(() => root.unmount());
    box.remove();
    vi.unstubAllGlobals();
});

it('folds the answers and keeps them open while another branch is read', () => {
    draw();
    expect(box.textContent).toContain('1 key to add after you create the site');
    expect(box.textContent).not.toContain('Cargo.lock');
    press('See details');
    expect(button('Hide details')!.getAttribute('aria-expanded')).toBe('true');
    for (const text of ['Cargo.lock', 'MAPS_KEY', 'Each build uses the newest Rust']) {
        expect(box.textContent).toContain(text);
    }
    mock.detection = undefined;
    draw();
    expect(box.textContent).toContain('Reading the repository');
    mock.detection = rust;
    draw();
    expect(box.textContent).toContain('Cargo.lock');
});

it('takes a person from the guess to its field', () => {
    draw();
    expect(box.textContent).toContain('The program is probably called shop.');
    press('Change the program');
    expect((document.activeElement as HTMLInputElement).value).toBe('shop');
    expect(box.textContent).not.toContain('probably called');
});

it('asks which app it is before anything else, when Sokmo does not know', () => {
    mock.detection = { ...rust, runtime: null, binary: null, project: { ...rust.project!, kind: missing } };
    draw();
    expect(box.textContent).not.toContain('Web address');
    press('Fill it in yourself');
    expect(box.querySelector('[name=runtime]:checked')).toBeNull();
    send();
    expect(mock.post).not.toHaveBeenCalled();
    expect(box.textContent).toContain('Choose what this app is built with.');
    expect(document.activeElement!.getAttribute('name')).toBe('runtime');
});

it('asks for the server first, because the DNS record depends on it', () => {
    mock.detection = { ...rust, program: { value: 'shop', certainty: 'found', file: 'sokmo.yml' } };
    // The only ready server would be chosen already.
    draw('web-2');
    const labels = [...box.querySelectorAll('label')].map((label) => label.textContent);
    expect(labels.indexOf('Server')).toBeLessThan(labels.indexOf('Web address'));
    send();
    expect(mock.post).not.toHaveBeenCalled();
    expect(box.querySelectorAll('[aria-invalid="true"]')).toHaveLength(2);
    expect(document.activeElement).toBe(picker('Server'));
});
it('keeps the temporary address in step with the name, until a person types their own', () => {
    draw();
    const field = (label: string) => {
        const found = [...box.querySelectorAll('label')].find((one) => one.textContent?.trim() === label)!;
        return box.querySelector<HTMLInputElement>('#' + CSS.escape(found.htmlFor))!;
    };
    const type = (name: string, value: string) =>
        act(() => {
            const input = field(name);
            Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, value);
            input.dispatchEvent(new Event('input', { bubbles: true }));
        });
    press('Temporary');
    expect(field('Web address').value).toBe('shop.203-0-113-8.sslip.io');
    type('Name', 'Shop two');
    expect(field('Web address').value).toBe('shop-two.203-0-113-8.sslip.io');
    type('Name', '');
    expect(field('Web address').value).toBe('');
    type('Name', 'Shop four');
    expect(field('Web address').value).toBe('shop-four.203-0-113-8.sslip.io');
    type('Web address', 'shop.example.com');
    type('Name', 'shop-three');
    expect(field('Web address').value).toBe('shop.example.com');
});

const php = (suggested: string, refused: string[] = []): PhpFindings => ({
    asked: found('^8.4', 'composer.json'),
    choices: ['8.5', '8.4'].map((version) => ({
        version,
        state: 'supported',
        all_until: '2027-12-31',
        until: '2029-12-31',
        allowed: !refused.includes(version),
    })),
    suggested,
    reason: 'app',
    package: null,
    addable_extensions: [],
    missing_extensions: [],
});
const laravel = (version: string, rest: PhpFindings): Detection => ({
    ...rust,
    runtime: 'php',
    workflow_php: null,
    binary: null,
    project: {
        ...rust.project!,
        kind: found('laravel_php', 'composer.json'),
        laravel: found(version, 'composer.lock'),
        laravel_major: parseInt(version),
        php: rest,
    },
});
const radio = (value: string) => box.querySelector<HTMLInputElement>(`input[type=radio][value="${value}"]`)!;

function changePath(input: HTMLInputElement, path: string) {
    act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, path);
        input.dispatchEvent(new Event('input', { bubbles: true }));
    });
}

it('explains the page for Laravel 10 and takes a person to the existing field to change it', () => {
    mock.detection = (branch: string) => laravel(branch === 'main' ? '10.4.0' : '11.0.0', php('8.4'));
    draw();
    expect(box.textContent).toContain('Sokmo checks the page / after each deploy because Laravel 10 has no /up.');
    expect(button('See details')).toBeDefined();
    press('Change the page Sokmo checks');
    const input = document.activeElement as HTMLInputElement;
    expect(input.closest('details')?.open).toBe(true);
    expect(input.value).toBe('/');
    changePath(input, '/ready');
    expect(box.textContent).toContain('Sokmo checks the page /ready after each deploy.');
    expect(box.textContent).not.toContain('has no /up');
    changePath(input, '/ready?now=1');
    expect(box.textContent).not.toContain('Sokmo checks');
    changePath(input, '/');
    expect(box.textContent).toContain('Sokmo checks the page / after each deploy. It has to open without sign-in.');
    changePath(input, '/ready');
    pick('Branch', 'next');
    expect(box.textContent).toContain('Sokmo checks the page /ready after each deploy.');
    changePath(input, '/up');
    expect(box.textContent).not.toContain('Sokmo checks');
});

it('opens the settings again when they were folded over another mistake', () => {
    mock.detection = rust;
    draw();
    const health = [...box.querySelectorAll('input')].find((one) => one.value === '/up')!;
    const section = health.closest('details')!;
    act(() => section.querySelector('summary')!.click());
    changePath(health, '/ready');
    changePath(section.querySelector<HTMLInputElement>('input[type=number]')!, '80');
    press('Create site');
    expect(section.textContent).toContain('Needs a fix');
    act(() => section.querySelector('summary')!.click());
    expect(section.open).toBe(false);
    press('Change the page Sokmo checks');
    expect(section.open).toBe(true);
    expect(document.activeElement).toBe(health);
});

it('gives no Laravel reason once a person picks another kind of app', () => {
    mock.detection = laravel('10.4.0', php('8.4'));
    draw();
    expect(box.textContent).toContain('has no /up');
    press('See details');
    press('Change the app');
    act(() => radio('rust').click());
    expect(box.textContent).not.toContain('has no /up');
});

it('says nothing about the usual page for Laravel 11', () => {
    mock.detection = laravel('11.0.0', php('8.4'));
    draw();
    expect(box.textContent).not.toContain('Sokmo checks');
    expect(button('Change the page Sokmo checks')).toBeUndefined();
});

it('does not claim a Laravel version when only a range is known', () => {
    const app = laravel('10.4.0', php('8.4'));
    const laravelRange = { value: '>=10.0 <12', certainty: 'guessed', file: 'composer.json' };
    mock.detection = { ...app, project: { ...app.project, laravel: laravelRange } };
    draw();
    expect(box.textContent).toContain('Sokmo checks the page / after each deploy.');
    expect(box.textContent).not.toContain('has no /up');
});

it('names a chosen page without guessing a missing Laravel version', () => {
    const app = laravel('11.0.0', php('8.4'));
    mock.detection = { ...app, project: { ...app.project, laravel: missing, laravel_major: null } };
    draw();
    expect(box.textContent).not.toContain('Sokmo checks');
    const input = [...box.querySelectorAll('input')].find((one) => one.value === '/up')!;
    act(() => input.closest('details')!.querySelector('summary')!.click());
    changePath(input, '/');
    expect(box.textContent).toContain('Sokmo checks the page / after each deploy.');
    expect(box.textContent).not.toContain('has no /up');
});

it('keeps what a person typed on another branch, and says what the branch changed', () => {
    mock.detection = (branch: string) =>
        branch === 'main' ? laravel('10.4.0', php('8.4', ['8.5'])) : laravel('13.4.0', php('8.5'));
    draw();
    expect(box.textContent).not.toContain('Changed with the branch');
    // Two branches are enough for a search.
    act(() => picker('Branch').click());
    expect(document.querySelector('input[placeholder="Find a branch"]')).not.toBeNull();
    act(() => picker('Branch').click());
    pick('Branch', 'next');
    expect(box.textContent).toMatch(
        /Changed with the branch:App Laravel 10\.4.*Laravel 13\.4PHP 8\.4.*8\.5Health path/,
    );
    expect(radio('8.5').checked).toBe(true);

    // A version that a person chose stays, also where the app refuses it.
    act(() => radio('8.4').click());
    act(() => radio('8.5').click());
    pick('Branch', 'main');
    expect(box.textContent).toContain('You chose PHP 8.5, and your app does not accept it on this branch.');
    expect(box.textContent).not.toMatch(/Changed with the branch:.*PHP 8\.5 →/);
    send();
    expect(mock.post).not.toHaveBeenCalled();
    press('Use 8.4');
    expect(radio('8.4').checked).toBe(true);
    expect(box.textContent).not.toContain('You chose PHP');
});

const nothing = { ...rust, runtime: null, binary: null, project: { ...rust.project!, kind: missing } };
const folders = (...list: FolderApps['list']) => ({ ...nothing, apps: { list, more: 0, unread: false } });
const shop = { folder: 'apps/shop', kind: 'laravel_php' as const, other: null };
const api = { folder: 'services/api', kind: 'laravel_rust' as const, other: null };
const web = { folder: 'apps/web', kind: null, other: 'nextjs' as const };

it('lets a person choose between the apps of a repository', () => {
    const inside: Record<string, Detection> = { 'apps/shop': laravel('13.4.0', php('8.5')), 'services/api': rust };
    mock.detection = (at: string) => inside[at] ?? folders(shop, api, web);
    draw();
    expect(box.textContent).toContain('Which app is this site for?');
    expect(box.textContent).toContain('Laravel for Rust in services/');
    expect(box.querySelector('input[value="apps/web"]')).toBeNull();
    expect(box.textContent).toMatch(/not a Laravel app:.*Next\.js apps\/web/);
    expect(box.textContent).not.toContain('Create site');
    act(() => radio('apps/shop').click());
    expect(box.textContent).toContain('Laravel 13.4');
    expect(box.textContent).toContain('It has to pack only apps/shop.');
    expect((box.querySelector('input[name="name"]') as HTMLInputElement | null)?.value).toBe('shop');
    expect(box.textContent).toContain('only one of these apps can be live');
    expect(box.textContent).toContain('Create site');
    // The other branch has the folder too.
    pick('Branch', 'next');
    expect(radio('apps/shop').checked).toBe(true);
});

it('says plainly that a folder cannot be deployed without a workflow of its own', () => {
    mock.detection = (at: string) =>
        at === 'apps/shop' ? { ...laravel('13.4.0', php('8.5')), workflow: false } : folders(shop);
    draw();
    expect(radio('apps/shop').checked).toBe(true);
    expect(box.textContent).toContain('Sokmo cannot deploy from a folder yet');
    expect(box.textContent).not.toContain('Add the build file');
    expect(box.textContent).not.toContain('Create site');
    press('Use my own workflow');
    expect(box.textContent).toContain('Create site');
});

const onItsServer = (more: Partial<Detection> = {}): Detection => ({
    ...laravel('13.4.0', php('8.5')),
    workflow: false,
    server_build: { possible: true, reason: null },
    ...more,
});

it('builds a new Laravel site on its server, without a build file', () => {
    mock.detection = onItsServer();
    draw();
    expect(box.textContent).toContain('Where it is built');
    expect(radio('server').checked).toBe(true);
    expect(box.textContent).toContain('After each push');
    // Nobody measured a build of this app yet.
    expect(box.textContent).not.toMatch(/\d s\b/);
    expect(box.textContent).not.toContain('Add the build file');
    expect(box.textContent).toContain('so only build code you trust.');
    act(() => radio('github').click());
    expect(box.textContent).not.toContain('so only build code you trust.');
    expect(box.textContent).toContain('Sokmo wrote the build file for this app.');
    expect(box.textContent).not.toContain('After each push');
});

it('says why an app cannot be built on its server, and builds it with GitHub', () => {
    mock.detection = onItsServer({ server_build: { possible: false, reason: 'It needs Node.js.' } });
    draw();
    expect(radio('server').disabled).toBe(true);
    expect(radio('github').checked).toBe(true);
    expect(box.textContent).toContain('Not possible yet.');
    expect(box.textContent).toContain('It needs Node.js.');
});

it('keeps a repository with a build file on GitHub, and leaves the other place open', () => {
    mock.detection = onItsServer({ workflow: true });
    draw();
    expect(radio('github').checked).toBe(true);
    expect(radio('server').disabled).toBe(false);
    expect(box.textContent).toContain('Your repository has the build file.');
});

it('asks nothing about the place for an app that has only one', () => {
    draw();
    expect(box.textContent).not.toContain('Where it is built');
});
