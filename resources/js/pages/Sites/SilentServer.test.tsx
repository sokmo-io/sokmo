// @vitest-environment happy-dom
import { act, useState } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { pick, picker } from '@/components/pickerTesting';
import type { ServerOption } from '@/types/models';
import type { SiteCreatePageProps } from '@/types/pages';
import Create from './Create';

type Errors = Record<string, string | undefined>;

const { page, polls, post, sent } = vi.hoisted(() => ({
    page: { url: '/sites/create', component: 'Sites/Create', props: { projects: [] } },
    polls: new Map<string, { every: number; background?: string; on: boolean }>(),
    post: vi.fn(),
    sent: { errors: {} as Record<string, string | undefined> },
}));

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    usePage: () => page,
    usePoll: (every: number, options: () => { only: string[] }, { background }: { background?: string }) => {
        const poll = { every, background, on: false };
        const only = options().only.join();
        return {
            start: () => polls.set(only, { ...poll, on: true }),
            stop: () => polls.set(only, poll),
        };
    },
    useForm: (initial: object) => {
        const [data, setData] = useState({ ...initial, repository: 'acme/shop', branch: 'main' });
        const [errors, setErrors] = useState<Errors>(sent.errors);
        return {
            data,
            errors,
            setData: (change: string | ((data: object) => object), value?: unknown) =>
                setData((now) =>
                    typeof change === 'string' ? { ...now, [change]: value } : { ...now, ...change(now) },
                ),
            setError: (field: string | Errors, message?: string) =>
                setErrors((now) => ({ ...now, ...(typeof field === 'string' ? { [field]: message } : field) })),
            clearErrors: (...fields: string[]) =>
                setErrors((now) =>
                    fields.length
                        ? Object.fromEntries(Object.entries(now).filter(([field]) => !fields.includes(field)))
                        : {},
                ),
            transform: vi.fn(),
            post,
        };
    },
}));
vi.mock('@/components/SiteSource', async (original) => ({
    ...(await original<typeof import('@/components/SiteSource')>()),
    useLookup: (path: string | null) =>
        path?.startsWith('branches')
            ? { data: { branches: ['main'] } }
            : { data: path ? { runtime: 'rust', binary: 'shop', go_command: null, workflow: true } : undefined },
}));

const alpha: ServerOption = {
    id: 'a',
    name: 'alpha',
    ip_address: '192.0.2.1',
    project_id: 'shop',
    status: 'ready',
};
const beta = { ...alpha, id: 'b', name: 'beta' };
const gamma = { ...alpha, id: 'c', name: 'gamma' };
const silent = <T extends object>(one: T) => ({ ...one, unreachable: true });
const data = { id: 'd', name: 'data', project_id: 'shop' };
const spare = { ...data, id: 's', name: 'spare' };

const ALPHA = 'alpha does not answer now. Try again when it does.';
const DATA = 'data does not answer now. Try again when it does.';

let root: Root;
beforeEach(() => {
    root = createRoot(document.body.appendChild(document.createElement('div')));
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    page.url = '/sites/create';
    sent.errors = {};
    polls.clear();
    post.mockReset();
});
afterEach(() => {
    act(() => root.unmount());
    vi.unstubAllGlobals();
    document.body.replaceChildren();
});

function create(servers: ServerOption[], hosts?: SiteCreatePageProps['database_servers']) {
    act(() =>
        root.render(
            <Create
                servers={servers}
                database_servers={hosts}
                github_connected
                site_names={['blog']}
                reserved_slugs={[]}
                reserved_names={[]}
                php={{ suggested: '8.5', choices: [] }}
            />,
        ),
    );
}
const said = (sentence: string) => document.body.textContent!.split(sentence).length - 1;
const poll = () => polls.get('servers,database_servers');
const submit = () => act(() => document.querySelector<HTMLButtonElement>('button[type=submit]')!.click());
const domain = () => document.querySelector<HTMLInputElement>('input[placeholder="shop.example.com"]')!;

it('chooses no other server for the silent one of a link, and takes it when it answers again', () => {
    page.url = '/sites/create?server=a&domain=typed.test';
    create([silent(alpha), beta]);
    expect(picker('Server').textContent).toContain('Pick a ready server');
    expect(said(ALPHA)).toBe(1);
    expect(poll()).toEqual({ every: 15_000, background: 'pause', on: true });

    create([alpha, beta]);
    expect(said(ALPHA)).toBe(0);
    expect(document.querySelector('button[aria-label="alpha. Choose another server"]')).not.toBeNull();
    expect(domain().value).toBe('typed.test');
    expect(poll()?.on).toBe(false);
});

