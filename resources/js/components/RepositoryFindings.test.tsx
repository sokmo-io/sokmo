// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import type { Detection } from '@/lib/findings';
import { picker } from '@/components/pickerTesting';
import Create from '@/pages/Sites/Create';

const mock = vi.hoisted(() => ({ post: vi.fn(), branch: undefined as unknown, detection: {} as unknown }));
vi.mock('@inertiajs/react', async () => {
    const { useState } = await import('react');
    return {
        Link: 'a',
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
            ? { data: { branches: ['main'] }, loading: false }
            : { data: mock.detection, loading: !mock.detection, retry: vi.fn() },
}));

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
    type('Web address', 'shop.example.com');
    type('Name', 'shop-three');
    expect(field('Web address').value).toBe('shop.example.com');
});