it('keeps the server that somebody chose when the one of the link answers again', () => {
    page.url = '/sites/create?server=a';
    create([silent(alpha), beta, gamma]);
    pick('Server', 'beta');
    expect(said(ALPHA)).toBe(0);
    expect(poll()?.on).toBe(false);
    create([alpha, beta, gamma]);
    expect(picker('Server').title).toBe('beta');
});

it('goes on with the only server as soon as it answers', () => {
    create([silent(alpha)]);
    expect(said(ALPHA)).toBe(1);
    expect(document.querySelector<HTMLButtonElement>('button[type=submit]')!.disabled).toBe(true);
    expect(document.body.textContent).toContain('No server can take this site now.');
    expect(poll()?.on).toBe(true);
    create([alpha]);
    expect(said(ALPHA)).toBe(0);
    expect(document.querySelector<HTMLButtonElement>('button[type=submit]')!.disabled).toBe(false);
    submit();
    expect(document.body.textContent).not.toContain('Pick the server this site runs on.');
});

it('does not choose between servers that come back', () => {
    create([silent(alpha), silent(beta)]);
    expect(poll()?.on).toBe(true);
    create([alpha, silent(beta)]);
    expect(picker('Server').textContent).toContain('Pick a ready server');
});

it('asks nobody while all that matters answers', () => {
    create([alpha, silent(beta)]);
    expect(poll()?.on).toBe(false);
});

it('says once why the server was refused', () => {
    sent.errors = { server_id: ALPHA };
    create([silent(alpha)]);
    expect(said(ALPHA)).toBe(1);
    act(() => root.unmount());
    root = createRoot(document.body.appendChild(document.createElement('div')));
    page.url = '/sites/create?server=a';
    create([silent(alpha), beta]);
    expect(said(ALPHA)).toBe(1);
});

it('keeps the silent database server of a link and its project, and takes it when it answers again', () => {
    page.url = '/sites/create?database_server=d';
    const app = { ...alpha, role: 'app' as const };
    const other = { ...beta, role: 'app' as const, project_id: 'blog' };
    create([app, other], [silent(data), spare]);
    // The one server of its project, and no other database server in place of the silent one.
    expect(document.body.textContent).not.toContain('beta');
    expect(picker('Database server').title).toBe('');
    expect(said(DATA)).toBe(1);
    expect(document.body.textContent).toContain('data does not answer now.');
    expect(document.body.textContent).not.toContain('This project has no database server that is ready.');
    expect(document.querySelectorAll('[name=database_kind]:not(:disabled)')).toHaveLength(0);
    expect(poll()?.on).toBe(true);

    submit();
    expect(document.body.textContent).toContain('Wait until data answers, or choose another place for the database.');
    expect(document.body.textContent).not.toContain('Choose a database, or open');
    expect(said(DATA)).toBe(1);

    create([app, other], [data, spare]);
    expect(picker('Database server').title).toBe('data');
    expect(document.body.textContent).not.toContain('does not answer');
    expect(poll()?.on).toBe(false);
});

it('says why no server is chosen for the silent database server of a link', () => {
    page.url = '/sites/create?database_server=d';
    create([alpha, beta], [silent(data)]);
    expect(said(DATA)).toBe(1);
    pick('Server', 'alpha');
    expect(said(DATA)).toBe(1);
    expect(picker('Database server').title).toBe('');
});

it('says that no database server answers only when none does', () => {
    const app = { ...alpha, role: 'app' as const };
    const gone = { ...data, id: 'x', name: 'old' };
    page.url = '/sites/create?database_server=d';
    create([app], [silent(data), silent(gone), spare]);
    expect(document.body.textContent).not.toContain('None of the');
    expect(said(DATA)).toBe(1);
    pick('Database server', 'spare');
    expect(said(DATA)).toBe(0);
    expect(poll()?.on).toBe(false);
});

it('does not say that none answers when the chosen one goes and another is there', () => {
    const app = { ...alpha, role: 'app' as const };
    create([app], [data, spare]);
    expect(picker('Database server').title).toBe('data');
    create([app], [silent(data), silent({ ...data, id: 'x', name: 'old' }), spare]);
    expect(document.body.textContent).not.toContain('None of the');
    expect(said(DATA)).toBe(1);
});
